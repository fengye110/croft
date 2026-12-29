#!/usr/bin/env python3
"""真实 PTY 端到端测试：底部宽面板中的 DEBUG CONSOLE。

验证本机 GNU GDB 调试暂停时，Run & Debug 左侧面板不再承载控制台，DEBUG
CONSOLE 位于下方宽面板的独立标签（标签栏依次含 PROBLEMS / OUTPUT /
DEBUG CONSOLE / TERMINAL / PORTS / CAPTURES），内容区为：
- 首行面板顶边线，下面是横跨宽面板的 REPL 输入行（`❯`），其余为自动换行、
  可随底部面板高度变化的日志输出区；
1. 启动调试自动显示底部 DEBUG CONSOLE 标签；左侧 Run & Debug 面板不绘制
   DEBUG CONSOLE 标题或输入框；输出区宽于旧左侧面板；
2. 焦点在左侧 Run & Debug 树时（Ctrl+Shift+D）直接输入 `/gdb ...` 仍进入
   REPL 并显示在底部控制台；
3. 点击底部输入行可直接输入并执行命令；命令面板 View: Show Debug Console
   切换到本标签并聚焦；点击 TERMINAL/OUTPUT 标签可切走再切回；
4. 滚轮、滚动条点击/拖动可查看更早输出并滚回最新；
5. 鼠标拖选日志高亮、Ctrl+C 复制、右键 Copy / Select All、跨行与软换行
   复制；
6. 空闲（程序退出后）保留底部控制台的输出并继续支持拖选复制；
7. 开启 Copy on Selection 时松手自动复制，单击不复制。

依赖环境：`gcc`、`gdb`。脚本启动最新编译的 `croft` 二进制，在真实 PTY 中
通过 SGR 鼠标字节流与键盘事件走真实用户路径。
"""

from __future__ import annotations

import base64
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_D = b"\x1b[100;6u"
CTRL_SHIFT_P = b"\x1b[112;6u"
F5 = b"\x1b[15~"
ENTER = b"\r"

SOURCE = """#include <stdio.h>

volatile int counter = 0;

int main(void) {
    for (int i = 0; i < 3; i++) {
        counter += i;
    }
    printf("counter=%d\\n", counter);
    return counter;
}
"""


def send_text(tui: vt.RealCroftPty, text: str, *, per_char: float = 0.01) -> None:
    for ch in text:
        tui.send(ch, settle=per_char)
    tui.pump(0.05)


def wait_screen(
    tui: vt.RealCroftPty,
    needle: str,
    label: str,
    *,
    timeout: float = 8.0,
    absent: bool = False,
) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if (needle in last) != absent:
            return last
    raise AssertionError(
        f"{label}：期望屏幕上{'不出现' if absent else '出现'} {needle!r}\n{last}"
    )


