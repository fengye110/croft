#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Explorer keyboard navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and drives the Explorer with
real key bytes / escape sequences:

  * j / k move the tree selection down / up one row;
  * h collapses the selected folder, or on a file collapses the folder holding
    it and selects that folder; l expands the selected folder;
  * plain o collapses the selected file's folder without opening the file;
    Ctrl+O opens a file or toggles a folder like Enter;
  * opening a file (startup, Go to File, or a real Explorer click) expands the
    folder holding it, centers its row, and paints the active file row plus its
    parent folder row with the accent band even while the editor has focus;
    with TERM=xterm and no COLORTERM (16 colours) the same rows, plus focused
    and unfocused selected rows, keep a visible ANSI blue band;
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
CTRL_P = b"\x10"

# Dark 2026 (the default surfaces theme): chrome #191a1b, accent #3994bc.
# These are the exact fills src/widgets/file_tree/drawing.rs lays on the
# active file row (34% toward accent) and its parent folder row (16%).
THEME_CHROME = (0x19, 0x1A, 0x1B)
THEME_ACCENT = (0x39, 0x94, 0xBC)
THEME_ACCENT_HEX = "#%02x%02x%02x" % THEME_ACCENT
PLAIN_ROW_BG = "#191a1b"


def _mix(a: tuple[int, int, int], b: tuple[int, int, int], t: float) -> str:
    return "#%02x%02x%02x" % tuple(
        round((1.0 - t) * x + t * y) for x, y in zip(a, b)
    )


ACTIVE_FILE_BG = _mix(THEME_CHROME, THEME_ACCENT, 0.34)
ACTIVE_FOLDER_BG = _mix(THEME_CHROME, THEME_ACCENT, 0.16)
FOCUSED_SELECTION_BG = _mix(THEME_CHROME, THEME_ACCENT, 0.46)
# On a 16-colour terminal the accent tints collapse to ANSI Black with the
# chrome, so the tree paints these bands in ANSI Blue (SGR 44, ansi4).
ANSI16_ACTIVE_BG = "ansi4"
ANSI16_PLAIN_BG = "ansi0"


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def panel_bounds(tui: vt.RealCroftPty) -> tuple[int, int]:
    """0-based columns of the Explorer panel's left/right border."""
    for line in tui.screen_text().splitlines():
        if "EXPLORER" in line:
            left = line.find("\u258f")
            right = line.find("\u2595", left + 1)
            if left != -1 and right != -1:
                return left, right
    raise AssertionError(f"Explorer panel border not found:\n{tui.screen_text()}")


def tree_rows(tui: vt.RealCroftPty) -> list[tuple[int, str]]:
    """(0-based screen row, text inside the panel) for the Folders tree rows.

    The row's left border can be ROW_BAR (`▎`) on the active/selected file,
    so the right border is what identifies the panel; the first seam below the
    tree ends the Folders section.
    """
    left, right = panel_bounds(tui)
    lines = tui.screen_text().splitlines()
    rows: list[tuple[int, str]] = []
    started = False
    for y, line in enumerate(lines):
        if not started:
            if "EXPLORER" in line and line.find("\u258f") == left:
                started = True
            continue
        if len(line) <= right or line[right] != "\u2595":
            break
        inner = line[left + 1 : right]
        if inner.lstrip().startswith("\u2581") or inner.lstrip().startswith("\u2588"):
            break
        if any(head in inner for head in ("\u25b8 OUTLINE", "\u25b8 TIMELINE")):
            break
        rows.append((y, inner))
    if not rows:
        raise AssertionError(f"no tree rows found:\n{tui.screen_text()}")
    return rows


def find_tree_row(tui: vt.RealCroftPty, needle: str) -> tuple[int, str]:
    for y, inner in tree_rows(tui):
        if needle in inner:
            return y, inner
    raise AssertionError(f"{needle!r} not in the tree:\n{tui.screen_text()}")


def wait_tree_row(
    tui: vt.RealCroftPty, needle: str, timeout: float = 3.0
) -> tuple[int, str]:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        try:
            return find_tree_row(tui, needle)
        except AssertionError:
            last = tui.screen_text()
    raise AssertionError(f"{needle!r} not in the tree; tail:\n{last[-900:]}")


def wait_tree_row_absent(
    tui: vt.RealCroftPty, needle: str, timeout: float = 3.0
) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = "\n".join(inner for _, inner in tree_rows(tui))
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still in the tree:\n{last}")


