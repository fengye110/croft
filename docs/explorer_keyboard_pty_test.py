#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Explorer keyboard navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and drives the Explorer with
real key bytes / escape sequences:

  * j / k move the tree selection down / up one row;
  * h collapses and l expands the selected folder;
  * plain o collapses the selected file's folder without opening the file;
    Ctrl+O opens a file or toggles a folder like Enter;
  * / opens Explorer name search, shows the query on the EXPLORER header line,
    centers the first substring match (including names in an unopened compact
    folder chain), keeps Ctrl+W in the query field under vim mode, and
    Enter-confirmed n / p step through matches while Esc cancels search mode;
    hidden matches under collapsed folders expand only the folders that hold
    them and stepping still works after `l` expands a compact match.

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


def tree_screen(tui: vt.RealCroftPty) -> str:
    """Only the Explorer side panel, excluding editor tabs / status bar text."""
    lines = []
    for line in tui.screen_text().splitlines():
        start = line.find("\u258f")
        end = line.find("\u2595", start + 1)
        if start != -1 and end != -1:
            lines.append(line[start + 1 : end])
    return "\n".join(lines)


def wait_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still on screen; tail:\n{last[-800:]}")


def wait_tree_contains(
    tui: vt.RealCroftPty, needle: str, timeout: float = 3.0
) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tree_screen(tui)
        if needle in last:
            return
    raise AssertionError(f"{needle!r} not in the Explorer; tail:\n{last[-800:]}")


def wait_tree_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tree_screen(tui)
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still in the Explorer:\n{tui.screen_text()}")


def focus_tree(tui: vt.RealCroftPty) -> None:
    """From the editor: F6 trips editor -> terminal -> tree (panel shown)."""
    tui.send(F6, settle=0.20)
    tui.send(F6, settle=0.30)
    # The focused Explorer title draws its label (optionally with a search
    # query) followed by a solid rule.
    deadline = time.monotonic() + 3.0
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        for line in last.splitlines():
            if "EXPLORER" in line and "\u2594" in line:
                return
    raise AssertionError(f"Explorer is not focused; screen:\n{last}")