def wait_until(tui: vt.RealCroftPty, check, label: str, *, timeout: float = 8.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        if check():
            return
        last = tui.screen_text()
    raise AssertionError(f"{label}\n{last}")


OSC52_RE = re.compile(rb"\x1b\]52;[^;]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)")


def env_overrides() -> dict[str, str | None]:
    env: dict[str, str | None] = {}
    arm_gdb = os.environ.get("ARM_GDB")
    if not arm_gdb:
        cand = Path("/root/.local/opt/arm-none-eabi-gcc-14.2-cm3/bin/arm-none-eabi-gdb")
        if cand.is_file():
            arm_gdb = str(cand)
    if arm_gdb:
        env["ARM_GDB"] = arm_gdb
    # 让系统剪贴板工具（xclip/xsel/wl-copy）不可用，稳定走 OSC 52，便于从
    # 真实 PTY 字节流核对复制内容。
    env["DISPLAY"] = None
    env["WAYLAND_DISPLAY"] = None
    return env


def last_osc52_text(tui: vt.RealCroftPty) -> str | None:
    matches = OSC52_RE.findall(bytes(tui.raw_output))
    if not matches:
        return None
    return base64.b64decode(matches[-1]).decode("utf-8", "replace")


def osc52_count(tui: vt.RealCroftPty) -> int:
    return len(OSC52_RE.findall(bytes(tui.raw_output)))


def row_text(tui: vt.RealCroftPty, row: int) -> str:
    return "".join(tui.grid[row])


def status_text(tui: vt.RealCroftPty) -> str:
    return row_text(tui, tui.rows - 1)


def find_text_in_rows(
    tui: vt.RealCroftPty, needle: str, top: int, bottom: int
) -> tuple[int, int, str]:
    """在 [top, bottom] 屏幕行内找 `needle`，返回 (列, 行, 该行文本)。"""
    for row in range(top, bottom + 1):
        line = row_text(tui, row)
        col = line.find(needle)
        if col >= 0:
            return col, row, line
    raise AssertionError(
        f"第 {top}..{bottom} 行找不到 {needle!r}:\n{tui.screen_text()}"
    )


def find_row(tui: vt.RealCroftPty, needle: str) -> tuple[int, int]:
    """返回屏幕文本中首次出现 `needle` 的 0-based (列, 行)。"""
    for row in range(tui.rows):
        col = row_text(tui, row).find(needle)
        if col >= 0:
            return col, row
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{tui.screen_text()}")


def bottom_tab_row(tui: vt.RealCroftPty) -> int:
    """底部面板标签栏所在行（含全部标签）。"""
    for row in range(tui.rows):
        line = row_text(tui, row)
        if all(label in line for label in ("PROBLEMS", "OUTPUT", "DEBUG CONSOLE", "TERMINAL")):
            return row
    raise AssertionError(f"找不到底部面板标签栏：\n{tui.screen_text()}")


def bottom_panel_left(tui: vt.RealCroftPty) -> int:
    """底部面板内容区最左列（其右一列是日志左侧留白）。"""
    strip = bottom_tab_row(tui)
    line = row_text(tui, strip)
    col = line.find("PROBLEMS")
    assert col > 0, f"标签栏缺少 PROBLEMS：{line!r}"
    # 侧栏边框 `▕` 后一列即面板内容起点；PROBLEMS 前留一列空格。
    return col - 1


def console_layout(tui: vt.RealCroftPty) -> tuple[int, int, int, int]:
    """返回 (field_row, output_top, output_bottom, left_col)。

    底部面板内容区从上到下为：面板顶边线（避开 Croft Loch 的 hairline）、
    REPL 输入行（`❯`），然后是日志输出区。最后一行留给状态栏上方分隔线。
    """
    strip = bottom_tab_row(tui)
    left = bottom_panel_left(tui)
    field_row = None
    for row in range(strip + 1, tui.rows):
        if "❯" in row_text(tui, row):
            field_row = row
            break
    if field_row is None:
        raise AssertionError(f"找不到 DEBUG CONSOLE 输入行：\n{tui.screen_text()}")
    top = field_row + 1
    bottom = tui.rows - 3
    if bottom < top:
        raise AssertionError(f"DEBUG CONSOLE 没有输出区：\n{tui.screen_text()}")
    return field_row, top, bottom, left


def console_text(tui: vt.RealCroftPty) -> str:
    """当前屏幕 DEBUG CONSOLE 输出区文本（不含输入行与底边线）。"""
    _, top, bottom, left = console_layout(tui)
    return "\n".join(
        row_text(tui, row)[left + 1 :].rstrip() for row in range(top, bottom + 1)
    )


def console_field_row(tui: vt.RealCroftPty) -> int:
    return console_layout(tui)[0]


def drag_select(
    tui: vt.RealCroftPty,
    from_col: int,
    from_row: int,
    to_col: int,
    to_row: int,
) -> None:
    """真实 SGR 左键拖选：按下、分段拖动、在终点松开。"""
    tui.send(f"\x1b[<0;{from_col + 1};{from_row + 1}M", settle=0.12)
    steps = max(abs(to_col - from_col), abs(to_row - from_row), 1)
    for i in range(1, steps + 1):
        c = from_col + round((to_col - from_col) * i / steps)
        r = from_row + round((to_row - from_row) * i / steps)
        tui.send(f"\x1b[<32;{c + 1};{r + 1}M", settle=0.04)
    tui.send(f"\x1b[<0;{to_col + 1};{to_row + 1}m", settle=0.35)


def right_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    tui.send(
        f"\x1b[<2;{col + 1};{row + 1}M\x1b[<2;{col + 1};{row + 1}m",
        settle=0.35,
    )


def click(tui: vt.RealCroftPty, col: int, row: int, *, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col + 1};{row + 1}M\x1b[<0;{col + 1};{row + 1}m",
        settle=settle,
    )


def wheel(tui: vt.RealCroftPty, col: int, row: int, up: bool, times: int) -> None:
    button = 64 if up else 65
    for _ in range(times):
        tui.send(f"\x1b[<{button};{col + 1};{row + 1}M", settle=0.05)
    tui.pump(0.25)


def drag_vertical(
    tui: vt.RealCroftPty, col: int, from_row: int, to_row: int, *, settle: float = 0.4
) -> None:
    """真实 SGR 左键竖直拖拽（0-based 坐标）。"""
    tui.send(f"\x1b[<0;{col + 1};{from_row + 1}M", settle=0.12)
    step = 1 if to_row >= from_row else -1
    for row in range(from_row + step, to_row + step, step):
        tui.send(f"\x1b[<32;{col + 1};{row + 1}M", settle=0.04)
    tui.send(f"\x1b[<0;{col + 1};{to_row + 1}m", settle=settle)


def scrollbar_has_thumb(tui: vt.RealCroftPty, top: int, bottom: int, bar_col: int) -> bool:
    panel_bg = tui.cell_style(bar_col - 1, top)[1]
    return any(tui.cell_style(bar_col, row)[1] != panel_bg for row in range(top, bottom + 1))


def open_command_palette(tui: vt.RealCroftPty) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Type a command", "命令面板未打开")


def select_config(tui: vt.RealCroftPty, config_name: str) -> None:
    open_command_palette(tui)
    send_text(tui, "Select and Start Debugging", per_char=0.008)
    wait_screen(tui, "Debug: Select and Start Debugging", "命令面板未显示目标命令")
    tui.send(ENTER, settle=0.25)
    wait_screen(tui, "Debug Configuration", "未打开 Debug Configuration 选择器")
    wait_screen(tui, config_name, "配置选择器未列出目标配置")
    send_text(tui, config_name, per_char=0.008)
    wait_screen(tui, config_name, "过滤后配置未显示")
    tui.send(ENTER, settle=0.25)


def click_tab(tui: vt.RealCroftPty, label: str) -> None:
    strip = bottom_tab_row(tui)
    line = row_text(tui, strip)
    col = line.find(label)
    assert col >= 0, f"标签栏找不到 {label!r}: {line!r}"
    click(tui, col + 1, strip, settle=0.3)


def main() -> None:
    if shutil.which("gcc") is None or shutil.which("gdb") is None:
        print("SKIP: 缺少 gcc 或 gdb，跳过 DEBUG CONSOLE 面板 PTY 测试")
        return
    with tempfile.TemporaryDirectory(prefix="croft-console-panel-") as tmp:
        ws = Path(tmp)
        src = ws / "main.c"
        src.write_text(SOURCE)
        subprocess.run(
            ["gcc", "-g", "-O0", "-no-pie", str(src), "-o", str(ws / "app")],
            check=True,
        )
        (ws / ".croft").mkdir()
        (ws / ".croft/launch.json").write_text(
            json.dumps(
                {
                    "version": "0.2.0",
                    "configurations": [
                        {
                            "name": "Console panel probe",
                            "type": "gdb",
                            "request": "launch",
                            "program": "${workspaceFolder}/app",
                            "cwd": "${workspaceFolder}",
                            "stopOnEntry": True,
                        }
                    ],
                },
                indent=2,
            )
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=120,
            rows=36,
            env_overrides=env_overrides(),
        )
        try:
            wait_screen(tui, "main.c", "croft 未就绪", timeout=10.0)
            tui.pump(0.3)
            select_config(tui, "Console panel probe")
            wait_screen(tui, "Paused (", "GDB launch 未暂停", timeout=15.0)
            wait_screen(tui, "main main.c:", "未停在 main", timeout=8.0)

            # 启动调试自动打开底部 DEBUG CONSOLE 标签；左侧 Run & Debug 不再
            # 绘制控制台标题/输入框。先在左侧树焦点下直接输入命令（原有路径）。
            strip = bottom_tab_row(tui)
            strip_line = row_text(tui, strip)
            assert "DEBUG CONSOLE" in strip_line, strip_line
            left = bottom_panel_left(tui)
            assert tui.cols - left >= 60, (
                f"底部 DEBUG CONSOLE 应占宽面板，实际宽 {tui.cols - left}: {strip_line}"
            )
            wait_screen(tui, "Evaluate expression", "底部控制台输入行未显示")
            field_row0 = console_field_row(tui)
            assert field_row0 > strip, "输入行应在底部标签栏下方"
            sidebar_right = row_text(tui, strip).find("▕")
            if sidebar_right > 0:
                for row in range(tui.rows):
                    prefix = row_text(tui, row)[:sidebar_right]
                    assert "Evaluate expression" not in prefix, (
                        f"左侧 Run & Debug 面板不应再绘制控制台输入框：{row_text(tui, row)!r}"
                    )
                    assert "DEBUG CONSOLE" not in prefix, (
                        f"左侧 Run & Debug 面板不应再绘制控制台标题：{row_text(tui, row)!r}"
                    )
            tui.send(CTRL_SHIFT_D, settle=0.3)
            send_text(tui, "/gdb info registers", per_char=0.008)
            tui.send(ENTER, settle=0.6)
            wait_until(
                tui,
                lambda: "fs_base" in console_text(tui),
                "左侧输入 /gdb info registers 未在底部 DEBUG CONSOLE 显示寄存器",
            )
            tui.pump(0.4)

            # 1) 底部宽面板输出区：输入行在输出区上方，输出区占剩余高度（8 行），
            #    右侧有滚动条；默认贴底显示最新输出。
            field_row, top, bottom, left = console_layout(tui)
            assert "Evaluate expression" in row_text(tui, field_row), (
                f"输入行应回到占位提示：{row_text(tui, field_row)!r}"
            )
            rows = bottom - top + 1
            assert rows >= 8, f"底部宽面板输出区至少 8 行，实际 {rows}:\n{tui.screen_text()}"
            assert tui.cols - left >= 60, "底部 DEBUG CONSOLE 面板应保持宽布局"
            bar_col = tui.cols - 1
            assert scrollbar_has_thumb(tui, top, bottom, bar_col), (
                "内容超出时输出区最右侧应有滚动条滑块"
            )
            out = console_text(tui)
            assert "gs_base" in out, f"默认应显示最新寄存器行：\n{out}"

            # 2) 滚轮在输出区向上滚到顶部，向下滚回最新输出。
            wheel_col = left + 8
            wheel(tui, wheel_col, top + 1, up=True, times=30)
            up_text = console_text(tui)
            assert "Thread debugging" in up_text, (
                f"控制台向上滚动应显示最早输出：\n{up_text}\n{tui.screen_text()}"
            )
            wheel(tui, wheel_col, top + 1, up=False, times=40)
            down_text = console_text(tui)
            assert "gs_base" in down_text, (
                f"控制台向下滚回应回到最新输出：\n{down_text}\n{tui.screen_text()}"
            )

            # 3) 点击/拖动控制台滚动条：顶部显示最早输出，拖到底部回到最新行。
            top_row = top
            bottom_row = bottom
            click(tui, bar_col, top_row)
            tui.pump(0.3)
            assert "Thread debugging" in console_text(tui), (
                f"点击滚动条顶部应显示最早输出：\n{console_text(tui)}"
            )
            drag_vertical(tui, bar_col, top_row, bottom_row)
            tui.pump(0.3)
            assert "gs_base" in console_text(tui), (
                f"拖动滚动条到底部应显示最新输出：\n{console_text(tui)}"
            )

            # 4) 鼠标拖选同一条日志并 Ctrl+C 复制；选中区域有高亮。
            col, row, _ = find_text_in_rows(tui, "gs_base", top, bottom)
            before_bg = tui.cell_style(col, row)[1]
            drag_select(tui, col, row, col + len("gs_base"), row)
            tui.pump(0.25)
            assert tui.cell_style(col, row)[1] != before_bg, "拖选日志后应有高亮背景"
            tui.send(b"\x03", settle=0.35)
            assert "Copied" in status_text(tui), status_text(tui)
            assert last_osc52_text(tui) == "gs_base", (
                f"Ctrl+C 应复制选中的 gs_base，实际 {last_osc52_text(tui)!r}"
            )

            # 5) 选区上右键显示 Copy / Select All，点击 Copy 复制当前选区。
            right_click(tui, col + 2, row)
            wait_screen(tui, "Select All", "选区右键菜单未显示 Select All")
            menu_screen = tui.screen_text()
            assert any(
                "Copy" in line and "Ctrl + C" in line for line in menu_screen.splitlines()
            ), f"选区右键菜单缺少 Copy：\n{menu_screen}"
            menu_col, menu_row = find_row(tui, "Copy")
            click(tui, menu_col + 1, menu_row)
            tui.pump(0.3)
            wait_screen(
                tui,
                "Select All",
                "点击 Copy 后右键菜单未关闭",
                absent=True,
                timeout=2.0,
            )
            assert last_osc52_text(tui) == "gs_base", (
                f"右键 Copy 应复制当前选区：{last_osc52_text(tui)!r}"
            )
            assert tui.cell_style(col, row)[1] != before_bg, "右键 Copy 后选区应保留"

            # 6) 跨行拖选：从 fs_base 行拖到 gs_base 行，复制含换行文本。
            fcol, frow, _ = find_text_in_rows(tui, "fs_base", top, bottom)
            drag_select(tui, fcol, frow, col + len("gs_base"), row)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.35)
            copied = last_osc52_text(tui) or ""
            assert "fs_base" in copied and "gs_base" in copied and "\n" in copied, (
                f"跨行选区复制内容不正确：{copied!r}"
            )

            # 7) 滚到最早输出后拖选 Thread token，确认滚动窗口坐标映射正确。
            wheel(tui, wheel_col, top, up=True, times=30)
            tcol, trow, _ = find_text_in_rows(tui, "Thread debugging", top, bottom)
            drag_select(tui, tcol, trow, tcol + len("Thread"), trow)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.35)
            assert last_osc52_text(tui) == "Thread", (
                f"滚动后拖选应复制 Thread，实际 {last_osc52_text(tui)!r}"
            )
            wheel(tui, wheel_col, top, up=False, times=40)
            tui.pump(0.25)

            # 8) 单击清除选区；无选区右键只有 Select All；全选后 Ctrl+C 复制全部日志。
            field_row, top, bottom, left = console_layout(tui)
            col, row, _ = find_text_in_rows(tui, "gs_base", top, bottom)
            click(tui, col, row)
            tui.pump(0.25)
            assert tui.cell_style(col, row)[1] == before_bg, "单击应清除高亮选区"
            right_click(tui, col + 2, row)
            wait_screen(tui, "Select All", "无选区右键菜单未显示 Select All")
            menu_screen = tui.screen_text()
            assert not any(
                "Copy" in line and "Ctrl + C" in line for line in menu_screen.splitlines()
            ), f"无选区时右键菜单不应显示 Copy：\n{menu_screen}"
            sc, sr = find_row(tui, "Select All")
            click(tui, sc + 1, sr)
            tui.pump(0.3)
            tui.send(b"\x03", settle=0.4)
            all_text = last_osc52_text(tui) or ""
            assert "Thread debugging" in all_text and "gs_base" in all_text, (
                f"Select All 复制内容不完整：{all_text[:80]!r} ... {all_text[-80:]!r}"
            )
            assert len(all_text) > 100, f"Select All 应复制全部日志：{len(all_text)} bytes"
            assert "Copied" in status_text(tui), status_text(tui)
            click(tui, col, row)
            tui.pump(0.2)

            # 9) 点击底部输入行后直接键入命令并执行，验证输入行聚焦与提交。
            field_row, top, bottom, left = console_layout(tui)
            click(tui, left + 12, field_row)
            send_text(tui, "/gdb print 31337", per_char=0.008)
            assert "31337" in row_text(tui, field_row), (
                f"点击底部输入行后输入文本未出现：{row_text(tui, field_row)!r}"
            )
            tui.send(ENTER, settle=0.6)
            wait_until(
                tui,
                lambda: "31337" in console_text(tui),
                "底部控制台输入 /gdb print 31337 未输出结果",
            )
            wait_screen(tui, "Evaluate expression", "提交后输入行未清空回占位提示")

            # 10) 点击 TERMINAL 标签切走：DEBUG CONSOLE 输出隐藏；点击 DEBUG
            #     CONSOLE 标签切回后输出恢复。
            click_tab(tui, "TERMINAL")
            wait_screen(tui, "31337", "切到 TERMINAL 标签后输出不应仍显示", absent=True, timeout=3.0)
            click_tab(tui, "DEBUG CONSOLE")
            wait_until(
                tui,
                lambda: "31337" in console_text(tui),
                "切回 DEBUG CONSOLE 标签后输出未恢复",
            )

            # 11) 命令面板 View: Show Debug Console 切回并聚焦底部；直接键入
            #     （不点击输入行）也能执行。
            click_tab(tui, "OUTPUT")
            wait_screen(tui, "31337", "切到 OUTPUT 标签后输出不应仍显示", absent=True, timeout=3.0)
            open_command_palette(tui)
            send_text(tui, "Show Debug Console", per_char=0.008)
            wait_screen(tui, "View: Show Debug Console", "命令面板未显示 View: Show Debug Console")
            tui.send(ENTER, settle=0.35)
            wait_until(
                tui,
                lambda: "31337" in console_text(tui),
                "命令面板执行 View: Show Debug Console 后未显示 DEBUG CONSOLE",
            )
            send_text(tui, "/gdb print 42424", per_char=0.008)
            tui.send(ENTER, settle=0.6)
            wait_until(
                tui,
                lambda: "42424" in console_text(tui),
                "命令面板聚焦底部后直接输入未执行",
            )

            # 12) 软换行：打印超过底部面板宽度的字符串（使用不重复字符，
            #     避免 GDB 压缩为 <repeats N times>），跨两个视觉行拖选复制时
            #     不插入额外换行。
            long_token = "SOFTWRAP_MARK_" + "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789" * 3
            send_text(tui, f'/gdb print "{long_token}"', per_char=0.002)
            tui.pump(0.15)
            tui.send(ENTER, settle=0.7)
            wait_until(
                tui,
                lambda: '= "SOFTWRAP_MARK_' in console_text(tui),
                "长字符串输出未进入控制台输出区",
            )
            field_row, top, bottom, left = console_layout(tui)
            marker_col, marker_row, marker_line = find_text_in_rows(
                tui, '= "SOFTWRAP_MARK_', top, bottom
            )
            dollar_col = marker_line.find("$")
            assert dollar_col >= 0, f"长字符串输出行缺少 $ 前缀：{marker_line!r}"
            second_row = marker_row + 1
            assert second_row <= bottom, f"长字符串未软换行到下一视觉行：\n{tui.screen_text()}"
            second_line = row_text(tui, second_row).rstrip()
            assert len(second_line) > left + 2 and second_line[left + 1 :].strip(), (
                f"软换行第二行没有输出文本：{second_line!r}"
            )
            second_text = second_line[left + 1 :].strip()
            drag_select(tui, dollar_col, marker_row, len(second_line), second_row)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.4)
            wrapped_copy = last_osc52_text(tui) or ""
            assert "SOFTWRAP_MARK_" in wrapped_copy and "ABCDEFGHIJKLMNOP" in wrapped_copy, (
                f"软换行选区复制缺失内容：{wrapped_copy[:80]!r}"
            )
            assert second_text[:8] in wrapped_copy, (
                f"软换行复制未包含第二视觉行文本 {second_text[:8]!r}：{wrapped_copy!r}"
            )
            assert "\n" not in wrapped_copy, (
                f"软换行复制不应插入换行：{wrapped_copy!r}"
            )
            # GDB 自身可能把超长字符串截断成 `..."...`，因此只要求复制结果
            # 覆盖跨行的完整显示内容，而非原始未截断 token 长度。
            assert len(wrapped_copy) > 100, (
                f"软换行复制内容过短：{len(wrapped_copy)} bytes {wrapped_copy!r}"
            )
            click(tui, marker_col + 1, marker_row)
            tui.pump(0.2)

            # 13) F5 继续让程序跑完退出后，底部空闲保留的 DEBUG CONSOLE 仍显示
            #     输出并支持拖选与 Ctrl+C 复制。
            tui.send(F5, settle=0.5)
            wait_screen(tui, "Debug session ended", "F5 后程序未跑完退出", timeout=10.0)
            wait_until(
                tui,
                lambda: "counter=3" in console_text(tui),
                "空闲保留的底部控制台未显示程序输出 counter=3",
            )
            tui.pump(0.3)
            field_row, top, bottom, left = console_layout(tui)
            ccol, crow, _ = find_text_in_rows(tui, "counter=3", top, bottom)
            drag_select(tui, ccol, crow, ccol + len("counter=3"), crow)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.35)
            assert last_osc52_text(tui) == "counter=3", (
                f"空闲保留控制台 Ctrl+C 应复制 counter=3，实际 {last_osc52_text(tui)!r}"
            )
            click(tui, ccol, crow)
            tui.pump(0.2)
        finally:
            tui.send(b"\x03", settle=0.15)
            tui.pump(0.2)
            try:
                tui.wait_exit(timeout=2.0)
            except Exception:
                tui.proc.kill()

        run_copy_on_select_scenario(ws, src)
        print("DEBUG_CONSOLE_PANEL_PTY_OK")


