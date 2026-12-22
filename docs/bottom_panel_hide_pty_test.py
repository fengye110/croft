#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for the bottom panel hide chevron.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py), locates the new down chevron
left of the panel's up chevron on the real tab row, and clicks it with real
xterm SGR mouse press/release bytes. It then checks that the whole bottom
panel disappears, that Ctrl+J brings it back, and that a second real click
(now while the panel has focus) hides it again and returns focus to the editor.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/bottom_panel_hide_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/BOTTOM_PANEL_HIDE_BUTTON.md.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

PANEL_TAB_TITLES = ("PROBLEMS", "OUTPUT", "TERMINAL", "PORTS", "CAPTURES")
UP_CHEVRON = "\u25b4"    # ▴ maximize / restore panel
DOWN_CHEVRON = "\u25be"  # ▾ new hide button (and problems' All dropdown)


def wait_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still on screen; tail:\n{last[-800:]}")


def find_hide_button(screen: str) -> tuple[int, int]:
    """1-based (col, row) of the down chevron left of the panel's up chevron."""
    for row, line in enumerate(screen.splitlines(), start=1):
        if not any(tab in line for tab in PANEL_TAB_TITLES):
            continue
        up = line.rfind(UP_CHEVRON)
        if up < 0:
            continue
        down = line.rfind(DOWN_CHEVRON, 0, up)
        if down >= 0:
            return down + 1, row
    raise AssertionError(f"panel hide chevron not found on screen:\n{screen}")


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Bottom panel hide button Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-panel-hide-pty-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text("panel-file\n")

        # zen=False keeps the bottom panel (PROBLEMS / OUTPUT / TERMINAL ...)
        # visible; --open-file starts focused in the editor.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=root_file, zen=False)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("panel-file", timeout=5.0)
            screen = tui.wait_contains("PROBLEMS", timeout=5.0)
            assert "panel-file" in screen, f"editor must show the opened file:\n{screen}"
            col, row = find_hide_button(screen)

            # Real SGR click on the down chevron left of the up chevron hides
            # the whole bottom panel while the editor keeps its content.
            sgr_left_click(tui, col, row)
            wait_absent(tui, "PROBLEMS", timeout=3.0)
            screen = tui.screen_text()
            assert "panel-file" in screen, f"editor content must remain:\n{screen}"
            for gone in ("OUTPUT", "TERMINAL", "PORTS", "CAPTURES"):
                assert gone not in screen, f"{gone} must leave with the panel:\n{screen}"

            # Ctrl+J (real 0x0a) brings the panel back; focus moves to it and
            # its hide chevron is painted again.
            tui.send(b"\x0a", settle=0.35)
            screen = tui.wait_contains("PROBLEMS", timeout=3.0)
            col, row = find_hide_button(screen)

            # Clicking hide again (focus is in the panel this time) closes it
            # and hands the keyboard back to the editor.
            sgr_left_click(tui, col, row)
            wait_absent(tui, "PROBLEMS", timeout=3.0)
            screen = tui.screen_text()
            assert "panel-file" in screen, f"editor content must remain:\n{screen}"

            # The editor has the keyboard (Vim normal-mode `l` moves Col 1 -> 2),
            # which also lets `:qa!` reach it cleanly.
            tui.send("l", settle=0.10)
            line, col_pos = tui.wait_status_pos(timeout=3.0)
            assert (line, col_pos) == (1, 2), (
                f"focus must return to the editor after hiding: "
                f"got Ln {line}, Col {col_pos}"
            )
            assert root_file.read_text() == "panel-file\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("BOTTOM PANEL HIDE REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