def screen_row(tui: vt.RealCroftPty, needle: str) -> int:
    for y, line in enumerate(tui.screen_text().splitlines()):
        if needle in line:
            return y
    raise AssertionError(f"{needle!r} not on screen:\n{tui.screen_text()}")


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
        delta_file = ws / "delta-file.txt"
        delta_file.write_text("delta-file-opened\n")
        (ws / "omega").mkdir()
        echo = ws / "omega" / "echo.txt"
        echo.write_text("omega-echo\n")
        # Enough rows to scroll: the search match sits in the middle of the
        # workspace list so centering moves it to the middle of the viewport.
        for i in range(20):
            (ws / f"aa-{i:02}.txt").write_text(f"aa {i}\n")
        needle = ws / "needle-match.txt"
        needle.write_text("needle-file\n")
        root_file = ws / "root.txt"
        root_file.write_text("root-file\n")
        zebra_target = ws / "zebra-target.txt"
        zebra_target.write_text("zebra-target\n")
        for i in range(20):
            (ws / f"zz-{i:02}.txt").write_text(f"zz {i}\n")

        # zen=False keeps the Explorer sidebar and the bottom panel on screen.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=root_file, zen=False)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)
            focus_tree(tui)

            # Start from the top row regardless of the initial selection.
            tui.send_keys(["k", "k", "k", "k", "k", "k"])

            # The initial tree shows only the compact chain's top folder
            # (`delta`, folding `delta/deep`): searching the folded-in folder
            # name must open the chain and reveal target.txt, and h folds it
            # back so the later /target search still has a hidden match.
            tui.send("/", settle=0.10)
            tui.send("deep", settle=0.35)
            tui.wait_contains("EXPLORER /deep", timeout=3.0)
            wait_tree_contains(tui, "target.txt")
            tui.send(b"\x1b", settle=0.25)
            wait_absent(tui, "EXPLORER /deep")
            tui.send("h", settle=0.25)
            wait_tree_absent(tui, "target.txt")

            # Searching a compact folder match, confirming, expanding it with
            # l (which folds the row to delta/deep) and pressing n must advance
            # to the next match delta-file.txt; Ctrl+O opens that file.
            tui.send("/", settle=0.10)
            tui.send("delta", settle=0.35)
            tui.wait_contains("EXPLORER /delta", timeout=3.0)
            tui.send(b"\r", settle=0.15)
            tui.send("l", settle=0.25)
            wait_tree_contains(tui, "target.txt")
            tui.send("n", settle=0.25)
            tui.send(CTRL_O, settle=0.35)
            tui.wait_contains("delta-file-opened", timeout=4.0)
            focus_tree(tui)
            tui.send(b"\x1b", settle=0.25)
            wait_absent(tui, "EXPLORER /delta")

            # Fold delta/deep again so /target still reaches a hidden match.
            tui.send("/", settle=0.10)
            tui.send("deep", settle=0.35)
            tui.wait_contains("EXPLORER /deep", timeout=3.0)
            wait_tree_contains(tui, "target.txt")
            tui.send(b"\x1b", settle=0.25)
            wait_absent(tui, "EXPLORER /deep")
            tui.send("h", settle=0.25)
            wait_tree_absent(tui, "target.txt")

            # '/' starts search: the query shows on the EXPLORER header,
            # Backspace edits it while typing, and the first substring match
            # is centered in the tree viewport. Ctrl+W stays in the query
            # input under vim mode instead of arming the window prefix.
            tui.send("/", settle=0.15)
            tui.wait_contains("EXPLORER /", timeout=3.0)
            tui.send("needleX", settle=0.35)
            tui.wait_contains("EXPLORER /needleX", timeout=3.0)
            tui.send(b"\x17", settle=0.15)
            tui.send("y", settle=0.25)
            tui.wait_contains("EXPLORER /needleXy", timeout=3.0)
            tui.send(b"\x7f", settle=0.20)
            tui.send(b"\x7f", settle=0.20)
            tui.wait_contains("EXPLORER /needle ", timeout=3.0)
            tui.wait_contains("needle-match.txt", timeout=3.0)
            match_row = screen_row(tui, "needle-match.txt")
            assert 8 <= match_row <= 22, (
                f"first search match should be centered, found at screen row {match_row}:\n"
                f"{tui.screen_text()}"
            )
            # Enter confirms search mode; Esc clears it and its header query.
            tui.send(b"\r", settle=0.20)
            tui.send(b"\x1b", settle=0.25)
            wait_absent(tui, "/needle")

            # Jump to alpha with search, then exercise l / j / o / Ctrl+O / h.
            tui.send("/", settle=0.10)
            tui.send("alpha", settle=0.25)
            tui.wait_contains("EXPLORER /alpha", timeout=3.0)
            tui.send(b"\r", settle=0.15)
            tui.send(b"\x1b", settle=0.20)
            wait_absent(tui, "/alpha")

            # l expands alpha, j selects one.txt, o collapses alpha and
            # selects it without opening one.txt, l expands it again.
            tui.send("l", settle=0.25)
            wait_tree_contains(tui, "one.txt")
            tui.send("j", settle=0.15)
            tui.send("o", settle=0.25)
            wait_tree_absent(tui, "one.txt")
            assert "alpha-one" not in tui.screen_text(), (
                f"plain o on a file must not open it:\n{tui.screen_text()}"
            )
            tui.send("l", settle=0.25)
            wait_tree_contains(tui, "one.txt")

            # j selects one.txt; Ctrl+O opens it and hands focus to the editor.
            tui.send("j", settle=0.15)
            tui.send(CTRL_O, settle=0.35)
            tui.wait_contains("alpha-one", timeout=4.0)
            tui.send("l", settle=0.10)
            line, col = tui.wait_status_pos(timeout=3.0)
            assert (line, col) == (1, 2), (
                f"editor must have the keyboard after Ctrl+O (l moved the caret): "
                f"got Ln {line}, Col {col}"
            )

            # Back in the tree: k moves up to alpha, h collapses it, l expands
            # it again, proving j/k/h/l navigation on a folder.
            focus_tree(tui)
            tui.send("k", settle=0.15)
            tui.send("h", settle=0.25)
            wait_tree_absent(tui, "one.txt")
            tui.send("l", settle=0.25)
            wait_tree_contains(tui, "one.txt")

            # '/target' finds a hidden match under delta/deep, expands only
            # that branch (omega stays collapsed), then Enter and n / p cycle
            # between the hidden match and the root-level zebra-target.txt.
            tui.send("/", settle=0.10)
            tui.send("target", settle=0.35)
            tui.wait_contains("EXPLORER /target", timeout=3.0)
            wait_tree_contains(tui, "target.txt")
            screen = tree_screen(tui)
            assert "echo.txt" not in screen, f"omega must stay collapsed:\n{screen}"
            tui.send(b"\r", settle=0.15)
            tui.send("n", settle=0.25)
            tui.send(CTRL_O, settle=0.35)
            tui.wait_contains("zebra-target", timeout=4.0)

            focus_tree(tui)
            tui.send("p", settle=0.25)
            tui.send(CTRL_O, settle=0.35)
            tui.wait_contains("delta-target", timeout=4.0)

            # Esc cancels search mode and removes its query from the header.
            focus_tree(tui)
            tui.send(b"\x1b", settle=0.25)
            wait_absent(tui, "/target")

            # Back to the editor (tree -> editor) so `:qa!` reaches it.
            tui.send(F6, settle=0.20)
            assert root_file.read_text() == "root-file\n"
            assert one.read_text() == "alpha-one\n"
            assert bravo.read_text() == "beta-bravo\n"
            assert delta_file.read_text() == "delta-file-opened\n"
            assert target.read_text() == "delta-target\n"
            assert echo.read_text() == "omega-echo\n"
            assert needle.read_text() == "needle-file\n"
            assert zebra_target.read_text() == "zebra-target\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
