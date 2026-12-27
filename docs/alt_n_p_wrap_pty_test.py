#!/usr/bin/env python3
"""
Real-environment PTY test for Alt+N / Alt+P wrapping list navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives
it with real Alt key bytes (ESC + letter, as an xterm-256color terminal sends
them):

  * Go to Symbol in Editor: Alt+N moves to the next symbol, Alt+P back; at
    the first symbol Alt+P wraps to the last (sym29), and at the last Alt+N
    wraps back to the first (sym00). Exercised in both the surfaces (Croft
    Loch) and boxed (Croft Black) themes;
  * Go to File (Quick Open) and the Command Palette: Alt+N/Alt+P step one row
    and wrap from the first row to the last and from the last back to the
    first without typing `n`/`p` into the query;
  * a plain ListPicker (Git: View Stash…): the same row and wrap behaviour on
    the rendered list;
  * the editor context menu (Shift+F10, vim off): Alt+N/Alt+P step and wrap
    the highlight;
  * the Search side bar's input keeps Alt+P as Preserve Case (it must not be
    stolen by list navigation when no picker is open).

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/alt_n_p_wrap_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/QUICK_INPUT_NAVIGATION.md.
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import picker_nav_pty_test as pnav  # noqa: E402
import vim_pty_test as vt  # noqa: E402

CTRL_P = pnav.CTRL_P
ENTER = pnav.ENTER
ESC = pnav.ESC
SHIFT_F10 = pnav.SHIFT_F10
SYMBOL_TITLE = pnav.SYMBOL_TITLE
ALT_N = b"\x1bn"
ALT_P = b"\x1bp"
DOWN = b"\x1b[B"
BC_GO_TO_FILE = "Go to File \u2014"
BC_PALETTE = "Command Palette \u2014"


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def wait_row(
    tui: vt.RealCroftPty,
    boxed: bool,
    marker: str,
    pred,
    what: str,
    timeout: float = 4.0,
) -> tuple[int, str]:
    return pnav.wait_selected_row(tui, boxed, marker, pred, what, timeout)


def exercise_symbol(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-altnp-sym-{label}-") as ws_str:
        ws = Path(ws_str)
        body = "".join(f"fn sym{i:02d}() {{}}\n" for i in range(30))
        (ws / "symbols.rs").write_text(body)
        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=ws / "symbols.rs", config=config
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.45)

            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains(BC_GO_TO_FILE)
            else:
                tui.wait_contains("Search files by name")
            tui.send("@", settle=0.30)
            wait_for(
                tui,
                lambda s: SYMBOL_TITLE in s and "Search files by name" not in s,
                f"{label}: `@` opens Go to Symbol",
            )

            first = wait_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: "sym00" in row[1],
                f"{label}: the first symbol is selected",
            )
            y0, line0 = first

            # Alt+N steps down one symbol.
            tui.send(ALT_N, settle=0.25)
            wait_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: "sym01" in row[1],
                f"{label}: Alt+N selects the next Go to Symbol row",
            )

            # Alt+P steps back up one symbol.
            tui.send(ALT_P, settle=0.25)
            back = wait_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and row[1] == line0,
                f"{label}: Alt+P selects the previous Go to Symbol row",
            )
            assert back[1] == line0

            # Alt+P at the first symbol wraps around to the last.
            tui.send(ALT_P, settle=0.35)
            wait_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: "sym29" in row[1],
                f"{label}: Alt+P wraps from sym00 to the last symbol sym29",
            )

            # Alt+N at the last symbol wraps back around to the first.
            tui.send(ALT_N, settle=0.35)
            wrapped = wait_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: "sym00" in row[1],
                f"{label}: Alt+N wraps from sym29 back to sym00",
            )
            assert wrapped[1] == line0, (
                f"{label}: wrapping back to the first symbol restores its row"
            )

            assert "sym" in tui.screen_text()
            tui.send(ESC, settle=0.25)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  Go to Symbol Alt+N/P wrap ({label}): ok")


def exercise_quick_open_and_palette(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-altnp-qo-{label}-") as ws_str:
        ws = Path(ws_str)
        for i in range(1, 31):
            (ws / f"file{i:02d}.rs").write_text(f"// {i}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "file01.rs",
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.45)

            # Go to File.
            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains(BC_GO_TO_FILE)
                go_marker = BC_GO_TO_FILE
            else:
                tui.wait_contains("Search files by name")
                go_marker = ""
            go_first = wait_row(
                tui,
                boxed,
                go_marker,
                lambda row: True,
                f"{label}: the first Go to File row is selected",
            )
            _, go_line0 = go_first

            tui.send(ALT_N, settle=0.25)
            wait_row(
                tui,
                boxed,
                go_marker,
                lambda row: row[1] != go_line0,
                f"{label}: Alt+N moves to the next Go to File row",
            )
            tui.send(ALT_P, settle=0.25)
            wait_row(
                tui,
                boxed,
                go_marker,
                lambda row: row[1] == go_line0,
                f"{label}: Alt+P moves back to the first Go to File row",
            )
            tui.send(ALT_P, settle=0.35)
            wait_row(
                tui,
                boxed,
                go_marker,
                lambda row: row[1] != go_line0,
                f"{label}: Alt+P wraps Go to File from the first to the last row",
            )
            # The wrap moved to the last row; Alt+N from there must wrap
            # back to the first, not stop at the end.
            tui.send(ALT_N, settle=0.35)
            wait_row(
                tui,
                boxed,
                go_marker,
                lambda row: row[1] == go_line0,
                f"{label}: Alt+N wraps Go to File from the last back to the first row",
            )
            assert "Search files by name" in tui.screen_text() or boxed

            # Switch the same query into the Command Palette with `>`.
            tui.send(">", settle=0.30)
            if boxed:
                tui.wait_contains(BC_PALETTE)
                pal_marker = BC_PALETTE
            else:
                tui.wait_contains("Type a command")
                pal_marker = ""
            pal_first = wait_row(
                tui,
                boxed,
                pal_marker,
                lambda row: True,
                f"{label}: the first Command Palette row is selected",
            )
            _, pal_line0 = pal_first

            tui.send(ALT_N, settle=0.25)
            wait_row(
                tui,
                boxed,
                pal_marker,
                lambda row: row[1] != pal_line0,
                f"{label}: Alt+N moves to the next Command Palette row",
            )
            tui.send(ALT_P, settle=0.25)
            wait_row(
                tui,
                boxed,
                pal_marker,
                lambda row: row[1] == pal_line0,
                f"{label}: Alt+P moves back to the first Command Palette row",
            )
            tui.send(ALT_P, settle=0.35)
            wait_row(
                tui,
                boxed,
                pal_marker,
                lambda row: row[1] != pal_line0,
                f"{label}: Alt+P wraps the Command Palette to its last row",
            )
            tui.send(ALT_N, settle=0.35)
            wait_row(
                tui,
                boxed,
                pal_marker,
                lambda row: row[1] == pal_line0,
                f"{label}: Alt+N wraps the Command Palette back to its first row",
            )
            # Alt+P/N must never be typed into the query: the palette is
            # still open with its first row selected, not filtered to "np".
            assert "Command Palette" in tui.screen_text() or "Type a command" in tui.screen_text()

            tui.send(ESC, settle=0.25)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  Quick Open / Command Palette Alt+N/P wrap ({label}): ok")


def prepare_small_stash_repo(ws: Path) -> None:
    def git(*args: str) -> None:
        pnav.git(ws, *args)

    git("init", "-q")
    git("config", "user.email", "test@example.com")
    git("config", "user.name", "Test")
    (ws / "f.txt").write_text("base\n")
    git("add", "f.txt")
    git("commit", "-qm", "init")
    for i in range(1, 4):
        (ws / "f.txt").write_text(f"change {i}\n")
        git("stash", "push", "-q", "-m", f"stash{i:02d}")


def exercise_list(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-altnp-list-{label}-") as ws_str:
        ws = Path(ws_str)
        prepare_small_stash_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            rows=20,
            cols=120,
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.80)

            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains(BC_GO_TO_FILE)
            else:
                tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            if boxed:
                tui.wait_contains(BC_PALETTE)
            else:
                tui.wait_contains("Type a command")
            tui.send("view stash", settle=0.30)
            wait_for(
                tui,
                lambda s: "Git: View Stash" in s,
                f"{label}: the palette lists Git: View Stash",
            )
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "View Stash" in s and "stash@{0}" in s,
                f"{label}: Git: View Stash opens the ListPicker",
            )

            first = wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: "stash@{0}" in row[1],
                f"{label}: the first stash is selected",
            )
            _, line0 = first

            tui.send(ALT_N, settle=0.25)
            wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: "stash@{1}" in row[1],
                f"{label}: Alt+N selects the next ListPicker row",
            )
            tui.send(ALT_P, settle=0.25)
            wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[1] == line0,
                f"{label}: Alt+P returns to the first ListPicker row",
            )

            # Move to the last row with the arrow keys and wrap forward.
            tui.send(DOWN, settle=0.20)
            tui.send(DOWN, settle=0.25)
            last = wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: "stash@{2}" in row[1],
                f"{label}: the last stash row is selected",
            )
            _, last_line = last
            tui.send(ALT_N, settle=0.30)
            wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[1] == line0,
                f"{label}: Alt+N wraps the ListPicker from the last to the first row",
            )
            tui.send(ALT_P, settle=0.30)
            wait_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[1] == last_line,
                f"{label}: Alt+P wraps the ListPicker from the first to the last row",
            )

            tui.send(ESC, settle=0.25)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  ListPicker / stash Alt+N/P wrap ({label}): ok")


def exercise_menu(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-altnp-menu-") as ws_str:
        ws = Path(ws_str)
        (ws / "a.rs").write_text("fn main() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "a.rs",
            config={"vim_mode": False},
        )
        try:
            wait_for(
                tui,
                lambda s: "Ln 1, Col 1" in s,
                "the non-vim editor is ready",
                timeout=8.0,
            )
            tui.pump(0.40)

            tui.send(SHIFT_F10, settle=0.40)
            wait_for(
                tui,
                lambda s: "Go to Definition" in s,
                "Shift+F10 opens the editor context menu",
            )
            first = wait_row(
                tui,
                False,
                "",
                lambda row: "Find in Files"
                in tui.screen_text().splitlines()[row[0]],
                "the first context-menu row is Find in Files",
            )
            menu_lines = tui.screen_text().splitlines()
            top = menu_lines[first[0]]
            assert re.search(r"Ctrl\s*\+\s*Alt\s*\+\s*F", top), (
                f"the Find in Files menu row shows Ctrl+Alt+F: {top!r}"
            )
            assert "Show Definition" in menu_lines[first[0] + 1], (
                f"Show Definition is the second menu row: {menu_lines[first[0] + 1]!r}"
            )
            assert "Go to Definition" in menu_lines[first[0] + 2], (
                f"Go to Definition is the third menu row: {menu_lines[first[0] + 2]!r}"
            )
            _, line0 = first

            tui.send(ALT_N, settle=0.25)
            moved = wait_row(
                tui,
                False,
                "",
                lambda row: row[1] != line0,
                "Alt+N selects the next context-menu row",
            )
            second_line = moved[1]

            tui.send(ALT_P, settle=0.25)
            wait_row(
                tui,
                False,
                "",
                lambda row: row[1] == line0,
                "Alt+P returns to the first context-menu row",
            )

            # Alt+P from the first row wraps to the last selectable row.
            tui.send(ALT_P, settle=0.35)
            wrapped = wait_row(
                tui,
                False,
                "",
                lambda row: row[1] != line0 and row[1] != second_line,
                "Alt+P wraps the menu from the first row to the last row",
            )
            wrap_line = wrapped[1]

            # Alt+N from that last row wraps back to the first.
            tui.send(ALT_N, settle=0.35)
            wait_row(
                tui,
                False,
                "",
                lambda row: row[1] == line0,
                "Alt+N wraps the menu from the last row back to the first",
            )
            assert wrap_line not in ("", line0)

            tui.send(ESC, settle=0.25)
            wait_for(
                tui,
                lambda s: "Find in Files" not in s and "Show Definition" not in s,
                "Esc closes the context menu",
            )
            tui.send(b"\x11", settle=0.10)  # Ctrl+Q: quit outside vim mode
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Editor context menu Alt+N/P wrap (vim off): ok")


def exercise_search_alt_p(croft_bin: str) -> None:
    """Alt+P in the Search side bar input still toggles Preserve Case."""
    with tempfile.TemporaryDirectory(prefix="croft-altnp-search-") as ws_str:
        ws = Path(ws_str)
        (ws / "a.rs").write_text("fn main() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "a.rs",
            config={"vim_mode": False},
        )
        try:
            wait_for(
                tui,
                lambda s: "Ln 1, Col 1" in s,
                "the non-vim editor is ready",
                timeout=8.0,
            )
            tui.pump(0.40)

            # Open the palette and run View: Show Search to focus the
            # Search side bar's query input.
            tui.send(CTRL_P, settle=0.30)
            tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            tui.wait_contains("Type a command")
            tui.send("show search", settle=0.30)
            wait_for(
                tui,
                lambda s: "View: Show Search" in s,
                "the palette lists View: Show Search",
            )
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "SEARCH" in s and "Command Palette" not in s,
                "View: Show Search focuses the Search side bar",
            )

            tui.send(ALT_P, settle=0.30)
            wait_for(
                tui,
                lambda s: "Preserve Case on" in s,
                "Alt+P in the Search query toggles Preserve Case on",
            )
            tui.send(ALT_P, settle=0.30)
            wait_for(
                tui,
                lambda s: "Preserve Case off" in s,
                "a second Alt+P toggles Preserve Case back off",
            )
            assert "View: Show Search" not in tui.screen_text(), (
                "Alt+P must not reopen a picker while the Search input has the keys"
            )

            tui.send(b"\x11", settle=0.10)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Search side bar Alt+P Preserve Case: ok")


def _sgr_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def _find_text_cell(screen: str, needle: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        x = line.find(needle)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} not found:\n{screen}")


def exercise_settings_branch_path_and_submenu(croft_bin: str) -> None:
    """补充覆盖 SettingsEditor、BranchPicker、PathPicker 与子菜单内 Alt+N/P 回绕。"""
    with tempfile.TemporaryDirectory(prefix="croft-altnp-more-") as root_str:
        root = Path(root_str)
        ws = root / "repo"
        ws2 = root / "other_ws"
        ws.mkdir()
        ws2.mkdir()
        (ws / "alpha.txt").write_text("alpha\n")
        (ws / "beta.txt").write_text("beta\n")
        (ws / "gamma.txt").write_text("gamma\n")
        (ws2 / "other.txt").write_text("other\n")

        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=ws, check=True)
        subprocess.run(["git", "config", "user.name", "Tester"], cwd=ws, check=True)
        subprocess.run(["git", "config", "user.email", "t@example.com"], cwd=ws, check=True)
        subprocess.run(["git", "add", "."], cwd=ws, check=True)
        subprocess.run(["git", "commit", "-q", "-m", "init"], cwd=ws, check=True)
        for br in ("br-alpha", "br-beta", "br-zeta"):
            subprocess.run(["git", "branch", br], cwd=ws, check=True)

        # 1. SettingsEditor + BranchPicker + PathPicker
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            zen=False,
            cols=120,
            rows=30,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.40)

            # 1a) SettingsEditor Alt+P/Alt+N 回绕且不写入搜索框
            tui.send(CTRL_P, settle=0.25)
            tui.wait_contains("Search files by name")
            tui.send(">Open Settings (UI)", settle=0.35)
            wait_for(tui, lambda s: "Preferences: Open Settings (UI)" in s, "Open Settings (UI) 命令")
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "auto_save ·" in s and "Save edited files" in s,
                "打开 SettingsEditor 且默认选中首项 auto_save",
            )
            tui.send(ALT_P, settle=0.30)
            wait_for(
                tui,
                lambda s: "auto_save ·" not in s and "Default" in s,
                "Settings Alt+P 从首行回绕至末行",
            )
            tui.send(ALT_N, settle=0.30)
            wait_for(
                tui,
                lambda s: "auto_save ·" in s and "Save edited files" in s,
                "Settings Alt+N 从末行回绕至首行 auto_save",
            )
            tui.send(ESC, settle=0.25)

            # 1b) BranchPicker Alt+P/Alt+N 回绕
            tui.send(CTRL_P, settle=0.25)
            tui.wait_contains("Search files by name")
            tui.send(">Git: Checkout to", settle=0.35)
            wait_for(tui, lambda s: "Git: Checkout to" in s, "Git: Checkout to 命令")
            tui.send(ENTER, settle=0.45)
            wait_for(tui, lambda s: "br-zeta" in s, "BranchPicker 列出分支")
            first_br = wait_row(tui, False, "", lambda r: True, "BranchPicker 首行高亮")
            tui.send(ALT_P, settle=0.30)
            last_br = wait_row(
                tui,
                False,
                "",
                lambda r: r[1] != first_br[1],
                "BranchPicker Alt+P 回绕至末行",
            )
            assert last_br[1] != first_br[1]
            tui.send(ALT_N, settle=0.30)
            wait_row(
                tui,
                False,
                "",
                lambda r: r[1] == first_br[1],
                "BranchPicker Alt+N 回绕至首行",
            )
            tui.send(ESC, settle=0.25)

            # 1c) PathPicker Alt+P/Alt+N 回绕
            lines = tui.screen_text().splitlines()
            fx, fy = None, None
            for y, line in enumerate(lines[:10]):
                col = line[:4].find("F")
                if col >= 0:
                    for py in range(max(0, y - 3), y):
                        pcol = lines[py][:4].find("·")
                        if pcol >= 0:
                            fx, fy = pcol + 1, py + 1
                            break
                    break
            assert fx is not None and fy is not None, "找不到活动栏 File 图标"
            tui.send(_sgr_click(fx, fy), settle=0.25)
            screen = wait_for(tui, lambda s: "Open File" in s and "Open Recent" in s, "File 菜单")
            ox, oy = _find_text_cell(screen, "Open File")
            tui.send(_sgr_click(ox, oy), settle=0.35)
            wait_for(tui, lambda s: "Current folder" in s and "gamma.txt" in s, "PathPicker 打开")
            # PathPicker 默认跳过 `..` 选中 alpha.txt（索引 1），先 Alt+P 到 `..`，再 Alt+P 回绕到末项 gamma.txt
            tui.send(ALT_P, settle=0.25)
            pnav.wait_path_selected(tui, lambda r: ".." in r[1], "PathPicker Alt+P 到 ..")
            tui.send(ALT_P, settle=0.25)
            pnav.wait_path_selected(tui, lambda r: "gamma.txt" in r[1], "PathPicker Alt+P 回绕到末项")
            tui.send(ALT_N, settle=0.25)
            pnav.wait_path_selected(tui, lambda r: ".." in r[1], "PathPicker Alt+N 回绕到首项 ..")
            tui.send(ESC, settle=0.25)

            # 1d) File → Open Recent 子菜单内 Alt+N/P 回绕
            # 当前 recent.json 已有 ws，因此子菜单至少包含 Reopen Closed Editor、repo、Clear Recently Opened
            tui.send(_sgr_click(fx, fy), settle=0.25)
            screen = wait_for(tui, lambda s: "Open Recent" in s, "再次打开 File 菜单")
            rx, ry = _find_text_cell(screen, "Open Recent")
            tui.send(_sgr_click(rx, ry), settle=0.25)
            wait_for(tui, lambda s: "Reopen Closed Editor" in s and "Clear Recently Opened" in s, "Open Recent 子菜单")

            def _submenu_selected(s: str) -> str:
                # 排除最左侧活动栏/Explorer（列 < 16），只在右侧子菜单区域查 ROW_BAR
                for line in s.splitlines():
                    idx = line.find(pnav.ROW_BAR, 16)
                    if idx >= 16:
                        return line[idx:]
                return ""

            # 子菜单首项为 Reopen Closed Editor，按 Alt+P 应回绕到 Clear Recently Opened，再按 Alt+N 回到 Reopen Closed Editor
            tui.send(ALT_P, settle=0.25)
            wait_for(tui, lambda s: "Clear Recently Opened" in _submenu_selected(s), "子菜单 Alt+P 回绕至末项")
            tui.send(ALT_N, settle=0.25)
            wait_for(tui, lambda s: "Reopen Closed Editor" in _submenu_selected(s), "子菜单 Alt+N 回绕至首项")

            tui.send(ESC, settle=0.20)
            tui.send(ESC, settle=0.20)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  SettingsEditor / BranchPicker / PathPicker / Submenu Alt+N/P wrap: ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Alt+N/Alt+P wrapping list navigation Real PTY test...")
    for boxed in (False, True):
        exercise_symbol(croft_bin, boxed)
        exercise_quick_open_and_palette(croft_bin, boxed)
        exercise_list(croft_bin, boxed)
    exercise_menu(croft_bin)
    exercise_search_alt_p(croft_bin)
    exercise_settings_branch_path_and_submenu(croft_bin)
    print("ALT+N/ALT+P WRAP NAVIGATION REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
