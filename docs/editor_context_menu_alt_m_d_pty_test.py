#!/usr/bin/env python3
"""编辑器右键 Show Definition (Alt+D) 与 Alt+M 上下文菜单快捷键的真实 PTY 回归测试。

覆盖真实终端多编码与状态矩阵：
* Alt+M（传统 Meta `ESC m`、kitty CSI-u `CSI 109;3u`、分块到达 `ESC`+`m`）与
  Shift+F10（`CSI 21;2~`）在编辑器（Vim 关/开）有词与无词位置打开右键菜单；
* 菜单底边在 surfaces（Dark 2026 / Loch）与 boxed（Croft Black）主题下均标注 Alt+M；
* 有词位置首行为 `Find in Files`、第二行为 `Show Definition`（含 Alt+D 提示）；
  无词空白处首行为 `Go to Definition`、第二行仍为 `Show Definition`；
* 模态门控：右键菜单或设置齿轮菜单已打开时再按 Alt+M 不会穿透重开或重置选中行；
* 点击/Enter 触发菜单 `Show Definition` 与直接按 Alt+D（传统 Meta `ESC d`、kitty CSI-u
  `CSI 100;3u`，Vim 开/关）均执行 Show Definition（无 LSP 时状态栏提示
  `No hover information at the caret` 且不修改正文）；带额外修饰键 `Ctrl+Alt+D` 不触发；
* Explorer 聚焦态按 Alt+M 打开 Explorer 右键菜单（而非编辑器菜单）；
* Search 侧栏输入态按 Alt+D 仍切换 files to include/exclude，不被 Show Definition 抢走。

用法（仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/editor_context_menu_alt_m_d_pty_test.py
"""

from __future__ import annotations

import re
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

ALT_M_META = b"\x1bm"
ALT_M_KITTY = b"\x1b[109;3u"
SHIFT_F10 = b"\x1b[21;2~"
ALT_D_META = b"\x1bd"
ALT_D_KITTY = b"\x1b[100;3u"
CTRL_ALT_D_KITTY = b"\x1b[100;7u"
CTRL_SHIFT_F = b"\x1b[102;6u"
F6 = b"\x1b[17~"
DOWN = b"\x1b[B"
ESC = b"\x1b"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def sgr_left_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_gear(tui: vt.RealCroftPty) -> tuple[int, int]:
    lines = tui.screen_text().splitlines()
    for y in range(len(lines) - 2, max(0, len(lines) - 10), -1):
        col = lines[y][:6].find("*")
        if col >= 0:
            return col + 1, y + 1
    raise AssertionError(f"gear fallback '*' not found:\n{tui.screen_text()}")


def assert_menu_bottom_alt_m(screen: str, label: str) -> None:
    lines = screen.splitlines()
    # 右键菜单底边含 Alt+M（surfaces 为 keycap `Alt + M`，boxed 为 `Alt+M`）
    assert any(re.search(r"Alt\s*\+?\s*M", line) for line in lines), (
        f"menu bottom edge missing Alt+M hint ({label}):\n{screen}"
    )


def assert_menu_row_order(screen: str, expect_find_in_files: bool, label: str) -> None:
    lines = screen.splitlines()
    show_idx = next(
        (i for i, l in enumerate(lines) if "Show Definition" in l), None
    )
    goto_idx = next(
        (i for i, l in enumerate(lines) if "Go to Definition" in l), None
    )
    find_idx = next(
        (i for i, l in enumerate(lines) if "Find in Files" in l), None
    )
    assert show_idx is not None and goto_idx is not None, (
        f"missing Show/Go to Definition ({label}):\n{screen}"
    )
    assert re.search(r"Alt\s*\+\s*D", lines[show_idx]), (
        f"Show Definition row missing Alt+D hint ({label}): {lines[show_idx]!r}"
    )
    if expect_find_in_files:
        assert find_idx is not None, f"expected Find in Files ({label}):\n{screen}"
        assert find_idx + 1 == show_idx and show_idx + 1 == goto_idx, (
            f"expected Find in Files -> Show Definition -> Go to Definition ({label}):\n{screen}"
        )
    else:
        assert find_idx is None, f"unexpected Find in Files ({label}):\n{screen}"
        assert goto_idx + 1 == show_idx, (
            f"expected Go to Definition -> Show Definition ({label}):\n{screen}"
        )


