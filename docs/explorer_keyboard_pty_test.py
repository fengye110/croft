#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Explorer keyboard navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and drives the Explorer with
real key bytes / escape sequences:

  * plain j / k move the tree selection down / up;
  * plain o on a file collapses the folder holding it (selecting that folder)
    without opening the file; plain o on a folder does nothing;
  * Ctrl+O carries the Enter-style activation: it toggles a folder and opens
    a file in a preview tab, handing focus to the editor;
  * Enter still expands/collapses folders;
  * first-letter typeahead reaches matches inside collapsed folders, expanding
    only the folders that contain a match (and never expanding matchless
    folders), and wraps to the next matching row.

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
        bravo = ws / "beta" / "bravo.txt"
        bravo.write_text("beta-bravo\n")
        (ws / "delta" / "deep").mkdir(parents=True)
        target = ws / "delta" / "deep" / "target.txt"
        target.write_text("delta-target\n")
        (ws / "omega").mkdir()
        echo = ws / "omega" / "echo.txt"
        echo.write_text("omega-echo\n")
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

            # j selects alpha. Plain o no longer toggles a folder; Ctrl+O does.
            tui.send("j", settle=0.15)
            tui.send("o", settle=0.25)
            assert "one.txt" not in tui.screen_text(), (
                f"plain o must not expand a folder in the Explorer:\n"
                f"{tui.screen_text()}"
            )
            tui.send(CTRL_O, settle=0.30)
            tui.wait_contains("one.txt", timeout=3.0)

            # j selects alpha/one.txt; plain o collapses alpha, selects it,
            # and does not open the file (no alpha-one content, no focus loss).
            tui.send("j", settle=0.15)
            tui.send("o", settle=0.25)
            wait_absent(tui, "one.txt")
            assert "alpha-one" not in tui.screen_text(), (
                f"plain o on a file must not open it:\n{tui.screen_text()}"
            )

            # Ctrl+O from the still-selected alpha folder expands it, and
            # again collapses it (the old plain-o toggle now lives here).
            tui.send(CTRL_O, settle=0.25)
            tui.wait_contains("one.txt", timeout=3.0)
            tui.send(CTRL_O, settle=0.25)
            wait_absent(tui, "one.txt")

            # Back to the root row, then type 't': only delta/deep/target.txt
            # matches, so delta expands and target.txt is selected. None of
            # alpha, beta or omega may expand on the way.
            tui.send("k", settle=0.15)
            tui.send("t", settle=0.30)
            tui.wait_contains("target.txt", timeout=3.0)
            screen = tui.screen_text()
            assert "bravo.txt" not in screen, f"beta must stay collapsed:\n{screen}"
            assert "echo.txt" not in screen, f"omega must stay collapsed:\n{screen}"
            assert "one.txt" not in screen, f"alpha must stay collapsed:\n{screen}"

            # A letter with no match leaves the selection on target.txt and
            # expands nothing else.
            tui.send("x", settle=0.25)
            screen = tui.screen_text()
            assert "target.txt" in screen
            assert "echo.txt" not in screen and "bravo.txt" not in screen

            # Ctrl+O now opens target.txt (proving typeahead selected it and
            # focus stayed in the tree) and hands the keyboard to the editor.
            tui.send(CTRL_O, settle=0.35)
            tui.wait_contains("delta-target", timeout=4.0)
            tui.send("l", settle=0.10)
            line, col = tui.wait_status_pos(timeout=3.0)
            assert (line, col) == (1, 2), (
                f"editor must have the keyboard after Ctrl+O (l moved the caret): "
                f"got Ln {line}, Col {col}"
            )

            # Shift+B type-ahead still reaches beta, and Enter still expands it.
            focus_tree(tui)
            tui.send("B", settle=0.25)
            tui.send(b"\r", settle=0.30)
            tui.wait_contains("bravo.txt", timeout=3.0)

            # Back to the editor (tree -> editor) so `:qa!` reaches it.
            tui.send(F6, settle=0.20)
            assert root_file.read_text() == "root-file\n"
            assert one.read_text() == "alpha-one\n"
            assert bravo.read_text() == "beta-bravo\n"
            assert target.read_text() == "delta-target\n"
            assert echo.read_text() == "omega-echo\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
