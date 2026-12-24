#!/usr/bin/env python3
"""
Real-environment PTY regression for V-LINE yank (`V...y`).

Spawns the real `croft` binary in a pseudo-terminal, enters Vim V-LINE on a
four-line file, selects two lines and yanks them with real `V`, `j` and `y`
keystrokes. It proves that:

  * the mode returns to NORMAL and the visual highlight on the selected row
    disappears (the cell background returns to what it was before `V`);
  * the unnamed/`0` register holds both yanked lines without needing an Esc
    to clear a stale selection or extra carets;
  * a following Normal `p` pastes both lines after the cursor line and leaves
    the original lines intact (a stale selection would be replaced instead);
  * `:w` writes the expected buffer and `:qa!` exits with status 0.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/vim_visual_line_yank_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def text_cell(tui: vt.RealCroftPty, word: str) -> tuple[int, int]:
    """0-based (col, row) of the last character of `word` on screen."""
    for row, line in enumerate(tui.screen_text().splitlines()):
        if word in line:
            return line.index(word) + len(word) - 1, row
    raise AssertionError(f"{word!r} not on screen:\n{tui.screen_text()}")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    print("Vim V-LINE yank Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-vline-yank-pty-") as ws_str:
        ws = Path(ws_str)
        sample = ws / "sample.txt"
        sample.write_text("alpha\nbeta\ngamma\ndelta\n")

        tui = vt.RealCroftPty(croft_bin, ws, sample)
        try:
            tui.wait_ready("NORMAL")
            tui.wait_contains("alpha", timeout=5.0)

            # Record the normal background of the second line ("beta"), off
            # the current-line cursor row, so the V-LINE highlight is visible.
            x_beta, y_beta = text_cell(tui, "beta")
            bg_before = tui.cell_style(x_beta, y_beta)[1]

            # Real V-LINE selection: `V` (linewise), `j` (extend to beta).
            tui.send("V", settle=0.15)
            wait_for(tui, lambda s: "V-LINE" in s, "V enters V-LINE")
            tui.send("j", settle=0.15)
            tui.pump(0.1)
            bg_selected = tui.cell_style(x_beta, y_beta)[1]
            assert bg_selected != bg_before, (
                "the beta row should be highlighted by V-LINE: "
                f"before={bg_before!r} selected={bg_selected!r}"
            )

            # `y` yanks the two lines and returns to NORMAL. No Esc is sent:
            # the highlight must already be gone after `y`.
            tui.send("y", settle=0.15)
            wait_for(
                tui,
                lambda s: "V-LINE" not in s and "NORMAL" in s,
                "y returns V-LINE to NORMAL",
            )
            tui.pump(0.1)
            bg_after = tui.cell_style(x_beta, y_beta)[1]
            assert bg_after == bg_before, (
                "the visual highlight must be gone after V-LINE y without Esc: "
                f"before={bg_before!r} after={bg_after!r}"
            )
            assert "Yanked 2 line(s)" in tui.screen_text(), (
                f"y must report the linewise yank:\n{tui.screen_text()}"
            )

            # A straight Normal `p` pastes the yank after the first line. With
            # a stale selection this would replace the selected lines instead.
            tui.send("p", settle=0.15)
            tui.pump(0.1)
            tui.ex("w")
            assert tui.quit_and_wait() == 0, "croft did not exit cleanly"
            lines = sample.read_text().splitlines()
            assert lines == ["alpha", "alpha", "beta", "beta", "gamma", "delta"], (
                f"V-LINE yank + Normal p result: {lines}"
            )
        finally:
            tui.close()

    print("VIM V-LINE YANK REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
