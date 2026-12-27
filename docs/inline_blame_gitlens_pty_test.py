#!/usr/bin/env python3
"""
Real-environment PTY test for the GitLens inline blame position and the
settings gear menu's Show GitLens quick toggle.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives it
with real mouse and keyboard bytes:

  * inline blame aligns at a fixed 120 display-cell column from the text edge
    for lines up to 120 cells (a short 41-cell line leaves a 79-cell gap);
  * switching the status bar's Tab Size leaves that fixed alignment alone;
  * a line wider than 120 display cells puts blame two cells past its own end:
    a 160-cell line has a 2-cell gap, and 40 tabs + `;` is 81 cells (gap 39)
    at Tab Size 2 but 161 cells (gap 2) at Tab Size 4;
  * the settings gear menu's `Show GitLens: on` row flips the existing
    `disable_inline_blame` setting to off: the annotation disappears, the
    menu reopens as `Show GitLens: off`, and config.json persists the flag;
  * a fresh process started with the saved config shows no blame and the menu
    reads `Show GitLens: off`; clicking it back on restores the annotation
    at the fixed 120-cell column.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/inline_blame_gitlens_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

GEAR_FALLBACK = "*"
AUTHOR = "GitLens Tester"
SUMMARY = "update: rnpce -> mce"
LINE = "int mce_vsi_rebuild(struct mce_vsi *vsi);"
LONG_LINE = "x" * 159 + ";"
TAB_LINE = "\t" * 40 + ";"
EXPECTED_FILE = f"{LINE}\n{LONG_LINE}\n{TAB_LINE}\n"
FIXED_COLUMN = 120
DOWN = b"\x1b[B"


def git(ws: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args],
        cwd=ws,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )


def prepare_repo(ws: Path) -> Path:
    file = ws / "mce.c"
    file.write_text(EXPECTED_FILE)
    git(ws, "init", "-q")
    git(ws, "config", "user.name", AUTHOR)
    git(ws, "config", "user.email", "gitlens@example.com")
    git(ws, "add", "mce.c")
    git(ws, "commit", "-qm", SUMMARY)
    return file


def wait_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still on screen; tail:\n{last[-1500:]}")


def blame_gap(screen: str) -> int | None:
    """Cells between the line's ending `;` and the author on the blame row."""
    for line in screen.splitlines():
        author_at = line.find(AUTHOR)
        if author_at < 0:
            continue
        semi = line.rfind(";", 0, author_at)
        if semi < 0:
            continue
        return author_at - (semi + 1)
    return None


