#!/usr/bin/env python3
"""真实 PTY 端到端测试：Run & Debug 面板 DEBUG CONSOLE 输出区。

验证本机 GNU GDB 调试暂停时，DEBUG CONSOLE 区域（从上到下为分隔条、标题、
REPL 输入框、日志输出区）：
1. 默认按内容最多显示 6 行并带右侧垂直滚动条；
2. 鼠标滚轮在控制台输出区向上滚动可看到更早输出，向下滚回底部；
3. 拖动控制台与调试树之间的分隔条可调整输出区高度（拉高、缩到最小 1 行）；
4. 点击 `DEBUG CONSOLE` 标题可折叠/展开输出区，展开后恢复调整后的高度；
5. 点击/拖动控制台滚动条可在顶部与底部之间跳转；
6. 调整后的高度在折叠/展开后保持；
7. 鼠标拖选输出日志可高亮并用 Ctrl+C 复制选区文本；
8. 选区上右键可 Copy / Select All；无选区右键可 Select All 并复制全部日志；
9. 滚动到更早输出、跨行和软换行处拖选复制的文本正确；
10. 开启 Copy on Selection 时松手自动复制，单击不复制。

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


def open_command_palette(tui: vt.RealCroftPty) -> None:
    tui.send(b"\x1b[112;6u", settle=0.25)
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


def row_text(tui: vt.RealCroftPty, row: int) -> str:
    return "".join(tui.grid[row])


def find_row(tui: vt.RealCroftPty, needle: str) -> tuple[int, int]:
    """返回屏幕文本中首次出现 `needle` 的 0-based (列, 行)。"""
    for row in range(tui.rows):
        col = row_text(tui, row).find(needle)
        if col >= 0:
            return col, row
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{tui.screen_text()}")


def panel_right(tui: vt.RealCroftPty, row: int) -> int:
    """侧栏该行右边框 `▕` 的 0-based 列。"""
    line = row_text(tui, row).rstrip()
    idx = line.rfind("▕")
    if idx < 0:
        raise AssertionError(f"第 {row} 行找不到侧栏右边框：{line!r}")
    return idx


def console_splitter_row(tui: vt.RealCroftPty) -> int:
    """分隔条是侧栏内一整行 `─`；返回其 0-based 行。"""
    hits = [
        row
        for row in range(tui.rows)
        if row_text(tui, row).count("─") >= 10
    ]
    if len(hits) != 1:
        raise AssertionError(
            f"期望唯一的分隔条行，实际 {hits}:\n{tui.screen_text()}"
        )
    return hits[0]


def console_layout(tui: vt.RealCroftPty) -> tuple[int, int, int]:
    """返回 (label_col, label_row, output_rows)：标题位置与当前输出区行数。

    新布局从上到下依次是分隔条、`DEBUG CONSOLE` 标题、REPL 输入行、日志输出区，
    输出区贴住面板底部；折叠或没有输出时标题/输入落在底部两行，输出区为 0 行。
    """
    label_col, label_row = find_row(tui, "DEBUG CONSOLE")
    right = panel_right(tui, label_row)
    row = label_row + 2
    end = row
    while end < tui.rows and tui.grid[end][right] == "▕":
        end += 1
    return label_col, label_row, end - row


def console_text(tui: vt.RealCroftPty) -> str:
    """当前屏幕 DEBUG CONSOLE 输出区的文本（不含标题与输入框）。"""
    _, label_row, rows = console_layout(tui)
    if rows == 0:
        return ""
    right = panel_right(tui, label_row)
    return "\n".join(
        row_text(tui, row)[1:right] for row in range(label_row + 2, label_row + 2 + rows)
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
            tui.send(CTRL_SHIFT_D, settle=0.3)
            send_text(tui, "/gdb info registers", per_char=0.008)
            tui.send(ENTER, settle=0.6)
            wait_screen(tui, "fs_base", "info registers 未输出寄存器", timeout=8.0)
            tui.pump(0.4)

            # 1) 默认：标题与输入框在输出区上方，输出区 6 行、上方有分隔条、右侧有滚动条。
            label_col, label_row, rows = console_layout(tui)
            assert "▾ DEBUG CONSOLE" in row_text(tui, label_row), row_text(tui, label_row)
            _, field_row = find_row(tui, "Evaluate expression")
            assert field_row == label_row + 1, (
                f"输入框应紧跟 DEBUG CONSOLE 标题下方：{label_row} vs {field_row}"
            )
            assert rows == 6, f"默认输出区应为 6 行，实际 {rows}:\n{tui.screen_text()}"
            splitter_row = console_splitter_row(tui)
            assert splitter_row == label_row - 1, "分隔条应在 DEBUG CONSOLE 标题上方"
            right = panel_right(tui, label_row)
            bar_col = right - 1
            assert scrollbar_has_thumb(
                tui, label_row + 2, label_row + 2 + rows - 1, bar_col
            ), "内容超出时控制台右侧应有可见滚动条滑块"
            out = console_text(tui)
            assert "gs_base" in out, f"默认应显示最新寄存器行：\n{out}"
            assert "k0 " not in out, f"默认不应显示更早的 k0：\n{out}"

            # 2) 滚轮在控制台区向上滚到顶部，向下滚回最新输出。
            wheel_col = max(label_col + 2, 12)
            wheel_row = label_row + 2
            wheel(tui, wheel_col, wheel_row, up=True, times=30)
            up_text = console_text(tui)
            assert "Thread debugging" in up_text, (
                f"控制台向上滚动应显示最早输出：\n{up_text}\n{tui.screen_text()}"
            )
            wheel(tui, wheel_col, wheel_row, up=False, times=40)
            down_text = console_text(tui)
            assert "gs_base" in down_text, (
                f"控制台向下滚回应回到最新输出：\n{down_text}\n{tui.screen_text()}"
            )

            # 3) 拖动分隔条拉高 4 行：从 6 行变为 10 行。
            old_splitter = console_splitter_row(tui)
            drag_vertical(tui, wheel_col, old_splitter, old_splitter - 4)
            tui.pump(0.3)
            label_col, label_row, rows = console_layout(tui)
            assert rows == 10, (
                f"上拖 4 行后输出区应为 10 行，实际 {rows}:\n{tui.screen_text()}"
            )
            assert console_splitter_row(tui) == old_splitter - 4
            assert "k5 " in console_text(tui), (
                f"拉高后应能看到原来被截断的更早寄存器行：\n{console_text(tui)}"
            )

            # 4) 向下拖到最小高度 1 行，再拉回 10 行。
            splitter_row = console_splitter_row(tui)
            drag_vertical(tui, wheel_col, splitter_row, tui.rows - 3)
            tui.pump(0.3)
            _, label_row, rows = console_layout(tui)
            assert rows == 1, f"下拉后最小高度应为 1 行，实际 {rows}:\n{tui.screen_text()}"
            splitter_row = console_splitter_row(tui)
            drag_vertical(tui, wheel_col, splitter_row, splitter_row - 9)
            tui.pump(0.3)
            _, label_row, rows = console_layout(tui)
            assert rows == 10, f"重新拉高后应为 10 行，实际 {rows}:\n{tui.screen_text()}"
            # 拉高后滚回底部，确保后续展开能看到最新行。
            wheel(tui, wheel_col, label_row + 2, up=False, times=20)
            assert "gs_base" in console_text(tui), console_text(tui)

            # 5) 点击标题折叠/展开，展开后保持调整后的 10 行高度。
            label_col, label_row = find_row(tui, "DEBUG CONSOLE")
            click(tui, label_col, label_row)
            tui.pump(0.3)
            label_col, label_row, rows = console_layout(tui)
            assert rows == 0, f"折叠后不应显示输出区：\n{tui.screen_text()}"
            assert "▸ DEBUG CONSOLE" in row_text(tui, label_row)
            assert "gs_base" not in tui.screen_text(), "折叠后输出内容应隐藏"
            _, field_row = find_row(tui, "Evaluate expression")
            assert field_row == label_row + 1, "折叠后输入框仍在标题下方"
            click(tui, label_col, label_row)
            tui.pump(0.3)
            label_col, label_row, rows = console_layout(tui)
            assert rows == 10, (
                f"展开后应恢复调整后的 10 行高度，实际 {rows}:\n{tui.screen_text()}"
            )
            assert "▾ DEBUG CONSOLE" in row_text(tui, label_row)
            _, field_row = find_row(tui, "Evaluate expression")
            assert field_row == label_row + 1, "展开后输入框仍在标题下方"
            assert "gs_base" in console_text(tui), console_text(tui)

            # 6) 点击/拖动控制台滚动条：顶部显示最早输出，拖到底部回到最新行。
            right = panel_right(tui, label_row)
            bar_col = right - 1
            top_row = label_row + 2
            bottom_row = label_row + 2 + rows - 1
            assert scrollbar_has_thumb(tui, top_row, bottom_row, bar_col)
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

            # 7) 鼠标拖选同一条日志并 Ctrl+C 复制；选中区域有高亮。
            label_col, label_row, rows = console_layout(tui)
            top = label_row + 2
            bottom = top + rows - 1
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

            # 8) 选区上右键显示 Copy / Select All，点击 Copy 复制当前选区。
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

            # 9) 跨行/软换行拖选：从 fs_base 行拖到 gs_base 行，复制含换行文本。
            fcol, frow, _ = find_text_in_rows(tui, "fs_base", top, bottom)
            drag_select(tui, fcol, frow, col + len("gs_base"), row)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.35)
            copied = last_osc52_text(tui) or ""
            assert "fs_base" in copied and "gs_base" in copied and "\n" in copied, (
                f"跨行选区复制内容不正确：{copied!r}"
            )

            # 10) 滚到最早输出后拖选 Thread token，确认滚动窗口坐标映射正确。
            wheel_col = max(label_col + 2, 12)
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

            # 11) 单击清除选区；无选区右键只有 Select All；全选后 Ctrl+C 复制全部日志。
            label_col, label_row, rows = console_layout(tui)
            top = label_row + 2
            bottom = top + rows - 1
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

            # 12) F5 继续让程序跑完退出后，空闲面板保留的 DEBUG CONSOLE 仍支持
            #     拖选与 Ctrl+C 复制。
            tui.send(b"\x1b[15~", settle=0.5)
            wait_screen(tui, "Debug session ended", "F5 后程序未跑完退出", timeout=10.0)
            tui.pump(0.4)
            idle_label_col, idle_label_row = find_row(tui, "DEBUG CONSOLE")
            assert "▾" not in row_text(tui, idle_label_row), (
                f"空闲保留控制台标题不应带折叠箭头：{row_text(tui, idle_label_row)!r}"
            )
            idle_top = idle_label_row + 1
            icol, irow = None, None
            for idle_needle in ("gs_base", "fs_base", "counter=3"):
                try:
                    icol, irow, _ = find_text_in_rows(
                        tui, idle_needle, idle_top, tui.rows - 1
                    )
                    idle_token = idle_needle
                    break
                except AssertionError:
                    continue
            assert icol is not None and irow is not None, (
                f"空闲保留控制台未显示预期日志：\n{tui.screen_text()}"
            )
            drag_select(tui, icol, irow, icol + len(idle_token), irow)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.35)
            assert last_osc52_text(tui) == idle_token, (
                f"空闲保留控制台 Ctrl+C 应复制 {idle_token}，实际 {last_osc52_text(tui)!r}"
            )
            click(tui, icol, irow)
            tui.pump(0.2)
        finally:
            tui.send(b"\x03", settle=0.2)
            tui.pump(0.3)
            try:
                tui.wait_exit(timeout=3.0)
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
        wait_screen(tui, "fs_base", "info registers 未输出寄存器（copy_on_select）", timeout=8.0)
        tui.pump(0.4)

        label_col, label_row, rows = console_layout(tui)
        top = label_row + 2
        bottom = top + rows - 1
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
        tui.send(b"\x03", settle=0.2)
        tui.pump(0.3)
        try:
            tui.wait_exit(timeout=3.0)
        except Exception:
            tui.proc.kill()


if __name__ == "__main__":
    main()