def row_cell_style(tui: vt.RealCroftPty, y: int, needle: str) -> tuple[str, str]:
    line = tui.screen_text().splitlines()[y]
    x = line.find(needle)
    if x < 0:
        raise AssertionError(f"{needle!r} not on row {y}: {line!r}")
    return tui.cell_style(x, y)


def wait_active_file_highlight(
    tui: vt.RealCroftPty,
    needle: str,
    bg: str = ACTIVE_FILE_BG,
    timeout: float = 3.0,
) -> tuple[int, str]:
    """Wait for `needle`'s row to carry the active-file band `bg` and bar."""
    left, _ = panel_bounds(tui)
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        try:
            y, inner = find_tree_row(tui, needle)
        except AssertionError:
            last = tui.screen_text()
            continue
        line = tui.screen_text().splitlines()[y]
        _, cell_bg = row_cell_style(tui, y, needle)
        if cell_bg == bg and line[left] == "\u258e":
            return y, inner
        last = tui.screen_text()
    raise AssertionError(
        f"{needle!r} did not get the active-file band/bar "
        f"({bg}, \u258e):\n{last[-900:]}"
    )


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


def wait_tree_focused(tui: vt.RealCroftPty, timeout: float = 3.0) -> None:
    """Wait for the Explorer title's focus rule, accent solid to its far end."""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        for y, line in enumerate(last.splitlines()):
            if "EXPLORER" not in line or "\u2594" not in line:
                continue
            rule = [x for x, ch in enumerate(line) if ch == "\u2594"]
            if rule and all(
                tui.cell_style(x, y)[0] == THEME_ACCENT_HEX for x in rule
            ):
                return
    raise AssertionError(
        f"Explorer is not focused or its rule faded before the far edge; screen:\n{last}"
    )


def focus_tree(tui: vt.RealCroftPty) -> None:
    """From the editor: F6 trips editor -> terminal -> tree (panel shown)."""
    tui.send(F6, settle=0.20)
    tui.send(F6, settle=0.30)
    wait_tree_focused(tui)


def assert_editor_focus_rule_spans_edge(tui: vt.RealCroftPty) -> None:
    """The focused editor's top rule runs through the minimap column to the edge."""
    tui.pump(0.10)
    last = tui.screen_text()
    for y, line in enumerate(last.splitlines()):
        rule = [x for x, ch in enumerate(line) if ch == "\u2594"]
        if len(rule) < 20 or max(rule) < tui.cols - 5:
            continue
        faded = [
            (x, tui.cell_style(x, y)[0])
            for x in rule
            if tui.cell_style(x, y)[0] != THEME_ACCENT_HEX
        ]
        assert not faded, (
            f"focused editor's top rule fades at {faded[:6]} "
            f"(expected {THEME_ACCENT_HEX} across {rule[0]}..{rule[-1]})"
        )
        return
    raise AssertionError(
        f"editor focus rule not found across the window edge; screen:\n{last}"
    )


def assert_terminal_focus_rule(tui: vt.RealCroftPty, timeout: float = 3.0) -> None:
    """The focused terminal pane's top edge stays accent across its width.

    The rule sits below the panel's PROBLEMS/OUTPUT/TERMINAL tab row. A
    regression to the old fading lip leaves the right-hand cells on the
    hairline colour, which this fails on.
    """
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        lines = last.splitlines()
        for y, line in enumerate(lines):
            if "PROBLEMS" not in line or "TERMINAL" not in line:
                continue
            if y + 1 >= len(lines):
                continue
            rule_y = y + 1
            rule = [
                x for x, ch in enumerate(lines[rule_y]) if ch == "\u2594"
            ]
            if len(rule) < 10 or max(rule) < tui.cols - 5:
                continue
            faded = [
                (x, tui.cell_style(x, rule_y)[0])
                for x in rule
                if tui.cell_style(x, rule_y)[0] != THEME_ACCENT_HEX
            ]
            assert not faded, (
                f"focused terminal's top rule fades at {faded[:6]} "
                f"(expected {THEME_ACCENT_HEX} across {rule[0]}..{rule[-1]})"
            )
            return
    raise AssertionError(
        f"terminal focus rule not found or too short; screen:\n{last}"
    )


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

    run_active_file_reveal_and_highlight(croft_bin)
    run_ansi16_active_file_highlight(croft_bin)
    print("EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!")


