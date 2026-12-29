#!/usr/bin/env python3
"""真实 PTY 端到端测试：OUTPUT 面板日志选择与右键复制。

验证底部宽面板 OUTPUT 标签（所有通道：Messages、Debug Console 等）支持
与终端 / DEBUG CONSOLE 一致的鼠标文本选择与复制：
1. `Messages` 通道：修改并保存文件产生状态消息；打开 OUTPUT 面板后
   鼠标拖选日志正文高亮、Ctrl+C（OSC 52）复制、右键 Copy / Select All、
   无选区右键只有 Select All、全选复制当前通道可见日志、单击清除选区；
2. 本机 GDB 调试产生 `Debug Console` 通道日志后，在 OUTPUT 下拉列表中
   切换通道，确认切换通道会清除旧选区；
3. `Debug Console` 通道：滚轮滚动到最早输出后拖选复制（坐标映射随滚动
   变化），跨行拖选含换行，全选复制该通道过滤后的全部日志；
4. 开启 Copy on Selection 后拖选松手自动复制，单击不复制；
5. 隐藏终端保留旧选区时，点击 OUTPUT 工具栏（通道下拉 / clear）松手不得
   落入隐藏终端释放逻辑（不得用终端旧选区覆盖剪贴板）；
6. 滚动条列/工具栏上的右键不弹日志菜单（不误触选择菜单）。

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

CTRL_SHIFT_P = b"\x1b[112;6u"
CTRL_SHIFT_D = b"\x1b[100;6u"
F5 = b"\x1b[15~"
ENTER = b"\r"

OSC52_RE = re.compile(rb"\x1b\]52;[^;]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)")

SOURCE = """#include <stdio.h>