def wait_blame_gap(tui: vt.RealCroftPty, expected: int, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    last_gap = None
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        last_gap = blame_gap(last)
        if last_gap == expected:
            return last
    raise AssertionError(
        f"inline blame gap was {last_gap!r}, expected {expected}; tail:\n{last[-1500:]}"
    )


def find_text_pos(screen: str, label: str) -> tuple[int, int]:
    """1-based (col, row) of `label` on screen, matching cells by character index."""
    for row, line in enumerate(screen.splitlines(), start=1):
        col = line.find(label)
        if col >= 0:
            return col + 1, row
    raise AssertionError(f"{label!r} not found on screen:\n{screen[-1500:]}")


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def find_gear(screen: str) -> tuple[int, int]:
    """1-based (col, row) of the bottom-anchored gear fallback glyph."""
    lines = screen.splitlines()
    for row in range(len(lines) - 1, -1, -1):
        col = lines[row].find(GEAR_FALLBACK)
        if 0 <= col < 4:
            return col + 1, row + 1
    raise AssertionError(f"gear glyph not found:\n{screen[-1500:]}")


def click_gear_menu_row(tui: vt.RealCroftPty, label: str) -> str:
    screen = tui.screen_text()
    gear_col, gear_row = find_gear(screen)
    sgr_left_click(tui, gear_col, gear_row)
    screen = tui.wait_contains("Help", timeout=3.0)
    col, row = find_text_pos(screen, label)
    sgr_left_click(tui, col, row)
    return screen


def click_status_indent(tui: vt.RealCroftPty, current: str, want: str) -> None:
    screen = tui.wait_contains(current, timeout=3.0)
    for row, line in enumerate(screen.splitlines(), start=1):
        if "Ln " in line and current in line:
            # The rightmost occurrence is the clickable status-bar pill; the
            # last action's status message in the middle can repeat the text.
            col = line.rfind(current) + 1
            sgr_left_click(tui, col, row)
            break
    else:
        raise AssertionError(f"status bar {current!r} not found:\n{screen[-1500:]}")

    screen = tui.wait_contains(want, timeout=3.0)
    for row, line in enumerate(screen.splitlines(), start=1):
        if "Ln " not in line and want in line:
            col = line.find(want) + 1
            sgr_left_click(tui, col, row)
            break
    else:
        raise AssertionError(f"indent menu item {want!r} not found:\n{screen[-1500:]}")


def read_config(tui: vt.RealCroftPty) -> dict:
    path = tui.xdg_config / "croft" / "config.json"
    return json.loads(path.read_text())


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Inline blame GitLens 120-column position and quick-toggle Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-gitlens-pty-") as ws_str:
        ws = Path(ws_str)
        file = prepare_repo(ws)

        # First process: short line, long lines, Tab Size switch, then toggle.
        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=file, zen=False, rows=40, cols=300
        )
        saved_config: dict
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains(LINE, timeout=5.0)
            tui.wait_contains(GEAR_FALLBACK, timeout=5.0)
            tui.wait_contains(AUTHOR, timeout=8.0)
            screen = wait_blame_gap(tui, FIXED_COLUMN - len(LINE))
            assert "Tab Size: 4" in screen, f"expected default Tab Size 4:\n{screen[-1500:]}"

            # The fixed 120-column position does not depend on Tab Size.
            click_status_indent(tui, "Tab Size: 4", "Tab Size: 2")
            wait_blame_gap(tui, FIXED_COLUMN - len(LINE))

            # A 160-cell line is over 120 columns: two cells past its end.
            tui.send(DOWN, settle=0.25)
            wait_blame_gap(tui, 2)

            # 40 tabs + `;` is 81 display cells at Tab Size 2 (fixed column,
            # gap 39) and 161 cells at Tab Size 4 (over 120, gap 2).
            tui.send(DOWN, settle=0.25)
            wait_blame_gap(tui, FIXED_COLUMN - (40 * 2 + 1))
            click_status_indent(tui, "Tab Size: 2", "Tab Size: 4")
            wait_blame_gap(tui, 2)

            # The gear menu's Show GitLens quick entry turns the annotation off.
            screen = click_gear_menu_row(tui, "Show GitLens: on")
            assert "Show GitLens: on" in screen, f"quick entry missing:\n{screen[-1500:]}"
            tui.wait_contains("Inline Blame: off", timeout=3.0)
            wait_absent(tui, "Customize Layout", timeout=2.0)
            wait_absent(tui, AUTHOR, timeout=3.0)
            saved_config = read_config(tui)
            assert saved_config.get("disable_inline_blame") is True, (
                f"Show GitLens must persist disable_inline_blame: {saved_config}"
            )

            # Reopening the menu names the new state, and choosing it turns
            # the annotation back on.
            screen = tui.screen_text()
            gear_col, gear_row = find_gear(screen)
            sgr_left_click(tui, gear_col, gear_row)
            screen = tui.wait_contains("Show GitLens: off", timeout=3.0)
            col, row = find_text_pos(screen, "Show GitLens: off")
            sgr_left_click(tui, col, row)
            tui.wait_contains("Inline Blame: on", timeout=3.0)
            tui.wait_contains(AUTHOR, timeout=5.0)
            wait_blame_gap(tui, 2)
            saved_config = read_config(tui)
            assert saved_config.get("disable_inline_blame") is False, (
                f"turning Show GitLens back on must persist: {saved_config}"
            )

            # Turn it off again so the second process starts disabled.
            click_gear_menu_row(tui, "Show GitLens: on")
            tui.wait_contains("Inline Blame: off", timeout=3.0)
            wait_absent(tui, AUTHOR, timeout=3.0)
            saved_config = read_config(tui)
            assert saved_config.get("disable_inline_blame") is True, saved_config

            assert file.read_text() == EXPECTED_FILE
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

        # Second process: starts from the saved config with blame disabled.
        tui2 = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=file,
            config=saved_config,
            zen=False,
            rows=40,
            cols=300,
        )
        try:
            tui2.wait_ready("NORMAL", timeout=8.0)
            tui2.wait_contains(LINE, timeout=5.0)
            tui2.wait_contains(GEAR_FALLBACK, timeout=5.0)
            tui2.pump(1.0)
            assert AUTHOR not in tui2.screen_text(), (
                "startup with disable_inline_blame=true still painted blame:\n"
                f"{tui2.screen_text()[-1500:]}"
            )

            screen = tui2.screen_text()
            gear_col, gear_row = find_gear(screen)
            sgr_left_click(tui2, gear_col, gear_row)
            screen = tui2.wait_contains("Show GitLens: off", timeout=3.0)
            col, row = find_text_pos(screen, "Show GitLens: off")
            sgr_left_click(tui2, col, row)
            tui2.wait_contains("Inline Blame: on", timeout=3.0)
            tui2.wait_contains(AUTHOR, timeout=8.0)
            wait_blame_gap(tui2, FIXED_COLUMN - len(LINE))

            rc = tui2.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui2.close()

    # 第三阶段：中文作者与中文提交摘要在较窄视口下按显示宽度裁剪，不溢出右边界也不错乱。
    with tempfile.TemporaryDirectory(prefix="croft-blame-cjk-") as ws_cjk_str:
        ws_cjk = Path(ws_cjk_str)
        cjk_file = ws_cjk / "cjk.rs"
        cjk_file.write_text("let a = 1;\n")
        git(ws_cjk, "init", "-q")
        git(ws_cjk, "config", "user.name", "测试作者中文名称")
        git(ws_cjk, "config", "user.email", "cjk@example.com")
        git(ws_cjk, "add", "cjk.rs")
        git(ws_cjk, "commit", "-q", "-m", "这是一条很长的中文提交说明用于验证右边界截断不会溢出")
        tui3 = vt.RealCroftPty(
            croft_bin, ws_cjk, open_file=cjk_file, zen=True, rows=20, cols=145
        )
        try:
            tui3.wait_ready("NORMAL", timeout=8.0)
            tui3.wait_contains("let a = 1;", timeout=5.0)
            # 简化 VT 网格在每个宽字符后保留占位空格，去空白匹配中文并验证右侧 minimap 未被覆写
            deadline = time.monotonic() + 8.0
            screen = ""
            while time.monotonic() < deadline:
                tui3.pump(0.05)
                screen = tui3.screen_text()
                if "测试作者" in "".join(screen.split()):
                    break
            assert "测试作者" in "".join(screen.split()), f"CJK blame missing:\n{screen}"
            row = next(r for r in screen.splitlines() if "let a = 1;" in r)
            assert "⠉" in row, f"CJK blame overflowed and overwrote minimap: {row!r}"
            rc = tui3.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui3.close()

    print("INLINE BLAME GITLENS REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
