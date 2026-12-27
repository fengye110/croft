#!/usr/bin/env python3
"""
真实 PTY 端到端测试：`Ctrl+J` 三态循环切换底部终端面板。

启动真实的 `croft` 二进制（非 `--zen`），通过真实终端字节流验证：

1. 默认启动为图1（编辑器 + 底部终端面板分屏）；
2. `Ctrl+J`（传统 LF `0x0a`、kitty CSI-u 与 xterm modifyOtherKeys=2
   `CSI 27;5;106~` 三种编码）在图1 正常分屏 → 图2 终端最大化 →
   图3 隐藏（最小化）→ 图1 间循环；kitty Repeat 视为一次切换，Release 被忽略；
3. 焦点随状态迁移：最大化 / 重新进入分屏后聚焦终端，隐藏后焦点回编辑器；
4. 初始隐藏（`layout.hide_terminal_on_start=true`）按一次 `Ctrl+J` 回到
   图1 正常分屏（而非最大化）；
5. `Ctrl+Shift+J`（kitty CSI-u）仍在正常分屏与最大化间切换，隐藏态下直接
   显示并最大化；
6. 面板标题栏隐藏按钮只隐藏面板，不进入循环；隐藏态按一次 `Ctrl+J` 回到正常分屏；
7. 关闭最后一个终端被拒绝的提示文案不再声称按一次 `Ctrl+J` 即隐藏。

用法（先构建最新二进制）：
    cargo build --bin croft
    python3 docs/toggle_terminal_cycle_pty_test.py
"""

from __future__ import annotations

import re
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_J_XTERM = b"\x0a"
CTRL_J_KITTY = b"\x1b[106;5u"
CTRL_J_MODIFY_OTHER_KEYS = b"\x1b[27;5;106~"
CTRL_J_KITTY_REPEAT = b"\x1b[106;5:2u"
CTRL_J_KITTY_RELEASE = b"\x1b[106;5:3u"
CTRL_SHIFT_J_KITTY = b"\x1b[106;6u"
CTRL_SHIFT_J_CAPS_KITTY = b"\x1b[74;6u"
CTRL_SHIFT_W_KITTY = b"\x1b[119;6u"

PANEL_TAB_TITLES = ("PROBLEMS", "OUTPUT", "TERMINAL", "PORTS", "CAPTURES")
UP_CHEVRON = "\u25b4"    # ▴ maximize / restore panel
DOWN_CHEVRON = "\u25be"  # ▾ hide button
EDITOR_TEXT = "panel-file"
PANEL_MARK = "PROBLEMS"


def wait_state(
    tui: vt.RealCroftPty,
    label: str,
    *,
    editor: bool,
    panel: bool,
    timeout: float = 3.0,
) -> str:
    """轮询屏幕直到编辑器内容 / 底部面板 tab 行的可见性符合期望。"""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if (EDITOR_TEXT in last) == editor and (PANEL_MARK in last) == panel:
            return last
    raise AssertionError(
        f"{label}: 期望 editor={editor} panel={panel}，"
        f"实际 editor={EDITOR_TEXT in last} panel={PANEL_MARK in last}\n"
        f"{last[-1200:]}"
    )


def assert_terminal_focus(tui: vt.RealCroftPty, marker: str, label: str) -> None:
    """在终端中执行 echo 并等待输出，证明键盘焦点在终端。

    用相邻单引号拼接 marker，使 shell 回显的输入（带引号）与命令输出
    （去掉引号后的 marker）不同，避免回显本身造成误判。
    """
    half = len(marker) // 2
    quoted = f"'{marker[:half]}''{marker[half:]}'"
    tui.send(f"echo {quoted}\r", settle=0.15)
    try:
        tui.wait_contains(marker, timeout=3.0)
    except TimeoutError as e:
        raise AssertionError(f"{label}: 焦点应在终端，但 echo 标记未出现\n{e}") from e


def wait_editor_col(
    tui: vt.RealCroftPty, expected_col: int, label: str, timeout: float = 3.0
) -> None:
    """等待状态栏报告 Ln 1, Col expected_col（vim normal 中 `l` 右移一列）。"""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        lines = last.splitlines()
        status = lines[-1] if lines else ""
        m = re.search(r"Ln (\d+), Col (\d+)", status)
        if m and int(m.group(1)) == 1 and int(m.group(2)) == expected_col:
            return
    raise AssertionError(
        f"{label}: 期望状态栏 Ln 1, Col {expected_col}，实际:\n{last[-600:]}"
    )