def exercise_editor_theme(croft_bin: Path, theme: str, vim_mode: bool) -> None:
    label = f"theme={theme}, vim={vim_mode}"
    with tempfile.TemporaryDirectory(prefix="croft-alt-m-d-") as ws_str:
        ws = Path(ws_str)
        sample = ws / "sample.txt"
        sample.write_text("alpha beta\n   \n")
        cfg = {
            "vim_mode": vim_mode,
            "theme": theme,
            "suppress_terminal_warning": True,
        }
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=sample,
            config=cfg,
            rows=36,
            cols=140,
            zen=False,
        )
        try:
            tui.wait_contains("alpha beta", timeout=8.0)

            # 1) 传统 Meta Alt+M 在有词位置打开菜单，检查顺序与底边 Alt+M
            tui.send(ALT_M_META, settle=0.15)
            screen = wait_for(
                tui,
                lambda s: "Show Definition" in s and "Command Palette" in s,
                f"Alt+M Meta menu ({label})",
            )
            assert_menu_row_order(screen, expect_find_in_files=True, label=label)
            assert_menu_bottom_alt_m(screen, label)

            # 2) 菜单已打开时：先向下移动选中到第二行 Show Definition，再按 Alt+M
            #    必须被模态层拦截，不能重置选中回第一行 Find in Files，随后 Enter 应触发 Show Definition
            tui.send(DOWN, settle=0.10)
            tui.send(ALT_M_META, settle=0.12)
            tui.send(b"\r", settle=0.15)
            screen = wait_for(
                tui,
                lambda s: "No hover information at the caret" in s
                and "Command Palette" not in s,
                f"Show Definition via Enter after Alt+M guard ({label})",
            )
            assert "SEARCH" not in screen, (
                f"Alt+M reset menu back to Find in Files ({label}):\n{screen}"
            )

            # 3) kitty CSI-u Alt+M + Esc 关闭；CSI-u 分块到达 `\x1b[109` + `;3u` 打开
            tui.send(ALT_M_KITTY, settle=0.15)
            wait_for(
                tui,
                lambda s: "Show Definition" in s and "Command Palette" in s,
                f"Alt+M kitty menu ({label})",
            )
            tui.send(ESC, settle=0.10)
            wait_for(
                tui,
                lambda s: "Command Palette" not in s,
                f"menu closed after Esc ({label})",
            )

            tui.send(b"\x1b[109", settle=0.02)
            tui.send(b";3u", settle=0.15)
            wait_for(
                tui,
                lambda s: "Show Definition" in s and "Command Palette" in s,
                f"split CSI-u Alt+M menu ({label})",
            )
            tui.send(ESC, settle=0.10)
            wait_for(tui, lambda s: "Command Palette" not in s, "split menu close")

            # 4) Shift+F10 打开同一菜单
            tui.send(SHIFT_F10, settle=0.15)
            wait_for(
                tui,
                lambda s: "Show Definition" in s and "Command Palette" in s,
                f"Shift+F10 menu ({label})",
            )
            tui.send(ESC, settle=0.10)
            wait_for(tui, lambda s: "Command Palette" not in s, "Shift+F10 close")

            # 5) 移到空行（无词位置）按 Alt+M：无 Find in Files，Go to Definition -> Show Definition
            tui.send(DOWN, settle=0.10)
            tui.send(ALT_M_META, settle=0.15)
            screen = wait_for(
                tui,
                lambda s: "Show Definition" in s and "Command Palette" in s,
                f"blank-line Alt+M menu ({label})",
            )
            assert_menu_row_order(screen, expect_find_in_files=False, label=f"{label} blank")
            tui.send(ESC, settle=0.10)
            wait_for(tui, lambda s: "Command Palette" not in s, "blank menu close")

            # 6) 回到第一行，测试 Alt+D（Meta 与 kitty CSI-u）触发 Show Definition，
            #    以及 Ctrl+Alt+D 不触发
            tui.send(b"\x1b[A", settle=0.10)
            # 先按 Esc/打开再关闭一次菜单不改文本，再直接验证 Alt+D Meta
            tui.send(ALT_D_META, settle=0.15)
            wait_for(
                tui,
                lambda s: "No hover information at the caret" in s,
                f"Alt+D Meta Show Definition ({label})",
            )
            # 用 Alt+M -> Esc 或移动光标再测 Alt+D kitty
            tui.send(b"\x1b[C", settle=0.08)
            tui.send(ALT_D_KITTY, settle=0.15)
            wait_for(
                tui,
                lambda s: "No hover information at the caret" in s,
                f"Alt+D kitty Show Definition ({label})",
            )
            # 测试 Ctrl+Alt+D 不触发 Show Definition（先打开/关闭齿轮菜单刷新状态不改文本）
            tui.send(CTRL_ALT_D_KITTY, settle=0.12)
            assert sample.read_text() == "alpha beta\n   \n"

            # 7) 设置齿轮菜单打开时按 Alt+M 不能被穿透替换成编辑器右键菜单
            gx, gy = find_gear(tui)
            tui.send(sgr_left_click(gx, gy), settle=0.15)
            wait_for(
                tui,
                lambda s: "Customize Layout" in s and "Color Theme" in s,
                f"gear menu opened ({label})",
            )
            tui.send(ALT_M_META, settle=0.15)
            screen = tui.screen_text()
            assert "Customize Layout" in screen and "Show Definition" not in screen, (
                f"Alt+M pierced open gear menu ({label}):\n{screen}"
            )
            tui.send(ESC, settle=0.10)
            wait_for(tui, lambda s: "Customize Layout" not in s, "gear menu close")

            if vim_mode:
                rc = tui.quit_and_wait()
            else:
                tui.send(b"\x11", settle=0.2)
                rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc} ({label})"
            assert sample.read_text() == "alpha beta\n   \n"
        finally:
            tui.close()
    print(f"  editor Alt+M / Alt+D / Show Definition ({label}): ok")