int main(void) {
    for (int i = 0; i < 26; i++) {
        printf("probe-line-%02d\\n", i);
    }
    printf("tail-marker\\n");
    return 0;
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


def env_overrides() -> dict[str, str | None]:
    # 让系统剪贴板工具不可用，稳定走 OSC 52，便于从真实 PTY 字节流核对复制内容。
    return {"DISPLAY": None, "WAYLAND_DISPLAY": None}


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


def find_last_text(
    tui: vt.RealCroftPty, needle: str
) -> tuple[int, int, str]:
    """返回屏幕文本中最后一次出现 `needle` 的 (列, 行, 该行文本)。"""
    found: list[tuple[int, int, str]] = []
    for row in range(tui.rows):
        line = row_text(tui, row)
        col = line.rfind(needle)
        if col >= 0:
            found.append((col, row, line))
    if not found:
        raise AssertionError(f"屏幕上找不到 {needle!r}:\n{tui.screen_text()}")
    return found[-1]


def bottom_tab_row(tui: vt.RealCroftPty) -> int:
    for row in range(tui.rows):
        line = row_text(tui, row)
        if all(label in line for label in ("PROBLEMS", "OUTPUT", "DEBUG CONSOLE", "TERMINAL")):
            return row
    raise AssertionError(f"找不到底部面板标签栏：\n{tui.screen_text()}")


def bottom_panel_left(tui: vt.RealCroftPty) -> int:
    strip = bottom_tab_row(tui)
    line = row_text(tui, strip)
    col = line.find("PROBLEMS")
    assert col > 0, f"标签栏缺少 PROBLEMS：{line!r}"
    return col - 1


def output_layout(tui: vt.RealCroftPty) -> tuple[int, int, int, int]:
    """返回 OUTPUT 面板 (toolbar_row, top, bottom, left_col)。

    标签栏下方一行是工具栏（通道下拉 + ≥level/rpc/clear），再下一行起是
    日志正文；最后三行是底部边框/分隔与状态栏。
    """
    strip = bottom_tab_row(tui)
    left = bottom_panel_left(tui)
    toolbar = strip + 1
    line = row_text(tui, toolbar)
    assert "≥" in line and "clear" in line, (
        f"标签栏下方应是 OUTPUT 工具栏：{line!r}\n{tui.screen_text()}"
    )
    top = toolbar + 1
    bottom = tui.rows - 3
    if bottom < top:
        raise AssertionError(f"OUTPUT 面板没有日志正文区：\n{tui.screen_text()}")
    return toolbar, top, bottom, left


def output_text(tui: vt.RealCroftPty) -> str:
    _, top, bottom, left = output_layout(tui)
    return "\n".join(
        row_text(tui, row)[left + 1 :].rstrip() for row in range(top, bottom + 1)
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


def open_command_palette(tui: vt.RealCroftPty) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Type a command", "命令面板未打开")


def run_palette_command(tui: vt.RealCroftPty, query: str, title: str) -> None:
    open_command_palette(tui)
    send_text(tui, query, per_char=0.008)
    wait_screen(tui, title, f"命令面板未显示 {title!r}")
    tui.send(ENTER, settle=0.4)


def select_config(tui: vt.RealCroftPty, config_name: str) -> None:
    run_palette_command(tui, "Select and Start Debugging", "Debug: Select and Start Debugging")
    wait_screen(tui, "Debug Configuration", "未打开 Debug Configuration 选择器")
    wait_screen(tui, config_name, "配置选择器未列出目标配置")
    send_text(tui, config_name, per_char=0.008)
    wait_screen(tui, config_name, "过滤后配置未显示")
    tui.send(ENTER, settle=0.3)


def select_channel_via_palette(tui: vt.RealCroftPty, channel: str) -> None:
    run_palette_command(tui, "Output: Select Channel", "Output: Select Channel")
    wait_screen(tui, "Output Channels", "未打开 Output Channels 选择器")
    send_text(tui, channel, per_char=0.012)
    wait_screen(tui, channel, f"通道选择器未列出 {channel!r}")
    tui.send(ENTER, settle=0.4)
    wait_screen(tui, channel, f"未切换到通道 {channel!r}")


def select_channel_via_dropdown(tui: vt.RealCroftPty, channel: str) -> None:
    toolbar, _, _, left = output_layout(tui)
    click(tui, left + 2, toolbar, settle=0.35)
    wait_screen(tui, "Debug Console", "OUTPUT 通道下拉列表未打开")
    col, row = find_row(tui, channel)
    click(tui, col + 1, row, settle=0.4)
    # 下拉关闭后工具栏应显示该通道名。
    wait_until(
        tui,
        lambda: channel in row_text(tui, output_layout(tui)[0]),
        f"工具栏未显示通道 {channel!r}",
    )


def click_menu_item(tui: vt.RealCroftPty, label: str, *, settle: float = 0.35) -> None:
    col, row = find_row(tui, label)
    click(tui, col + 1, row, settle=settle)


def click_tab(tui: vt.RealCroftPty, label: str) -> None:
    strip = bottom_tab_row(tui)
    line = row_text(tui, strip)
    col = line.find(label)
    assert col >= 0, f"标签栏找不到 {label!r}: {line!r}"
    click(tui, col + 1, strip, settle=0.4)


def main() -> None:
    if shutil.which("gcc") is None or shutil.which("gdb") is None:
        print("SKIP: 缺少 gcc 或 gdb，跳过 OUTPUT 面板选择复制 PTY 测试")
        return
    with tempfile.TemporaryDirectory(prefix="croft-output-select-") as tmp:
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
                            "name": "Output panel probe",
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
            config={"vim_mode": False},
            env_overrides=env_overrides(),
        )
        try:
            wait_screen(tui, "main.c", "croft 未就绪", timeout=10.0)
            tui.pump(0.3)

            # 0) 修改并保存文件，让状态消息进入 Messages 通道。
            tui.send("x", settle=0.15)
            tui.send(b"\x13", settle=0.5)
            wait_until(
                tui,
                lambda: "Saved" in status_text(tui),
                "保存文件后状态栏未显示 Saved",
            )
            tui.pump(0.3)

            # 1) 打开 OUTPUT 面板（此时只有 Messages 通道）。
            run_palette_command(tui, "Show Output", "View: Show Output")
            toolbar, top, bottom, left = output_layout(tui)
            assert "Messages" in row_text(tui, toolbar), row_text(tui, toolbar)
            out = output_text(tui)
            assert "Saved" in out and "Ready" in out, f"Messages 通道内容不完整：\n{out}"

            # 2) 鼠标拖选 "Saved" 并 Ctrl+C：高亮出现、OSC 52 只含选中正文，
            #    不含 OUTPUT 的 info 级别标签。
            saved_col, saved_row, saved_line = find_text_in_rows(tui, "Saved /tmp", top, bottom)
            before_bg = tui.cell_style(saved_col, saved_row)[1]
            drag_select(tui, saved_col, saved_row, saved_col + len("Saved"), saved_row)
            tui.pump(0.25)
            assert tui.cell_style(saved_col, saved_row)[1] != before_bg, "拖选后应有高亮背景"
            tui.send(b"\x03", settle=0.4)
            assert "Copied" in status_text(tui), status_text(tui)
            assert last_osc52_text(tui) == "Saved", (
                f"Ctrl+C 应复制选中的 Saved，实际 {last_osc52_text(tui)!r}"
            )
            # 状态变化会追加到 Messages 通道，等它同步并继续贴底。
            tui.pump(0.35)

            # 3) 选区上右键显示 Copy (Ctrl+C) / Select All，点击 Copy 复制当前选区。
            right_click(tui, saved_col + 2, saved_row)
            wait_screen(tui, "Select All", "OUTPUT 选区右键菜单未显示 Select All")
            menu_screen = tui.screen_text()
            assert any(
                "Copy" in line and "Ctrl + C" in line for line in menu_screen.splitlines()
            ), f"OUTPUT 选区右键菜单缺少 Copy：\n{menu_screen}"
            before_count = osc52_count(tui)
            click_menu_item(tui, "Copy")
            wait_screen(tui, "Select All", "点击 Copy 后右键菜单未关闭", absent=True, timeout=2.0)
            assert osc52_count(tui) == before_count + 1, "右键 Copy 未触发一次复制"
            assert last_osc52_text(tui) == "Saved", (
                f"右键 Copy 应复制当前选区：{last_osc52_text(tui)!r}"
            )
            assert tui.cell_style(saved_col, saved_row)[1] != before_bg, "右键 Copy 后选区应保留"

            # 4) 单击日志正文清除选区；无选区右键仅显示 Select All。
            click(tui, saved_col, saved_row)
            tui.pump(0.25)
            assert tui.cell_style(saved_col, saved_row)[1] == before_bg, "单击应清除日志选区"
            right_click(tui, saved_col + 2, saved_row)
            wait_screen(tui, "Select All", "无选区右键菜单未显示 Select All")
            menu_screen = tui.screen_text()
            assert not any(
                "Copy" in line and "Ctrl + C" in line for line in menu_screen.splitlines()
            ), f"无选区时右键菜单不应显示 Copy：\n{menu_screen}"

            # 5) 右键 Select All 全选当前通道可见日志，再 Ctrl+C 复制。
            click_menu_item(tui, "Select All")
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.4)
            all_text = last_osc52_text(tui) or ""
            assert "Ready" in all_text and "Saved" in all_text, (
                f"Messages 全选复制内容不完整：{all_text[:200]!r}"
            )
            assert "\n" in all_text, f"全选复制应含多行：{all_text[:200]!r}"
            assert "info " not in all_text, (
                f"全选复制不应包含级别标签前缀：{all_text[:200]!r}"
            )
            tui.pump(0.35)

            # 6) 使用本机 GDB 调试产生 Debug Console 通道输出（info registers
            #    的寄存器行 + 程序 stdout 的 26 行 probe-line 与 tail-marker）。
            select_config(tui, "Output panel probe")
            wait_screen(tui, "Paused (", "GDB launch 未暂停", timeout=15.0)
            wait_screen(tui, "main main.c:", "未停在 main", timeout=8.0)
            tui.send(CTRL_SHIFT_D, settle=0.3)
            send_text(tui, "/gdb info registers", per_char=0.008)
            tui.send(ENTER, settle=0.6)
            wait_until(
                tui,
                lambda: "fs_base" in tui.screen_text(),
                "info registers 未在 DEBUG CONSOLE 输出寄存器",
            )
            tui.pump(0.4)
            tui.send(F5, settle=0.5)
            wait_until(
                tui,
                lambda: "tail-marker" in tui.screen_text(),
                "程序运行后 DEBUG CONSOLE 未显示 tail-marker",
                timeout=12.0,
            )
            tui.pump(0.5)

            # 切回 OUTPUT 面板：之前选中的是 Messages 通道。
            run_palette_command(tui, "Show Output", "View: Show Output")
            toolbar, top, bottom, left = output_layout(tui)
            assert "Messages" in row_text(tui, toolbar), (
                f"重新打开 OUTPUT 应保留 Messages 通道：{row_text(tui, toolbar)!r}"
            )
            # 用工具栏下拉切换到 Debug Console 通道；切换通道要清除旧选区。
            select_channel_via_dropdown(tui, "Debug Console")
            toolbar, top, bottom, left = output_layout(tui)
            out = output_text(tui)
            assert "Debug Console" in row_text(tui, toolbar), row_text(tui, toolbar)
            assert "tail-marker" in out or "probe-line-" in out, (
                f"Debug Console 通道未显示程序输出：\n{out}"
            )

            # 切换通道后旧选区已清除：右键正文只有 Select All。
            col, row, _ = find_text_in_rows(tui, "tail-marker", top, bottom)
            right_click(tui, col + 1, row)
            wait_screen(tui, "Select All", "切换通道后右键菜单未显示 Select All")
            menu_screen = tui.screen_text()
            assert not any(
                "Copy" in line and "Ctrl + C" in line for line in menu_screen.splitlines()
            ), f"切换通道后选区应已清除：\n{menu_screen}"
            tui.send(b"\x1b", settle=0.25)

            # 7) 滚轮向上滚到最早输出后拖选复制：坐标映射跟随滚动。
            wheel_col = left + 6
            wheel(tui, wheel_col, top + 1, up=True, times=40)
            top_text = output_text(tui)
            assert "tail-marker" not in top_text, f"向上滚动未离开最新输出：\n{top_text}"
            # 取当前可见第一条带 gdb 的行（GDB 发出的 MI 命令日志）验证滚动
            # 后的屏幕坐标映射；若无则用第一条非空行。
            needle = None
            for line in top_text.splitlines():
                stripped = line.strip()
                if "[gdb]" in stripped:
                    needle = "gdb"
                    break
            if needle is None:
                for line in top_text.splitlines():
                    if "probe-line-" in line or "Thread debugging" in line:
                        needle = line.split()[-1][:8]
                        break
            assert needle, f"滚动顶部没有可选择的日志：\n{top_text}"
            scol, srow, sline = find_text_in_rows(tui, needle, top, bottom)
            drag_select(tui, scol, srow, scol + len(needle), srow)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.4)
            assert last_osc52_text(tui) == needle, (
                f"滚动后拖选 {needle!r} 复制结果不符：{last_osc52_text(tui)!r}"
            )
            wheel(tui, wheel_col, top + 1, up=False, times=40)

            # 8) Debug Console 通道跨行拖选：从 tail-marker 行拖到上一行，复制含换行。
            col, row, _ = find_text_in_rows(tui, "tail-marker", top, bottom)
            prev_row = row - 1
            prev_col = row_text(tui, prev_row).find("probe-line-25")
            assert prev_col >= 0, f"tail-marker 上一行应为 probe-line-25：{row_text(tui, prev_row)!r}"
            drag_select(tui, prev_col, prev_row, col + len("tail-marker"), row)
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.4)
            copied = last_osc52_text(tui) or ""
            assert "probe-line-25" in copied and "tail-marker" in copied and "\n" in copied, (
                f"跨行选区复制内容不正确：{copied!r}"
            )

            # 9) Debug Console 通道 Select All 全选复制（含最早寄存器与最后输出）。
            click(tui, col, row)
            tui.pump(0.2)
            right_click(tui, col + 1, row)
            wait_screen(tui, "Select All", "Debug Console 无选区右键菜单未显示 Select All")
            click_menu_item(tui, "Select All")
            tui.pump(0.25)
            tui.send(b"\x03", settle=0.5)
            all_debug = last_osc52_text(tui) or ""
            assert "probe-line-00" in all_debug and "tail-marker" in all_debug, (
                f"Debug Console 全选内容不完整：{all_debug[:120]!r} ... {all_debug[-120:]!r}"
            )
            assert "fs_base" in all_debug, "Debug Console 全选应包含 info registers 输出"
            assert not any(
                line.startswith(("trace ", "debug ", "info ", "warn ", "error "))
                for line in all_debug.splitlines()
            ), f"Debug Console 全选不应包含级别标签：{all_debug[:200]!r}"
            tui.pump(0.35)

            # 10) 右键工具栏与滚动条列不弹日志菜单（不误触 Copy/Select All）。
            toolbar, top, bottom, left = output_layout(tui)
            right_click(tui, left + 2, toolbar)
            tui.pump(0.3)
            assert "Select All" not in tui.screen_text(), (
                f"工具栏右键不应弹日志菜单：\n{tui.screen_text()}"
            )
            right_click(tui, tui.cols - 1, top)
            tui.pump(0.3)
            assert "Select All" not in tui.screen_text(), (
                f"滚动条列右键不应弹日志菜单：\n{tui.screen_text()}"
            )
        finally:
            tui.send(b"\x03", settle=0.15)
            tui.pump(0.2)
            try:
                tui.wait_exit(timeout=2.0)
            except Exception:
                tui.proc.kill()

        run_copy_on_select_scenario(ws, src)
        print("OUTPUT_PANEL_SELECT_COPY_PTY_OK")