def find_hide_button(screen: str) -> tuple[int, int]:
    """返回向下箭头（隐藏按钮）的 1-based (col, row)，在面板 tab 行上。"""
    for row, line in enumerate(screen.splitlines(), start=1):
        if not any(tab in line for tab in PANEL_TAB_TITLES):
            continue
        up = line.rfind(UP_CHEVRON)
        if up < 0:
            continue
        down = line.rfind(DOWN_CHEVRON, 0, up)
        if down >= 0:
            return down + 1, row
    raise AssertionError(f"未在面板 tab 行找到隐藏箭头:\n{screen}")


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """发送真实 xterm SGR 左键按下 + 释放事件。"""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def run_cycle_rounds() -> None:
    """主流程：默认启动的三态循环（两种 Ctrl+J 编码）、焦点与 Ctrl+Shift+J 组合。"""
    with tempfile.TemporaryDirectory(prefix="croft-term-cycle-pty-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text(EDITOR_TEXT + "\n")

        tui = vt.RealCroftPty(
            vt.find_croft_bin(), ws, open_file=root_file, zen=False, cols=140, rows=32
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains(EDITOR_TEXT, timeout=5.0)
            wait_state(tui, "默认启动为图1（正常分屏）", editor=True, panel=True)
            assert tui.wait_status_pos(timeout=2.0) == (1, 1), "初始光标在 (1,1)"

            # 第一轮：1→2 用传统 0x0a，2→3 用 kitty CSI-u，3→1 用传统 0x0a。
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "第一轮 图1→图2 最大化", editor=False, panel=True)
            assert_terminal_focus(tui, "TERM_FIRST_MAX_OK", "图2 最大化后应聚焦终端")

            tui.send(CTRL_J_KITTY, settle=0.4)
            wait_state(tui, "第一轮 图2→图3 隐藏", editor=True, panel=False)
            tui.send("l", settle=0.15)
            wait_editor_col(tui, 2, "图3 隐藏后焦点应回到编辑器")

            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "第一轮 图3→图1 正常分屏", editor=True, panel=True)
            assert_terminal_focus(tui, "TERM_FIRST_SPLIT_OK", "图3→图1 后应聚焦终端")

            # 第二轮覆盖另外两种转换编码：1→2 kitty，2→3 0x0a，3→1 kitty。
            tui.send(CTRL_J_KITTY, settle=0.4)
            wait_state(tui, "第二轮 图1→图2 最大化", editor=False, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "第二轮 图2→图3 隐藏", editor=True, panel=False)
            tui.send(CTRL_J_KITTY, settle=0.4)
            wait_state(tui, "第二轮 图3→图1 正常分屏", editor=True, panel=True)
            assert_terminal_focus(tui, "TERM_SECOND_SPLIT_OK", "第二轮后应聚焦终端")

            # 第三轮：xterm modifyOtherKeys=2 编码 CSI 27;5;106~ 完整走一遍循环。
            tui.send(CTRL_J_MODIFY_OTHER_KEYS, settle=0.4)
            wait_state(tui, "第三轮 图1→图2 最大化", editor=False, panel=True)
            tui.send(CTRL_J_MODIFY_OTHER_KEYS, settle=0.4)
            wait_state(tui, "第三轮 图2→图3 隐藏", editor=True, panel=False)
            tui.send(CTRL_J_MODIFY_OTHER_KEYS, settle=0.4)
            wait_state(tui, "第三轮 图3→图1 正常分屏", editor=True, panel=True)

            # kitty Repeat 与 Press 一样触发一次切换；Release 必须被忽略，
            # 否则一次按键会多切一次状态。
            tui.send(CTRL_J_KITTY_RELEASE, settle=0.35)
            wait_state(tui, "图1 下 Ctrl+J Release 不切换", editor=True, panel=True)
            tui.send(CTRL_J_KITTY_REPEAT, settle=0.4)
            wait_state(tui, "Ctrl+J Repeat 触发一次切换（图1→图2）", editor=False, panel=True)
            tui.send(CTRL_J_KITTY_RELEASE, settle=0.35)
            wait_state(tui, "图2 下 Ctrl+J Release 不切换", editor=False, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "Repeat 之后 Ctrl+J 继续 图2→图3", editor=True, panel=False)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "回到图1 准备 Ctrl+Shift+J 组合", editor=True, panel=True)

            # Ctrl+Shift+J 保持最大化切换语义（两种 J/j CSI-u 编码）。
            tui.send(CTRL_SHIFT_J_KITTY, settle=0.4)
            wait_state(tui, "Ctrl+Shift+J 分屏→最大化", editor=False, panel=True)
            assert_terminal_focus(tui, "TERM_CSJ_MAX_OK", "最大化后应聚焦终端")
            tui.send(CTRL_SHIFT_J_CAPS_KITTY, settle=0.4)
            wait_state(tui, "Ctrl+Shift+J 最大化→分屏", editor=True, panel=True)

            # 从隐藏态按 Ctrl+Shift+J 应直接显示并最大化，再按回到正常分屏。
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "隐藏前 图1→图2", editor=False, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "隐藏前 图2→图3", editor=True, panel=False)
            tui.send(CTRL_SHIFT_J_KITTY, settle=0.4)
            wait_state(tui, "Ctrl+Shift+J 隐藏→最大化", editor=False, panel=True)
            assert_terminal_focus(tui, "TERM_CSJ_FROM_HIDDEN_OK", "隐藏→最大化后应聚焦终端")
            tui.send(CTRL_SHIFT_J_KITTY, settle=0.4)
            wait_state(tui, "Ctrl+Shift+J 最大化→分屏", editor=True, panel=True)

            # 切到隐藏态保证焦点回到编辑器，再正常退出。
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "退出前 图1→图2", editor=False, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "退出前 图2→图3", editor=True, panel=False)

            assert root_file.read_text() == EDITOR_TEXT + "\n", "编辑器文件不应被修改"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft 退出码为 {rc}"
        finally:
            tui.close()