def run_active_file_reveal_and_highlight(croft_bin: str) -> None:
    """Real PTY: active file/folder highlight, auto-expand+center, h on a file, click."""
    with tempfile.TemporaryDirectory(prefix="croft-explorer-reveal-pty-") as ws_str:
        ws = Path(ws_str)
        for i in range(20):
            (ws / f"aa-{i:02}").mkdir()
        (ws / "beta").mkdir()
        bravo = ws / "beta" / "bravo.txt"
        bravo.write_text("beta-bravo-highlight\n")
        (ws / "delta" / "deep").mkdir(parents=True)
        target = ws / "delta" / "deep" / "target.txt"
        target.write_text("delta-target-highlight\n")
        (ws / "gamma").mkdir()
        clicked = ws / "gamma" / "clicked.txt"
        clicked.write_text("gamma-clicked-highlight\n")
        clicked_after = ws / "gamma" / "z-after.txt"
        clicked_after.write_text("gamma-after-highlight\n")
        for i in range(20):
            (ws / f"zz-{i:02}").mkdir()
        root_file = ws / "root.txt"
        root_file.write_text("root-highlight\n")

        # --open-file at startup goes through the same sync: beta expands,
        # bravo.txt is revealed and active-highlighted while the editor is
        # focused.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=bravo, zen=False)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("beta-bravo-highlight", timeout=5.0)
            tui.wait_contains("EXPLORER", timeout=5.0)
            assert_editor_focus_rule_spans_edge(tui)

            # 1. Startup: bravo.txt wears the active-file band + bar and its
            # parent folder beta wears the softer active-folder band, even
            # though the editor holds the keyboard.
            bravo_y, _ = wait_active_file_highlight(tui, "bravo.txt")
            beta_y, _ = find_tree_row(tui, "beta")
            assert beta_y == bravo_y - 1, (
                f"bravo.txt must sit directly under beta:\n{tui.screen_text()}"
            )
            _, beta_bg = row_cell_style(tui, beta_y, "beta")
            assert beta_bg == ACTIVE_FOLDER_BG, (
                f"beta should wear {ACTIVE_FOLDER_BG}, got {beta_bg}"
            )
            left, _ = panel_bounds(tui)
            lines = tui.screen_text().splitlines()
            assert lines[beta_y][left] == "\u258f", "folder row keeps its border"
            plain_y, _ = find_tree_row(tui, "aa-12")
            assert row_cell_style(tui, plain_y, "aa-12")[1] == PLAIN_ROW_BG, (
                "unchanged rows keep the plain chrome background"
            )

            # 2. Go to File opens a file inside the unopened, compact-folded
            # delta/deep chain: every parent expands, the row is centered in
            # the tree viewport, and both rows are highlighted.
            tui.send(CTRL_P, settle=0.30)
            tui.send("target.txt", settle=0.40)
            tui.send(b"\r", settle=0.50)
            tui.wait_contains("delta-target-highlight", timeout=4.0)
            target_y, _ = wait_active_file_highlight(tui, "target.txt")
            rows = tree_rows(tui)
            dir_y, _ = find_tree_row(tui, "delta/deep")
            assert dir_y == target_y - 1, (
                f"delta/deep must expand above target.txt:\n{tui.screen_text()}"
            )
            assert row_cell_style(tui, dir_y, "delta/deep")[1] == ACTIVE_FOLDER_BG, (
                "the opened file's folder is active-highlighted"
            )
            center_y = (rows[0][0] + rows[-1][0]) // 2
            assert abs(target_y - center_y) <= 1, (
                f"target.txt row {target_y} is not centered in the tree "
                f"viewport {rows[0][0]}..{rows[-1][0]} (center {center_y}):\n"
                f"{tui.screen_text()}"
            )

            # 3. Focus the terminal panel first: its top-edge accent rule must
            # run solid across the whole pane instead of fading after its
            # opening cells. Another F6 lands focus in the tree: h on the
            # selected file collapses its folder (selecting that folder) and l
            # brings the file back. j then selects the file again, and h
            # collapses it a second time.
            tui.send(F6, settle=0.30)
            assert_terminal_focus_rule(tui)
            tui.send(F6, settle=0.30)
            wait_tree_focused(tui)
            tui.send("h", settle=0.30)
            wait_tree_row_absent(tui, "target.txt")
            dir_y, _ = wait_tree_row(tui, "delta/deep")
            assert tui.screen_text().splitlines()[dir_y][left] == "\u258e", (
                "h on a file selects its collapsed folder row"
            )
            tui.send("l", settle=0.30)
            wait_tree_row(tui, "target.txt")
            tui.send("j", settle=0.15)
            tui.send("h", settle=0.30)
            wait_tree_row_absent(tui, "target.txt")
            tui.send("l", settle=0.30)
            wait_tree_row(tui, "target.txt")
            assert tui.wait_contains("delta-target-highlight", timeout=2.0)

            # 4. Real mouse click: expand gamma with one SGR click, then click
            # clicked.txt. A single click previews the file with the keyboard
            # still in the tree (the focused selection wears the stronger
            # band), expands its folder, centers its row, and moves the active
            # folder highlight to gamma. Enter then pins the tab and hands the
            # editor the keyboard, where the active-file band appears.
            gamma_y, _ = find_tree_row(tui, "gamma")
            sgr_left_click(tui, left + 5, gamma_y + 1)
            wait_tree_row(tui, "clicked.txt")
            clicked_y, _ = find_tree_row(tui, "clicked.txt")
            sgr_left_click(tui, left + 5, clicked_y + 1)
            tui.wait_contains("gamma-clicked-highlight", timeout=4.0)
            clicked_y, _ = wait_active_file_highlight(
                tui, "clicked.txt", bg=FOCUSED_SELECTION_BG
            )
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert gamma_y == clicked_y - 1, (
                f"gamma must remain expanded above clicked.txt:\n{tui.screen_text()}"
            )
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ACTIVE_FOLDER_BG, (
                "clicking a file moves the active-folder highlight to its folder"
            )
            rows = tree_rows(tui)
            center_y = (rows[0][0] + rows[-1][0]) // 2
            assert abs(clicked_y - center_y) <= 1, (
                f"clicked.txt row {clicked_y} is not centered in "
                f"{rows[0][0]}..{rows[-1][0]} (center {center_y}):\n"
                f"{tui.screen_text()}"
            )

            # j / k keep following the preview like Up/Down (the tree still
            # holds the keys): j moves to z-after.txt and previews it, k returns
            # to clicked.txt, while gamma stays the active folder.
            tui.send("j", settle=0.35)
            tui.wait_contains("gamma-after-highlight", timeout=3.0)
            after_y, _ = wait_active_file_highlight(
                tui, "z-after.txt", bg=FOCUSED_SELECTION_BG
            )
            clicked_after_j, _ = find_tree_row(tui, "clicked.txt")
            assert after_y > clicked_after_j, (
                f"z-after.txt must sit below clicked.txt:\n{tui.screen_text()}"
            )
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert gamma_y == clicked_after_j - 1, (
                f"gamma must stay expanded while j previews a neighbour:\n{tui.screen_text()}"
            )
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ACTIVE_FOLDER_BG, (
                "j preview keeps gamma as the active folder"
            )
            tui.send("k", settle=0.35)
            tui.wait_contains("gamma-clicked-highlight", timeout=3.0)
            clicked_y, _ = wait_active_file_highlight(
                tui, "clicked.txt", bg=FOCUSED_SELECTION_BG
            )
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert gamma_y == clicked_y - 1, (
                f"gamma must remain above clicked.txt after k:\n{tui.screen_text()}"
            )

            # Enter pins the preview tab and focuses the editor: with the tree
            # out of focus the active-file band (#244352 + bar) returns while
            # gamma keeps the softer active-folder band.
            tui.send(b"\r", settle=0.40)
            clicked_y, _ = wait_active_file_highlight(tui, "clicked.txt")
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert gamma_y == clicked_y - 1, (
                f"gamma must remain expanded above clicked.txt:\n{tui.screen_text()}"
            )
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ACTIVE_FOLDER_BG, (
                "the active folder keeps its band after the editor is focused"
            )
            rows = tree_rows(tui)
            center_y = (rows[0][0] + rows[-1][0]) // 2
            assert abs(clicked_y - center_y) <= 1, (
                f"clicked.txt row {clicked_y} is not centered in "
                f"{rows[0][0]}..{rows[-1][0]} (center {center_y}):\n"
                f"{tui.screen_text()}"
            )

            assert bravo.read_text() == "beta-bravo-highlight\n"
            assert clicked.read_text() == "gamma-clicked-highlight\n"
            assert clicked_after.read_text() == "gamma-after-highlight\n"
            assert target.read_text() == "delta-target-highlight\n"
            assert root_file.read_text() == "root-highlight\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