def run_copy_on_select_scenario(ws: Path, src: Path) -> None:
    """真实 PTY：开启 Copy on Selection 后 OUTPUT 拖选松手自动复制，单击不复制。"""
    tui = vt.RealCroftPty(
        vt.find_croft_bin(),
        ws,
        open_file=src,
        zen=False,
        cols=120,
        rows=36,
        config={"vim_mode": False, "copy_on_select": True},
        env_overrides=env_overrides(),
    )
    try:
        wait_screen(tui, "main.c", "croft 未就绪（copy_on_select）", timeout=10.0)
        tui.pump(0.3)
        # 修改并保存产生一条新的 Messages 消息。
        tui.send("y", settle=0.15)
        tui.send(b"\x13", settle=0.5)
        wait_until(
            tui,
            lambda: "Saved" in status_text(tui),
            "copy_on_select 场景保存后状态栏未显示 Saved",
        )
        tui.pump(0.3)

        # 在真实终端中输出一行文本并拖选：Copy on Selection 松手后终端保留
        # 该旧选区，为后面点击 OUTPUT 工具栏的回归断言做准备。
        marker = "TERM_OLD_SELECTION_MARK"
        click_tab(tui, "TERMINAL")
        tui.pump(0.5)
        tui.send(f"echo {marker}\r".encode(), settle=0.6)
        wait_until(
            tui,
            lambda: tui.screen_text().count(marker) >= 2,
            "TERMINAL 未执行 echo 输出测试标记",
        )
        tcol, trow, _ = find_last_text(tui, marker)
        drag_select(tui, tcol, trow, tcol + len(marker), trow)
        tui.pump(0.4)
        assert last_osc52_text(tui) == marker, (
            f"终端拖选松手应自动复制 {marker}，实际 {last_osc52_text(tui)!r}"
        )
        terminal_copy_count = osc52_count(tui)

        # 切到 OUTPUT 面板（键盘命令路径；终端旧选区被隐藏但保留）。
        run_palette_command(tui, "Show Output", "View: Show Output")
        toolbar, top, bottom, left = output_layout(tui)
        assert "Messages" in row_text(tui, toolbar) or "Debug Console" in row_text(
            tui, toolbar
        ), f"OUTPUT 工具栏异常：{row_text(tui, toolbar)!r}"
        if "Messages" not in row_text(tui, toolbar):
            select_channel_via_palette(tui, "Messages")
            toolbar, top, bottom, left = output_layout(tui)
        col, row, _ = find_text_in_rows(tui, "Saved /tmp", top, bottom)
        before_bg = tui.cell_style(col, row)[1]
        before_count = osc52_count(tui)
        drag_select(tui, col, row, col + len("Saved"), row)
        tui.pump(0.4)
        assert tui.cell_style(col, row)[1] != before_bg, "Copy on Selection 拖选后应有高亮"
        assert osc52_count(tui) == before_count + 1, "Copy on Selection 松手未自动复制"
        assert last_osc52_text(tui) == "Saved", (
            f"Copy on Selection 应自动复制 Saved，实际 {last_osc52_text(tui)!r}"
        )
        assert "Copied" in status_text(tui), status_text(tui)
        # 单击只清除选区，不自动复制。
        count_after_drag = osc52_count(tui)
        click(tui, col, row)
        tui.pump(0.35)
        assert tui.cell_style(col, row)[1] == before_bg, "单击应清除选区高亮"
        assert osc52_count(tui) == count_after_drag, "单击未拖选不应再次复制"

        # 隐藏终端仍保留旧选区：点击 OUTPUT 工具栏的通道下拉、松手关闭下拉
        # 以及点击 clear 按钮，都不能落入隐藏终端的释放逻辑而复制旧选区。
        assert osc52_count(tui) >= terminal_copy_count
        assert last_osc52_text(tui) == "Saved", last_osc52_text(tui)
        toolbar, _, _, left = output_layout(tui)
        before = osc52_count(tui)
        click(tui, left + 2, toolbar)
        tui.pump(0.3)
        assert tui.screen_text().count("Messages") >= 2, (
            f"点击 OUTPUT 工具栏通道名应打开通道下拉：\n{tui.screen_text()}"
        )
        assert osc52_count(tui) == before, (
            "打开 OUTPUT 通道下拉后松手不应复制隐藏终端的旧选区"
        )
        assert last_osc52_text(tui) == "Saved", last_osc52_text(tui)
        click(tui, left + 2, toolbar)
        tui.pump(0.3)
        assert osc52_count(tui) == before, (
            "关闭 OUTPUT 通道下拉后松手不应复制隐藏终端的旧选区"
        )
        toolbar, _, _, _ = output_layout(tui)
        clear_col = row_text(tui, toolbar).find("clear")
        assert clear_col >= 0, f"OUTPUT 工具栏找不到 clear：{row_text(tui, toolbar)!r}"
        click(tui, clear_col + 1, toolbar)
        tui.pump(0.3)
        assert osc52_count(tui) == before, (
            "点击 OUTPUT clear 后松手不应复制隐藏终端的旧选区"
        )
        assert last_osc52_text(tui) != marker, (
            f"点击 OUTPUT 工具栏不应复制隐藏终端旧选区：{last_osc52_text(tui)!r}"
        )
    finally:
        tui.send(b"\x03", settle=0.15)
        tui.pump(0.2)
        try:
            tui.wait_exit(timeout=2.0)
        except Exception:
            tui.proc.kill()


if __name__ == "__main__":
    main()
