#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Ctrl+F and Ctrl+Alt+F in the terminal.

Spawns the actual `croft` binary in a Linux pseudo-terminal, clicks the
TERMINAL bottom-panel tab with real xterm SGR mouse press/release bytes,
starts `cat -v` inside the shell, and proves:

  * Ctrl+F reaches the PTY as 0x06 (`cat -v` echoes `^F`) even on Linux, in
    traditional xterm bytes, kitty CSI-u (`CSI 102;5u`), a sequence split
    across two writes, the Repeat event (`CSI 102;5:2u`), while Release
    (`CSI 102;5:3u`) forwards nothing; none of them opens terminal find;
  * Ctrl+Alt+F opens the Find in terminal bar (kitty `CSI 102;7u`, the legacy
    Meta/Ctrl `ESC 0x06` encoding, a split CSI-u write and the Repeat event),
    without sending anything to the shell; typed text drives the find query
    (the bar title changes to `Find — …`), and Esc closes it;
  * the macOS spelling Cmd+Opt+F (`CSI 102;11u`) and Cmd+F (`CSI 102;9u`)
    open terminal find too, while Release does not;
  * the app exits cleanly with `:qa!`.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/terminal_find_keys_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_F_XTERM = b"\x06"  # traditional Ctrl+F
CTRL_F_KITTY = b"\x1b[102;5u"  # kitty CSI-u Ctrl+F press
CTRL_F_KITTY_REPEAT = b"\x1b[102;5:2u"  # kitty CSI-u Ctrl+F repeat
CTRL_F_KITTY_RELEASE = b"\x1b[102;5:3u"  # kitty CSI-u Ctrl+F release
CTRL_ALT_F_KITTY = b"\x1b[102;7u"  # kitty CSI-u Ctrl+Alt+F press
CTRL_ALT_F_KITTY_REPEAT = b"\x1b[102;7:2u"
CTRL_ALT_F_KITTY_RELEASE = b"\x1b[102;7:3u"
CTRL_ALT_F_META = b"\x1b\x06"  # legacy Meta/Alt prefix + Ctrl+F
CMD_OPT_F_KITTY = b"\x1b[102;11u"  # kitty CSI-u Cmd+Opt+F (Super+Alt)
CMD_F_KITTY = b"\x1b[102;9u"  # kitty CSI-u Cmd+F (Super)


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


def find_bar_open(screen: str) -> bool:
    """True when the find widget's `Find` title is painted in the pane body.

    The status row (last line) keeps saying `Find in terminal: ...` after the
    bar closes, so only the rows above it tell open from closed.
    """
    lines = screen.splitlines()
    return any("Find" in line for line in lines[:-1])


def find_bar_has_results(screen: str) -> bool:
    return find_bar_open(screen) and "Find —" in screen and "No results" not in screen


def assert_find_open(tui: vt.RealCroftPty, what: str) -> str:
    return wait_for(tui, find_bar_open, what)


