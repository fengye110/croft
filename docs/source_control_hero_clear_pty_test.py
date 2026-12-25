#!/usr/bin/env python3
"""
Real-environment PTY regression test for the no-repo Source Control hero
OSC-1337 image (the blue ring Y-fork illustration).

Spawns the actual `croft` binary in a Linux pseudo-terminal advertising
iTerm2 inline images (`TERM_PROGRAM=iTerm.app` plus a known cell-pixel size),
opens a non-repository folder, shows Source Control with Ctrl+Shift+S, waits
for the hero picture to be emitted, then initializes the repository by
clicking the card's "Initialize Repository" button. That no-repo -> in-repo
transition used to hide the overlay with `mark_hidden()` only, which never
armed a terminal clear: iTerm2's cached OSC-1337 image stayed painted over
the new commit box as a blue ring.

The test asserts:
  * the hero picture was sent while the repository was absent;
  * clicking Initialize Repository puts the panel into the in-repo layout
    (the COMMIT composer appears, the Initialize button leaves);
  * the PTY output after the transition carries a `\\x1b[2J` eviction so the
    terminal drops the cached image cells;
  * the hero picture is never re-sent over the repository panel.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/source_control_hero_clear_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import re
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
OSC_1337_RE = re.compile(
    rb"\x1b\]1337;File=inline=1;size=(\d+);width=(\d+);height=(\d+);"
    rb"preserveAspectRatio=([01]):([A-Za-z0-9+/=]+)\x07"
)


def hero_payload(raw: bytes) -> bytes | None:
    """The base64 payload of the hero picture, or None if not sent yet.

    The hero occupies a large grid (well over an activity-bar icon's 1-4
    cells), so a width/height threshold separates it from the icon strips.
    """
    for m in OSC_1337_RE.finditer(raw):
        _size, w, h, _aspect, payload = m.groups()
        if int(w) >= 12 and int(h) >= 6:
            return payload
    return None


def click_text(tui: vt.RealCroftPty, needle: str, timeout: float = 5.0) -> None:
    """Click the center of the first on-screen occurrence of `needle`."""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        last = tui.screen_text()
        for r, line in enumerate(last.splitlines()):
            c = line.find(needle)
            if c >= 0:
                col1 = c + len(needle) // 2 + 1
                row1 = r + 1
                tui.send(
                    f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m",
                    settle=0.2,
                )
                return
        tui.pump(0.05)
    raise AssertionError(
        f"{needle!r} not found on screen:\n{last}"
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control no-repo hero clear Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-scm-hero-pty-") as ws_str:
        ws = Path(ws_str)
        notes = ws / "notes.txt"
        notes.write_text("plain folder\n")

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"theme": "loch", "suppress_terminal_warning": True},
            env_overrides={"TERM_PROGRAM": "iTerm.app"},
            cell_pixel=(8, 16),
            rows=32,
            cols=110,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.5)  # View: Show Source Control
            tui.wait_contains("Initialize", timeout=8.0)

            # The no-repo empty state must paint the hero picture first.
            deadline = time.monotonic() + 8.0
            payload = None
            while time.monotonic() < deadline:
                tui.pump(0.05)
                payload = hero_payload(bytes(tui.raw_output))
                if payload is not None:
                    break
            assert payload is not None, (
                "the no-repo Source Control hero OSC-1337 image was never sent"
            )
            # A unique slice of the hero's base64 payload identifies any
            # re-send (the activity bar icons are tiny, unrelated pictures).
            hero_marker = payload[:96]

            mark = len(tui.raw_output)
            click_text(tui, "Initialize")

            # Wait for the panel to cross into the repository layout.
            deadline = time.monotonic() + 10.0
            screen = ""
            while time.monotonic() < deadline:
                tui.pump(0.05)
                screen = tui.screen_text()
                if "COMMIT" in screen and "UNTRACKED" in screen:
                    break
            assert "COMMIT" in screen and "UNTRACKED" in screen, (
                "clicking Initialize Repository did not enter the repo layout:\n"
                + screen
            )

            # The cached iTerm2 cells must be evicted by a terminal clear.
            deadline = time.monotonic() + 5.0
            after = b""
            while time.monotonic() < deadline:
                tui.pump(0.05)
                after = bytes(tui.raw_output[mark:])
                if b"\x1b[2J" in after:
                    break
            assert b"\x1b[2J" in after, (
                "leaving the no-repo hero (clicking Initialize Repository) must "
                "arm a terminal clear so iTerm2 drops the cached image cells"
            )
            assert hero_marker not in after, (
                "the hero picture must not be re-sent over the repository panel"
            )

            # Return focus to the editor (the header/button clicks left the
            # keys inside the side bar) so the Vim `:qa!` quit lands.
            tui.send("\x1b[<0;80;10M\x1b[<0;80;10m", settle=0.2)
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("SOURCE CONTROL NO-REPO HERO CLEAR REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
