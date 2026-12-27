#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Vim Ex split abbreviations.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and types real Ex commands:

  * `:vs`, `:vsp`, `:vspl`, `:vspli`, `:vsplit` create side-by-side splits
    (left.txt and right.txt bodies share one screen row);
  * `:sp`, `:spl`, `:spli`, `:split` stack the groups top/bottom (bodies are
    on different screen rows);
  * a file argument opens in the new focused group while the old group keeps
    its file;
  * `Ctrl+w h` returns to the left group, and saved files prove which group
    received the edits.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/vim_vsplit_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/VIM_VSPLIT.md.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

VSPLIT_ABBR = ("vs", "vsp", "vspl", "vspli", "vsplit")
SPLIT_ABBR = ("sp", "spl", "spli", "split")
LEFT_MARK = "LEFT_BODY_MARK"
RIGHT_MARK = "RIGHT_BODY_MARK"


def wait_marks(tui: vt.RealCroftPty, want_same_line: bool, timeout: float = 4.0) -> str:
    """Wait until both file bodies render, same row (side by side) or not."""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        left_rows = {
            row
            for row, line in enumerate(last.splitlines(), start=1)
            if LEFT_MARK in line
        }
        right_rows = {
            row
            for row, line in enumerate(last.splitlines(), start=1)
            if RIGHT_MARK in line
        }
        if not left_rows or not right_rows:
            continue
        if bool(left_rows & right_rows) == want_same_line:
            return last
    kind = "side-by-side (one row)" if want_same_line else "top/bottom (separate rows)"
    raise AssertionError(f"expected {kind} split not rendered:\n{last}")


def wait_file_contains(path: Path, needle: str, timeout: float = 4.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if needle in path.read_text():
            return
        time.sleep(0.05)
    raise AssertionError(f"{path} never contained {needle!r}: {path.read_text()!r}")


def ctrl_w(tui: vt.RealCroftPty, key: str) -> None:
    tui.send(b"\x17", settle=0.05)
    tui.send(key, settle=0.15)


def append_and_save(tui: vt.RealCroftPty, suffix: str) -> None:
    tui.send(f"A{suffix}", settle=0.08)
    tui.send(b"\x1b", settle=0.06)
    tui.ex("w", wait=0.25)


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Vim :vsp / :sp abbreviation Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-vim-vsplit-pty-") as ws_str:
        ws = Path(ws_str)
        left = ws / "left.txt"
        right = ws / "right.txt"
        left.write_text(LEFT_MARK + "\n")
        right.write_text(RIGHT_MARK + "\n")

        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=left, rows=40, cols=140
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains(LEFT_MARK, timeout=5.0)

            # Every `:vs[plit]` abbreviation makes a side-by-side split and
            # opens right.txt in the new focused group.
            for abbr in VSPLIT_ABBR:
                tui.ex("only", wait=0.20)
                tui.ex("e left.txt", wait=0.30)
                tui.ex(f"{abbr} right.txt", wait=0.35)
                screen = wait_marks(tui, want_same_line=True)
                assert "Unknown command" not in screen, (
                    f":{abbr} was rejected:\n{screen}"
                )

            # Every `:sp[lit]` abbreviation stacks left.txt above right.txt.
            for abbr in SPLIT_ABBR:
                tui.ex("only", wait=0.20)
                tui.ex("e left.txt", wait=0.30)
                tui.ex(f"{abbr} right.txt", wait=0.35)
                screen = wait_marks(tui, want_same_line=False)
                assert "Unknown command" not in screen, (
                    f":{abbr} was rejected:\n{screen}"
                )

            # Back to one group; `:vsp right.txt` focuses the new right group.
            tui.ex("only", wait=0.20)
            tui.ex("e left.txt", wait=0.30)
            tui.ex("vsp right.txt", wait=0.35)
            wait_marks(tui, want_same_line=True)
            append_and_save(tui, "_REDIT")
            wait_file_contains(right, f"{RIGHT_MARK}_REDIT")
            assert left.read_text() == LEFT_MARK + "\n", (
                "editing the right group must not touch left.txt"
            )

            # `Ctrl+w h` focuses the left group; the edit lands in left.txt.
            ctrl_w(tui, "h")
            append_and_save(tui, "_LEDIT")
            wait_file_contains(left, f"{LEFT_MARK}_LEDIT")
            assert right.read_text() == RIGHT_MARK + "_REDIT\n"

            # `:sp right.txt` from the single left group stacks a new focused
            # bottom group holding right.txt.
            tui.ex("only", wait=0.20)
            tui.ex("sp right.txt", wait=0.35)
            wait_marks(tui, want_same_line=False)
            append_and_save(tui, "_SEDIT")
            wait_file_contains(right, f"{RIGHT_MARK}_REDIT_SEDIT")
            assert left.read_text() == LEFT_MARK + "_LEDIT\n"

            tui.ex("only", wait=0.20)
            # 非法拼写仍报 Unknown command
            tui.ex("vspx", wait=0.25)
            screen = tui.wait_contains("Unknown command: vspx", timeout=4.0)
            assert "Unknown command: vspx" in screen

            # 无磁盘路径的空白缓冲执行 :vsp / :sp 带文件参数时，分屏失败不得覆盖当前缓冲
            tui.ex("enew", wait=0.25)
            tui.send("iUNSAVED_BUF_MARK", settle=0.08)
            tui.send(b"\x1b", settle=0.06)
            tui.wait_contains("UNSAVED_BUF_MARK", timeout=4.0)
            for cmd in ("vsp right.txt", "sp right.txt"):
                tui.ex(cmd, wait=0.30)
                screen = tui.wait_contains("save the file first", timeout=4.0)
                assert "Cannot spl" in screen, (
                    f":{cmd} expected Cannot split status:\n{screen}"
                )
                assert "UNSAVED_BUF_MARK" in screen, (
                    f":{cmd} on unsaved buffer must keep current buffer:\n{screen}"
                )
                assert RIGHT_MARK not in screen, (
                    f":{cmd} failed split must not open target file in current group:\n{screen}"
                )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
            assert left.read_text() == LEFT_MARK + "_LEDIT\n"
            assert right.read_text() == RIGHT_MARK + "_REDIT_SEDIT\n"
        finally:
            tui.close()

    print("VIM VSPLIT REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