def run_copy_on_select_scenario(ws: Path, src: Path) -> None:
    """真实 PTY：开启 Copy on Selection 后，拖选松手自动复制，单击不复制。"""
    tui = vt.RealCroftPty(
        vt.find_croft_bin(),
        ws,
        open_file=src,
        config={"copy_on_select": True},
        zen=False,
        cols=120,
        rows=36,
        env_overrides=env_overrides(),
    )
    try:
        wait_screen(tui, "main.c", "croft 未就绪（copy_on_select）", timeout=10.0)
        tui.pump(0.3)
        select_config(tui, "Console panel probe")
        wait_screen(tui, "Paused (", "GDB launch 未暂停（copy_on_select）", timeout=15.0)
        wait_screen(tui, "main main.c:", "未停在 main（copy_on_select）", timeout=8.0)
        tui.send(CTRL_SHIFT_D, settle=0.3)
        send_text(tui, "/gdb info registers", per_char=0.008)
        tui.send(ENTER, settle=0.6)
        wait_until(
            tui,
            lambda: "fs_base" in console_text(tui),
            "info registers 未在底部控制台输出寄存器（copy_on_select）",
        )
        tui.pump(0.4)

        _, top, bottom, left = console_layout(tui)
        col, row, _ = find_text_in_rows(tui, "gs_base", top, bottom)
        before_bg = tui.cell_style(col, row)[1]

        # 拖选松手即自动复制。
        drag_select(tui, col, row, col + len("gs_base"), row)
        tui.pump(0.35)
        assert tui.cell_style(col, row)[1] != before_bg, "拖选后应有高亮"
        assert last_osc52_text(tui) == "gs_base", (
            f"Copy on Selection 应自动复制 gs_base，实际 {last_osc52_text(tui)!r}"
        )
        assert "Copied" in status_text(tui), status_text(tui)

        # 单击只清除选区，不触发自动复制。
        before_count = osc52_count(tui)
        click(tui, col, row)
        tui.pump(0.35)
        assert tui.cell_style(col, row)[1] == before_bg, "单击应清除选区高亮"
        assert osc52_count(tui) == before_count, "单击未拖选不应再次复制"
    finally:
        tui.send(b"\x03", settle=0.15)
        tui.pump(0.2)
        try:
            tui.wait_exit(timeout=2.0)
        except Exception:
            tui.proc.kill()


if __name__ == "__main__":
    main()