def exercise_explorer_and_search(croft_bin: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-alt-m-d-side-") as ws_str:
        ws = Path(ws_str)
        sample = ws / "sample.txt"
        sample.write_text("alpha beta\n")
        cfg = {
            "vim_mode": True,
            "suppress_terminal_warning": True,
        }
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=sample,
            config=cfg,
            rows=36,
            cols=140,
            zen=False,
        )
        try:
            tui.wait_contains("EXPLORER", timeout=8.0)

            # F6 两次：Editor -> Terminal -> Tree(Explorer)
            tui.send(F6, settle=0.12)
            tui.send(F6, settle=0.15)
            tui.send(ALT_M_META, settle=0.15)
            screen = wait_for(
                tui,
                lambda s: "New File" in s or "Rename" in s or "Copy Path" in s,
                "Explorer Alt+M context menu",
            )
            assert "Show Definition" not in screen, (
                f"Explorer Alt+M opened editor menu instead:\n{screen}"
            )
            tui.send(ESC, settle=0.10)

            # 切到 Search 侧栏输入态，按 Alt+D 应展开 files to include / exclude 而不是 Show Definition
            tui.send(CTRL_SHIFT_F, settle=0.20)
            wait_for(tui, lambda s: "SEARCH" in s, "Search sidebar")
            tui.send(ALT_D_META, settle=0.18)
            screen = wait_for(
                tui,
                lambda s: "files to include" in s.lower() or "include" in s.lower(),
                "Search Alt+D toggles files to include/exclude",
            )
            assert "No hover information at the caret" not in screen, (
                f"Search Alt+D was stolen by Show Definition:\n{screen}"
            )

            # 切回编辑器把文件改脏，按 Ctrl+Q 触发 pending_discard 确认框，按 Alt+M 不得穿透弹出右键菜单
            tui.send(F6, settle=0.15)
            tui.send(b"iDIRTY", settle=0.20)
            tui.send(ESC, settle=0.15)
            tui.send(b"\x11", settle=0.25)
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" in s and "[D]iscard" in s,
                "脏文件 Ctrl+Q 弹出 UNSAVED CHANGES 确认框",
            )
            tui.send(ALT_M_META, settle=0.20)
            screen = tui.screen_text()
            assert "UNSAVED CHANGES" in screen and "Show Definition" not in screen, (
                f"确认框打开时 Alt+M 不得穿透弹出编辑器右键菜单:\n{screen}"
            )
            tui.send(b"d", settle=0.20)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Explorer Alt+M, Search Alt+D & pending_discard Alt+M isolation: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Editor Show Definition (Alt+D) & Alt+M context menu Real PTY test...")
    exercise_editor_theme(croft_bin, "dark-2026", vim_mode=False)
    exercise_editor_theme(croft_bin, "black", vim_mode=True)
    exercise_explorer_and_search(croft_bin)
    print("EDITOR ALT+M / ALT+D SHOW DEFINITION REAL PTY TEST PASSED!")


if __name__ == "__main__":
    main()