def close_find(tui: vt.RealCroftPty, what: str) -> None:
    tui.send(b"\x1b", settle=0.4)
    wait_for(tui, lambda s: not find_bar_open(s), f"Esc closes find ({what})")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    print("Terminal Ctrl+F passthrough / Ctrl+Alt+F find Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-term-find-keys-pty-") as ws_str:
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
            tui.send(b"echo croft_find_needle\r", settle=0.5)
            wait_for(
                tui,
                lambda s: s.count("croft_find_needle") >= 2,
                "TERMINAL tab focused and the shell executes a command",
            )

            # `cat -v` echoes raw stdin control bytes as ^F/^[ without readline.
            tui.send(b"cat -v\r", settle=0.5)
            tui.wait_contains("cat -v", timeout=5.0)
            tui.pump(0.2)
            assert not find_bar_open(tui.screen_text()), "find starts closed"

            # 1) Traditional xterm Ctrl+F (0x06) reaches the PTY on Linux now.
            tui.send(CTRL_F_XTERM, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^F") == 1 and not find_bar_open(s),
                "traditional Ctrl+F reaches cat without opening terminal find",
            )

            # 2) Kitty CSI-u Ctrl+F reaches the PTY too.
            tui.send(CTRL_F_KITTY, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^F") == 2 and not find_bar_open(s),
                "kitty CSI-u Ctrl+F reaches cat without opening terminal find",
            )

            # 3) A chunked CSI-u sequence is reassembled; the incomplete
            #    prefix neither echoes ^F nor opens find.
            tui.send(b"\x1b[102;", settle=0.15)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert scr.count("^F") == 2, (
                f"incomplete CSI-u prefix must not reach cat:\n{scr[-800:]}"
            )
            assert not find_bar_open(scr), (
                f"incomplete CSI-u prefix must not open terminal find:\n{scr[-800:]}"
            )
            tui.send(b"5u", settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^F") == 3 and not find_bar_open(s),
                "chunked kitty CSI-u Ctrl+F reaches cat",
            )

            # 4) Repeat forwards 0x06; Release is ignored (no echo, no find).
            tui.send(CTRL_F_KITTY_REPEAT, settle=0.4)
            wait_for(
                tui,
                lambda s: s.count("^F") == 4 and not find_bar_open(s),
                "kitty Ctrl+F repeat forwards 0x06",
            )
            tui.send(CTRL_F_KITTY_RELEASE, settle=0.4)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert scr.count("^F") == 4, (
                f"kitty Ctrl+F release must not forward a byte:\n{scr[-800:]}"
            )
            assert not find_bar_open(scr), (
                f"kitty Ctrl+F release must not open terminal find:\n{scr[-800:]}"
            )

            # 5) Ctrl+Alt+F (kitty CSI-u) opens terminal find and never reaches
            #    the child as ESC Ctrl+F.
            tui.send(CTRL_ALT_F_KITTY, settle=0.5)
            scr = assert_find_open(tui, "Ctrl+Alt+F opens terminal find")
            assert scr.count("^F") == 4, (
                f"Ctrl+Alt+F must not reach cat:\n{scr[-800:]}"
            )

            # Typing goes into the find query: the bar title shows a match
            # count for the echo output instead of the text reaching cat.
            tui.send(b"croft_find_needle", settle=0.5)
            scr = wait_for(
                tui,
                find_bar_has_results,
                "typing drives the terminal find query",
            )
            assert scr.count("^F") == 4, (
                f"terminal find query keys must not reach cat:\n{scr[-800:]}"
            )
            close_find(tui, "Ctrl+Alt+F")

            # 6) The legacy Meta-prefixed Ctrl+F encoding (ESC + 0x06) is the
            #    same Ctrl+Alt+F chord and opens find too.
            tui.send(CTRL_ALT_F_META, settle=0.5)
            scr = assert_find_open(tui, "ESC 0x06 (Ctrl+Alt+F) opens terminal find")
            assert scr.count("^F") == 4, (
                f"legacy Ctrl+Alt+F must not reach cat:\n{scr[-800:]}"
            )
            close_find(tui, "legacy Ctrl+Alt+F")

            # 7) macOS Cmd+Opt+F and Cmd+F keep opening terminal find.
            tui.send(CMD_OPT_F_KITTY, settle=0.5)
            assert_find_open(tui, "Cmd+Opt+F opens terminal find")
            close_find(tui, "Cmd+Opt+F")

            tui.send(CMD_F_KITTY, settle=0.5)
            assert_find_open(tui, "Cmd+F opens terminal find")
            close_find(tui, "Cmd+F")

            # 8) A split Ctrl+Alt+F sequence reassembles and opens find only
            #    once complete; the prefix sends nothing to cat.
            tui.send(b"\x1b[102;", settle=0.15)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert not find_bar_open(scr), (
                f"incomplete Ctrl+Alt+F prefix must not open find:\n{scr[-800:]}"
            )
            assert scr.count("^F") == 4, (
                f"incomplete Ctrl+Alt+F prefix must not reach cat:\n{scr[-800:]}"
            )
            tui.send(b"7u", settle=0.5)
            assert_find_open(tui, "chunked Ctrl+Alt+F opens terminal find")
            close_find(tui, "chunked Ctrl+Alt+F")

            # 9) Repeat opens find when closed; Release is ignored.
            tui.send(CTRL_ALT_F_KITTY_REPEAT, settle=0.5)
            assert_find_open(tui, "Ctrl+Alt+F repeat opens terminal find")
            close_find(tui, "Ctrl+Alt+F repeat")

            tui.send(CTRL_ALT_F_KITTY_RELEASE, settle=0.4)
            tui.pump(0.15)
            scr = tui.screen_text()
            assert not find_bar_open(scr), (
                f"Ctrl+Alt+F release must not open find:\n{scr[-800:]}"
            )
            assert scr.count("^F") == 4, (
                f"Ctrl+Alt+F release must not reach cat:\n{scr[-800:]}"
            )

            # 10) Alternate screen 中 Ctrl+Alt+Up / Down 透传给内部程序而不是被拦截为 prompt jump。
            tui.send(b"\x03", settle=0.30)  # Ctrl+C 结束前一个 cat -v 回到 shell
            tui.send("printf '\\033[?1049h'; cat -v\r", settle=0.45)
            tui.send(b"\x1b[1;7A\r", settle=0.20)
            tui.send(b"\x1b[1;7B\r", settle=0.25)
            wait_for(
                tui,
                lambda s: "^[[1;7A" in s and "^[[1;7B" in s,
                "Ctrl+Alt+Up/Down passthrough inside alternate screen",
            )
            tui.send(b"\x03", settle=0.25)
            tui.send("printf '\\033[?1049l'\r", settle=0.25)

            # Ctrl+J cycles the panel: from the normal split it first maximizes
            # (PROBLEMS stays visible), so press it twice to reach the hidden
            # state; then `:qa!` goes to croft and exit cleanly.
            tui.send(b"\x0a", settle=0.5)
            tui.send(b"\x0a", settle=0.5)
            wait_for(
                tui,
                lambda s: "PROBLEMS" not in s,
                "two Ctrl+J presses hide the terminal panel",
            )
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("TERMINAL CTRL+F PASSTHROUGH / CTRL+ALT+F FIND REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
