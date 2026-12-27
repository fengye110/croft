#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Ctrl+P in the terminal panel.

Spawns the actual `croft` binary in a Linux pseudo-terminal, clicks the
TERMINAL bottom-panel tab with real xterm SGR mouse press/release bytes,
starts `cat -v` inside the shell, and proves Ctrl+P reaches the PTY (the
child echoes `^P`) instead of opening Go to File:

  * traditional xterm Ctrl+P (`0x10`);
  * kitty CSI-u Ctrl+P (`CSI 112;5u`), including a sequence split across two
    writes, the Repeat event kind (`CSI 112;5:2u`, forwarded) and the
    Release event kind (`CSI 112;5:3u`, ignored);
  * Cmd+P (`CSI 112;9u`) still opens Go to File from the terminal;
  * Ctrl+P on the OUTPUT panel tab and in the editor (after two Ctrl+J presses
    cycle the panel from split to maximized to hidden) still opens Go to File,
    for both `0x10` and kitty CSI-u;
  * the app exits cleanly with `:qa!`.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/terminal_ctrl_p_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_P_XTERM = b"\x10"  # traditional Ctrl+P
CTRL_P_KITTY = b"\x1b[112;5u"  # kitty CSI-u Ctrl+P press
CTRL_P_KITTY_REPEAT = b"\x1b[112;5:2u"  # kitty CSI-u Ctrl+P repeat
CTRL_P_KITTY_RELEASE = b"\x1b[112;5:3u"  # kitty CSI-u Ctrl+P release
CMD_P_KITTY = b"\x1b[112;9u"  # kitty CSI-u Cmd+P press


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def tab_pos(tui: vt.RealCroftPty, label: str) -> tuple[int, int]:
    """1-based (col, row) of a bottom-panel tab label on the real screen."""
    for row, line in enumerate(tui.screen_text().splitlines(), start=1):
        if "PROBLEMS" in line and label in line:
            return line.index(label) + 1, row
    raise AssertionError(
        f"{label!r} panel tab not found on screen:\n{tui.screen_text()}"
    )


def click_cell(tui: vt.RealCroftPty, col: int, row: int, settle: float = 0.5) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=settle)


def open_tab(tui: vt.RealCroftPty, label: str) -> None:
    col, row = tab_pos(tui, label)
    click_cell(tui, col, row)
    tui.pump(0.2)


def quick_open_in_status(screen: str) -> bool:
    """Go to File is open: its prompt occupies the bottom status row.

    The OUTPUT panel also logs `Go to File: N files indexed — Esc to close`
    info lines, so a whole-screen search would keep matching after Esc closes
    the picker. Checking the bottom status row's prompt phrase (instead of a
    bare `Go to File` substring) keeps open and close assertions on the same
    Quick Open-only signal.
    """
    lines = screen.splitlines()
    return (
        bool(lines)
        and "Go to File:" in lines[-1]
        and "Esc to close" in lines[-1]
    )


def assert_quick_open(tui: vt.RealCroftPty, what: str) -> None:
    wait_for(tui, quick_open_in_status, what)
    tui.send(b"\x1b", settle=0.4)
    wait_for(
        tui,
        lambda s: not quick_open_in_status(s),
        f"Esc closes Go to File ({what})",
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    print("Terminal Ctrl+P passthrough Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-term-ctrlp-pty-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text("panel-file\n")

        # zen=False keeps the bottom panel (PROBLEMS / OUTPUT / TERMINAL ...)
        # visible; --open-file starts focused in the editor.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=root_file, zen=False)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("panel-file", timeout=5.0)
            tui.wait_contains("TERMINAL", timeout=5.0)

            # A real mouse click on the TERMINAL tab focuses the live shell.
            open_tab(tui, "TERMINAL")
            tui.send(b"echo CROFT_TERM_READY\r", settle=0.5)
            wait_for(
                tui,
                lambda s: s.count("CROFT_TERM_READY") >= 2,
                "TERMINAL tab focused and the shell executes a command",
            )

            # `cat -v` echoes raw stdin control bytes as ^P without readline.
            tui.send(b"cat -v\r", settle=0.5)
            tui.wait_contains("cat -v", timeout=5.0)
            tui.pump(0.2)

            # 1) Traditional xterm Ctrl+P (0x10) reaches the PTY.
            tui.send(CTRL_P_XTERM, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^P") == 1 and "Go to File" not in s,
                "traditional Ctrl+P reaches cat without opening Go to File",
            )

            # 2) Kitty CSI-u Ctrl+P (CSI 112;5u) reaches the PTY too.
            tui.send(CTRL_P_KITTY, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^P") == 2 and "Go to File" not in s,
                "kitty CSI-u Ctrl+P reaches cat without opening Go to File",
            )

            # 3) A CSI-u sequence split across two writes is reassembled; the
            #    incomplete prefix neither echoes ^P nor opens Go to File.
            tui.send(b"\x1b[112;", settle=0.15)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert scr.count("^P") == 2, (
                f"incomplete CSI-u prefix must not reach cat:\n{scr[-800:]}"
            )
            assert "Go to File" not in scr, (
                f"incomplete CSI-u prefix must not open Go to File:\n{scr[-800:]}"
            )
            tui.send(b"5u", settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^P") == 3 and "Go to File" not in s,
                "chunked kitty CSI-u Ctrl+P reaches cat",
            )

            # 4) Kitty Repeat forwards 0x10; Release is ignored (no echo, no
            #    Quick Open).
            tui.send(CTRL_P_KITTY_REPEAT, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^P") == 4 and "Go to File" not in s,
                "kitty Ctrl+P repeat forwards 0x10",
            )
            tui.send(CTRL_P_KITTY_RELEASE, settle=0.4)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert scr.count("^P") == 4, (
                f"kitty Ctrl+P release must not forward a byte:\n{scr[-800:]}"
            )
            assert "Go to File" not in scr, (
                f"kitty Ctrl+P release must not open Go to File:\n{scr[-800:]}"
            )

            # 5) Cmd+P in the focused terminal still opens Go to File, and Esc
            #    returns the keyboard to cat.
            tui.send(CMD_P_KITTY, settle=0.5)
            assert_quick_open(tui, "Cmd+P opens Go to File from the terminal")

            # Leave `cat -v`, then try Ctrl+P on the OUTPUT tab (the panel has
            # focus but no live shell tab): it still opens Go to File.
            tui.send(b"\x03", settle=0.4)
            tui.pump(0.2)
            open_tab(tui, "OUTPUT")
            tui.send(CTRL_P_XTERM, settle=0.5)
            assert_quick_open(tui, "Ctrl+P opens Go to File on the OUTPUT tab")

            # Back to TERMINAL: Ctrl+J cycles split -> maximized -> hidden, so
            # press it twice to hide the panel. The editor has the keyboard
            # again and Ctrl+P opens Go to File in both encodings.
            open_tab(tui, "TERMINAL")
            tui.send(b"\x0a", settle=0.5)
            tui.send(b"\x0a", settle=0.5)
            wait_for(
                tui,
                lambda s: "PROBLEMS" not in s,
                "two Ctrl+J presses hide the terminal panel",
            )
            tui.send(CTRL_P_XTERM, settle=0.5)
            assert_quick_open(tui, "Ctrl+P opens Go to File from the editor")
            tui.send(CTRL_P_KITTY, settle=0.5)
            assert_quick_open(tui, "kitty Ctrl+P opens Go to File from the editor")

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("TERMINAL CTRL+P REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