def run_hidden_on_start() -> None:
    """初始隐藏（layout.hide_terminal_on_start）按一次 Ctrl+J 进入正常分屏。"""
    with tempfile.TemporaryDirectory(prefix="croft-term-cycle-start-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text(EDITOR_TEXT + "\n")

        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=root_file,
            zen=False,
            config={"layout": {"hide_terminal_on_start": True}},
            cols=140,
            rows=32,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains(EDITOR_TEXT, timeout=5.0)
            wait_state(tui, "初始隐藏为图3", editor=True, panel=False)

            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "初始隐藏按一次 Ctrl+J → 图1 正常分屏", editor=True, panel=True)
            assert_terminal_focus(tui, "TERM_HIDDEN_START_OK", "隐藏→图1 后应聚焦终端")

            tui.send(CTRL_J_KITTY, settle=0.4)
            wait_state(tui, "初始隐藏实例 图1→图2", editor=False, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "初始隐藏实例 图2→图3", editor=True, panel=False)

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft 退出码为 {rc}"
        finally:
            tui.close()


def run_hide_button_and_close_status() -> None:
    """隐藏按钮只隐藏面板；关闭最后终端的提示文案说明三态循环。"""
    with tempfile.TemporaryDirectory(prefix="croft-term-cycle-btn-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text(EDITOR_TEXT + "\n")

        tui = vt.RealCroftPty(
            vt.find_croft_bin(), ws, open_file=root_file, zen=False, cols=140, rows=32
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains(EDITOR_TEXT, timeout=5.0)
            screen = wait_state(tui, "图1 初始分屏", editor=True, panel=True)

            # 真实点击隐藏按钮：正常分屏下应直接进入图3（隐藏），而不是图2 最大化。
            col, row = find_hide_button(screen)
            sgr_left_click(tui, col, row)
            wait_state(tui, "点击隐藏按钮 → 图3（只隐藏不循环）", editor=True, panel=False)
            tui.send("l", settle=0.15)
            wait_editor_col(tui, 2, "隐藏按钮点击后焦点应回到编辑器")

            # 隐藏态按一次 Ctrl+J：进入正常分屏（图1），而非最大化。
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "隐藏态 Ctrl+J 一次回到图1", editor=True, panel=True)
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "图1→图2 最大化聚焦终端", editor=False, panel=True)

            # 终端焦点下关闭最后一个终端被拒绝，提示不再声称一次 Ctrl+J 即隐藏。
            tui.send(CTRL_SHIFT_W_KITTY, settle=0.5)
            screen = tui.wait_contains("Cannot close the last terminal", timeout=3.0)
            assert "press Ctrl+J to hide" not in screen, (
                f"旧提示文案不应再出现:\n{screen[-800:]}"
            )
            assert "press Ctrl+J to cycle the terminal panel" in screen, (
                f"提示应说明 Ctrl+J 三态循环:\n{screen[-800:]}"
            )

            # 图2 最大化下按一次 Ctrl+J 直接进入图3 隐藏，焦点回编辑器。
            tui.send(CTRL_J_XTERM, settle=0.4)
            wait_state(tui, "图2→图3 隐藏", editor=True, panel=False)

            assert root_file.read_text() == EDITOR_TEXT + "\n", "编辑器文件不应被修改"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft 退出码为 {rc}"
        finally:
            tui.close()


def run() -> None:
    print("Ctrl+J terminal panel three-state cycle Real PTY test...")
    run_cycle_rounds()
    print("  [1/3] three-state cycle + focus + Ctrl+Shift+J passed")
    run_hidden_on_start()
    print("  [2/3] hide_terminal_on_start passed")
    run_hide_button_and_close_status()
    print("  [3/3] hide button + last-terminal status passed")
    print("CTRL+J TERMINAL CYCLE REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