def run_ansi16_active_file_highlight(croft_bin: str) -> None:
    """Real PTY at 16 colours: the active rows keep a visible ANSI blue band.

    This is the depth `ColorDepth::detect` picks when TERM is a bare `xterm`
    without COLORTERM, where the surfaces accent tints fit to ANSI Black with
    the panel chrome and the band would otherwise disappear behind its bar.
    """
    with tempfile.TemporaryDirectory(prefix="croft-explorer-ansi16-pty-") as ws_str:
        ws = Path(ws_str)
        (ws / "beta").mkdir()
        bravo = ws / "beta" / "bravo.txt"
        bravo.write_text("ansi16-bravo-highlight\n")
        (ws / "gamma").mkdir()
        clicked = ws / "gamma" / "clicked.txt"
        clicked.write_text("ansi16-clicked-highlight\n")
        for i in range(18):
            (ws / f"zz-{i:02}").mkdir()
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=bravo,
            zen=False,
            env_overrides={"TERM": "xterm", "COLORTERM": None},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("ansi16-bravo-highlight", timeout=5.0)
            tui.wait_contains("EXPLORER", timeout=5.0)

            # Startup --open-file: bravo.txt and its parent beta wear a
            # visible ANSI blue band; unchanged rows stay on ANSI black.
            bravo_y, _ = wait_active_file_highlight(
                tui, "bravo.txt", bg=ANSI16_ACTIVE_BG
            )
            beta_y, _ = find_tree_row(tui, "beta")
            assert beta_y == bravo_y - 1, (
                f"bravo.txt must sit directly under beta:\n{tui.screen_text()}"
            )
            assert row_cell_style(tui, beta_y, "beta")[1] == ANSI16_ACTIVE_BG, (
                f"beta should wear {ANSI16_ACTIVE_BG}, got "
                f"{row_cell_style(tui, beta_y, 'beta')[1]}"
            )
            plain_y, _ = find_tree_row(tui, "zz-10")
            assert row_cell_style(tui, plain_y, "zz-10")[1] == ANSI16_PLAIN_BG, (
                "unchanged rows keep ANSI black on a 16-colour terminal"
            )

            # Real click: the highlight moves to clicked.txt and gamma, still
            # visible after the editor takes the keyboard.
            left, _ = panel_bounds(tui)
            gamma_y, _ = find_tree_row(tui, "gamma")
            sgr_left_click(tui, left + 5, gamma_y + 1)
            wait_tree_row(tui, "clicked.txt")
            clicked_y, _ = find_tree_row(tui, "clicked.txt")
            sgr_left_click(tui, left + 5, clicked_y + 1)
            tui.wait_contains("ansi16-clicked-highlight", timeout=4.0)
            clicked_y, _ = wait_active_file_highlight(
                tui, "clicked.txt", bg=ANSI16_ACTIVE_BG
            )
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ANSI16_ACTIVE_BG, (
                "clicking a file moves the 16-colour active band to its folder"
            )

            # The single click left the keyboard in the tree: k moves the
            # focused selection up to the gamma folder, which also wears the
            # visible ANSI blue band and the bar while the preview keeps
            # clicked.txt active and its folder gamma highlighted.
            tui.send("k", settle=0.20)  # clicked.txt -> gamma
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ANSI16_ACTIVE_BG, (
                f"focused selection should wear {ANSI16_ACTIVE_BG}, got "
                f"{row_cell_style(tui, gamma_y, 'gamma')[1]}"
            )
            lines = tui.screen_text().splitlines()
            assert lines[gamma_y][left] == "\u258e", (
                "the focused selection row wears the accent bar"
            )
            clicked_y, _ = wait_active_file_highlight(
                tui, "clicked.txt", bg=ANSI16_ACTIVE_BG
            )
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ANSI16_ACTIVE_BG

            # Click the editor to drop tree focus: the selected gamma row
            # stays visibly banded as the active folder (without the bar),
            # and clicked.txt remains the active file.
            sgr_left_click(tui, 80, 10)
            tui.pump(0.20)
            gamma_y, _ = find_tree_row(tui, "gamma")
            assert row_cell_style(tui, gamma_y, "gamma")[1] == ANSI16_ACTIVE_BG, (
                "the unfocused selection keeps its 16-colour band"
            )
            lines = tui.screen_text().splitlines()
            assert lines[gamma_y][left] == "\u258f", (
                "the unfocused selection row keeps the pane border instead of a bar"
            )
            clicked_y, _ = wait_active_file_highlight(
                tui, "clicked.txt", bg=ANSI16_ACTIVE_BG
            )

            assert bravo.read_text() == "ansi16-bravo-highlight\n"
            assert clicked.read_text() == "ansi16-clicked-highlight\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


if __name__ == "__main__":
    run()
