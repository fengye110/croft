#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Explorer keyboard navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and drives the Explorer with
real key bytes / escape sequences:

  * plain j / k move the tree selection down / up;
  * Enter and plain o expand and collapse a folder;
  * Enter and plain o open a file and hand focus to the editor;
  * Ctrl+O in the Explorer is a no-op (it stays the editor's chord);
  * Shift+B still type-ahead jumps to a matching name.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/explorer_keyboard_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/EXPLORER_KEYBOARD.md.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

F6 = b"\x1b[17~"
CTRL_O = b"\x0f"


def wait_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still on screen; tail:\n{last[-800:]}")


def focus_tree(tui: vt.RealCroftPty) -> None:
    """From the editor: F6 trips editor -> terminal -> tree (panel shown)."""
    tui.send(F6, settle=0.20)
    tui.send(F6, settle=0.30)
    # The focused Explorer tab row draws its title with a solid rule.
    tui.wait_contains("EXPLORER \u2594", timeout=3.0)


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Explorer keyboard Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-explorer-pty-") as ws_str:
        ws = Path(ws_str)
        (ws / "alpha").mkdir()
        one = ws / "alpha" / "one.txt"
        one.write_text("alpha-one\n")
        (ws / "beta").mkdir()
        two = ws / "beta" / "two.txt"
        two.write_text("beta-two\n")
        root_file = ws / "root.txt"
        root_file.write_text("root-file\n")

        # zen=False keeps the Explorer sidebar and the bottom panel on screen.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=root_file, zen=False)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)
            focus_tree(tui)

            # Start from the top row regardless of the initial selection.
            tui.send_keys(["k", "k", "k", "k", "k", "k"])

            # j selects alpha. Ctrl+O must NOT activate the tree row; plain o
            # expands and collapses it.
            tui.send("j", settle=0.15)
            tui.send(CTRL_O, settle=0.30)
            assert "one.txt" not in tui.screen_text(), (
                f"Ctrl+O must not expand a folder in the Explorer:\n"
                f"{tui.screen_text()}"
            )
            tui.send("o", settle=0.25)
            tui.wait_contains("one.txt", timeout=3.0)
            tui.send("o", settle=0.25)
            wait_absent(tui, "one.txt")

            # j selects beta; plain o expands and collapses it too.
            tui.send("j", settle=0.15)
            tui.send("o", settle=0.25)
            tui.wait_contains("two.txt", timeout=3.0)
            tui.send("o", settle=0.25)
            wait_absent(tui, "two.txt")

            # k moves back up to alpha: Enter still expands alpha, not beta.
            tui.send("k", settle=0.15)
            tui.send(b"\r", settle=0.25)
            tui.wait_contains("one.txt", timeout=3.0)

            # j selects alpha/one.txt; plain o opens it and focuses the editor.
            tui.send("j", settle=0.15)
            tui.send("o", settle=0.35)
            tui.wait_contains("alpha-one", timeout=4.0)
            tui.send("l", settle=0.10)
            line, col = tui.wait_status_pos(timeout=3.0)
            assert (line, col) == (1, 2), (
                f"editor must have the keyboard after o (l moved the caret): "
                f"got Ln {line}, Col {col}"
            )

            # Shift+B still type-ahead jumps to beta, and Enter expands it.
            focus_tree(tui)
            tui.send_keys(["k", "k", "k", "k", "k", "k"])
            tui.send("B", settle=0.20)
            tui.send(b"\r", settle=0.25)
            tui.wait_contains("two.txt", timeout=3.0)

            # Back to the editor (tree -> editor) so `:qa!` reaches it.
            tui.send(F6, settle=0.20)
            assert root_file.read_text() == "root-file\n"
            assert one.read_text() == "alpha-one\n"
            assert two.read_text() == "beta-two\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
