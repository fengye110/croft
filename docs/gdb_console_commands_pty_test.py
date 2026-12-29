#!/usr/bin/env python3
"""真实 PTY 端到端测试：GDB 调试控制台指令与 BREAKPOINTS / WATCH 同步。

验证本机 GNU GDB 调试暂停时在 DEBUG CONSOLE 直接输入 GDB 指令：
1. `list` 输出源码到调试控制台；
2. `next`/`n`、`step`/`s`、`finish`、`continue`/`c` 控制目标执行；
3. `break add` 新增源码断点后 BREAKPOINTS 立即出现，`delete <编号>` 与无参数
   `delete` 删除断点后 BREAKPOINTS 同步移除；`c` 能命中控制台添加的断点；
4. `watch x`、`rwatch g`、`awatch g` 新增 watchpoint 后 WATCH 面板立即出现
   对应表达式，`delete <编号>` 与无参数 `delete` 删除后 WATCH 同步移除；
   `watch` + `awatch` 同表达式只占一行、✕ 一次删掉两个编号；`watch -l x`
   去掉 `-location` 前缀；`wa`/`rw`/`aw` 缩写同样同步；
5. 两个表达式只删其中一个时保留另一个；WATCH 行右键 Remove Expression、
   Edit Expression（替换时删除旧表达式对应 watchpoint）、键盘 Delete 均同步
   删除 GDB watchpoint，之后 `/gdb info watch` 为 `No watchpoints.`；
6. 前端先添加同名 watch 再在控制台 `watch` 不重复行；命令面板
   `Debug: Remove All Watch Expressions` 清空 WATCH 并删除全部控制台
   watchpoint；无参数 `delete` 同时清空控制台新增的断点与 watchpoint。

依赖环境：`gcc`、`gdb`。脚本启动最新编译的 `croft` 二进制，在真实 PTY 中
通过键盘输入走真实用户路径。
"""

from __future__ import annotations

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
ENTER = b"\r"

SOURCE = """#include <stdio.h>
volatile int g = 0;

int add(int a, int b) {
    int sum = a + b;
    return sum;
}

int main(void) {
    int x = 1;
    g = add(x, 2);
    x = x + g;
    g = add(x, 1);
    printf("x=%d g=%d\\n", x, g);
    return x;
}
"""


def send_text(tui: vt.RealCroftPty, text: str, *, per_char: float = 0.008) -> None:
    for ch in text:
        tui.send(ch, settle=per_char)
    tui.pump(0.05)


def row_text(tui: vt.RealCroftPty, row: int) -> str:
    return "".join(tui.grid[row])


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


def find_row(tui: vt.RealCroftPty, needle: str) -> tuple[int, int]:
    for row in range(tui.rows):
        col = row_text(tui, row).find(needle)
        if col >= 0:
            return col, row
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{tui.screen_text()}")


def panel_right(tui: vt.RealCroftPty, row: int) -> int:
    line = row_text(tui, row).rstrip()
    idx = line.rfind("▕")
    if idx < 0:
        raise AssertionError(f"第 {row} 行找不到侧栏右边框：{line!r}")
    return idx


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
    if col <= 0:
        raise AssertionError(f"标签栏缺少 PROBLEMS：{line!r}")
    return col - 1


def console_layout(tui: vt.RealCroftPty) -> tuple[int, int, int, int]:
    """返回底部 (field_row, output_top, output_bottom, left_col)。"""
    strip = bottom_tab_row(tui)
    left = bottom_panel_left(tui)
    field_row = None
    for row in range(strip + 1, tui.rows):
        if "❯" in row_text(tui, row):
            field_row = row
            break
    if field_row is None:
        raise AssertionError(f"找不到 DEBUG CONSOLE 输入行：\n{tui.screen_text()}")
    return field_row, field_row + 1, tui.rows - 3, left


def console_text(tui: vt.RealCroftPty) -> str:
    """当前屏幕底部 DEBUG CONSOLE 输出区的文本。"""
    _, top, bottom, left = console_layout(tui)
    return "\n".join(
        row_text(tui, row)[left + 1 :].rstrip() for row in range(top, bottom + 1)
    )


def watch_region(tui: vt.RealCroftPty) -> str:
    """侧栏 WATCH 区域（标题之后到下一个 section 标题/分隔条之前）的文本。"""
    start = None
    for row in range(tui.rows):
        line = row_text(tui, row)
        if "▾ WATCH" in line or "▸ WATCH" in line:
            start = row
            break
    if start is None:
        raise AssertionError(f"屏幕上找不到 WATCH 标题：\n{tui.screen_text()}")
    right = panel_right(tui, start)
    out = []
    for row in range(start + 1, tui.rows):
        line = row_text(tui, row)
        if any(
            f"▾ {title}" in line or f"▸ {title}" in line
            for title in (
                "CALL STACK",
                "VARIABLES",
                "CONSOLE RESULTS",
                "BREAKPOINTS",
                "DEBUG CONSOLE",
            )
        ):
            break
        if "─────" in line:
            break
        left = line.find("▏")
        out.append(line[left + 1 : right] if 0 <= left < right else line[:right])
    return "\n".join(out)


def last_int(text: str, pattern: str) -> int:
    found = re.findall(pattern, text, re.IGNORECASE)
    if not found:
        raise AssertionError(f"未找到 {pattern!r}：\n{text}")
    return int(found[-1])


def run_cmd(tui: vt.RealCroftPty, cmd: str, *, settle: float = 0.35) -> None:
    send_text(tui, cmd)
    tui.send(ENTER, settle=settle)


def click_at(tui: vt.RealCroftPty, col: int, row: int, *, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col + 1};{row + 1}M\x1b[<0;{col + 1};{row + 1}m",
        settle=settle,
    )


def right_click_at(tui: vt.RealCroftPty, col: int, row: int, *, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<2;{col + 1};{row + 1}M\x1b[<2;{col + 1};{row + 1}m",
        settle=settle,
    )


def info_watch_output(tui: vt.RealCroftPty) -> str:
    """取最近一次 `/gdb info watch` 命令之后的底部控制台输出。"""
    lines = console_text(tui).splitlines()
    index = None
    for i, line in enumerate(lines):
        if "/gdb info watch" in line:
            index = i
    if index is None:
        return ""
    return "\n".join(lines[index + 1 :])


def find_watch_remove_x(tui: vt.RealCroftPty, needle: str) -> tuple[int, int]:
    """侧栏 WATCH 区含 `needle` 的行上的 ✕ 删除按钮坐标。"""
    for row in range(tui.rows):
        line = row_text(tui, row)
        if "▾ WATCH" in line or "▸ WATCH" in line:
            right = panel_right(tui, row)
            for r in range(row + 1, min(row + 10, tui.rows)):
                target = row_text(tui, r)[:right]
                if any(
                    f"▾ {title}" in target or f"▸ {title}" in target
                    for title in ("BREAKPOINTS", "CONSOLE RESULTS")
                ):
                    break
                if needle in target:
                    x = target.rfind("✕")
                    if x >= 0:
                        return x, r
            break
    raise AssertionError(f"WATCH 区找不到 {needle!r} 的删除按钮：\n{tui.screen_text()}")


def remove_watch_by_x(tui: vt.RealCroftPty, needle: str) -> None:
    x, y = find_watch_remove_x(tui, needle)
    click_at(tui, x, y, settle=0.45)
    wait_until(
        tui,
        lambda: needle not in watch_region(tui),
        f"点击 WATCH ✕ 后 {needle!r} 仍显示",
    )


def wait_info_watch_empty(tui: vt.RealCroftPty, label: str) -> None:
    run_cmd(tui, "/gdb info watch")

    def empty_seen() -> bool:
        out = info_watch_output(tui).strip()
        return bool(out) and out.splitlines()[-1] == "No watchpoints."

    wait_until(tui, empty_seen, f"{label}：info watch 仍显示 watchpoint")


def wait_info_watch_only(
    tui: vt.RealCroftPty, present: list[str], absent: list[str], label: str
) -> None:
    run_cmd(tui, "/gdb info watch")

    def matches() -> bool:
        out = info_watch_output(tui)
        if "Num" not in out:
            return False
        return all(
            re.search(rf"\b{re.escape(item)}\b", out) for item in present
        ) and all(
            re.search(rf"\b{re.escape(item)}\b", out) is None for item in absent
        )

    wait_until(tui, matches, f"{label}：info watch 输出不符合预期")


def open_command_palette_command(tui: vt.RealCroftPty, query: str, expected: str) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Type a command", "命令面板未打开")
    send_text(tui, query)
    wait_screen(tui, expected, f"命令面板未显示 {expected!r}")
    tui.send(ENTER, settle=0.35)


def console_cmd(tui: vt.RealCroftPty, cmd: str, *, settle: float = 0.35) -> None:
    """点击底部 DEBUG CONSOLE 输入行聚焦后执行控制台命令。"""
    field_row, _, _, left = console_layout(tui)
    click_at(tui, left + 10, field_row, settle=0.15)
    run_cmd(tui, cmd, settle=settle)


def select_config(tui: vt.RealCroftPty, config_name: str) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Type a command", "命令面板未打开")
    send_text(tui, "Select and Start Debugging")
    wait_screen(tui, "Debug: Select and Start Debugging", "命令面板未显示目标命令")
    tui.send(ENTER, settle=0.25)
    wait_screen(tui, "Debug Configuration", "未打开 Debug Configuration 选择器")
    wait_screen(tui, config_name, "配置选择器未列出目标配置")
    send_text(tui, config_name)
    tui.send(ENTER, settle=0.25)


def main() -> None:
    if shutil.which("gcc") is None or shutil.which("gdb") is None:
        print("SKIP: 缺少 gcc 或 gdb，跳过 GDB 控制台指令 PTY 测试")
        return
    env = {
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
        "LC_MESSAGES": "C.UTF-8",
    }
    with tempfile.TemporaryDirectory(prefix="croft-gdb-console-") as tmp:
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
                            "name": "GDB console probe",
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
            rows=44,
            env_overrides=env,
        )
        try:
            wait_screen(tui, "main.c", "croft 未就绪", timeout=10.0)
            tui.pump(0.3)
            select_config(tui, "GDB console probe")
            wait_screen(tui, "Paused (", "GDB launch 未暂停", timeout=15.0)
            wait_screen(tui, "main main.c:10", "未停在 main 第 10 行", timeout=8.0)
            tui.send(CTRL_SHIFT_D, settle=0.3)

            # 1) list：源码行输出到 DEBUG CONSOLE 输出区。
            run_cmd(tui, "list")
            wait_until(
                tui,
                lambda: "int x = 1;" in console_text(tui),
                "调试控制台 list 未输出源码行",
            )

            # 2) n（next 缩写）：main 第 10 行 -> 第 11 行。
            run_cmd(tui, "n")
            wait_screen(tui, "main main.c:11", "控制台输入 n 未单步到 main 第 11 行")

            # 3) break add：BREAKPOINTS 新增 main.c:5；delete <编号> 后移除。
            run_cmd(tui, "break add")
            wait_screen(tui, "● main.c:5", "break add 后 BREAKPOINTS 未显示 main.c:5")
            wait_until(
                tui,
                lambda: re.search(r"Breakpoint\s+\d+\s+at", console_text(tui))
                is not None,
                "break add 未输出断点位置",
            )
            bp_num = last_int(console_text(tui), r"Breakpoint\s+(\d+)\s+at")
            run_cmd(tui, f"delete {bp_num}")
            wait_screen(
                tui,
                "● main.c:5",
                "delete <编号> 后 BREAKPOINTS 仍显示 main.c:5",
                absent=True,
                timeout=6.0,
            )

            # 4) 再次 break add 并用 c 命中该断点（覆盖 continue 缩写与断点命中）。
            run_cmd(tui, "break add")
            wait_screen(tui, "● main.c:5", "第二次 break add 后 BREAKPOINTS 未显示")
            wait_until(
                tui,
                lambda: re.search(r"Breakpoint\s+\d+\s+at", console_text(tui))
                is not None,
                "第二次 break add 未输出断点位置",
            )
            bp_num = last_int(console_text(tui), r"Breakpoint\s+(\d+)\s+at")
            run_cmd(tui, "c")
            wait_screen(tui, "add main.c:5", "控制台输入 c 未命中控制台添加的断点")

            # 5) next 全称：add 第 5 行 -> 第 6 行。
            run_cmd(tui, "next")
            wait_screen(tui, "add main.c:6", "控制台输入 next 未单步到 add 第 6 行")

            # 6) finish：从 add 返回到 main 的调用行（第 11 行）。
            run_cmd(tui, "finish")
            wait_screen(tui, "main main.c:11", "控制台输入 finish 未返回 main 第 11 行")

            # 7) delete <编号> 删除断点，BREAKPOINTS 同步移除。
            run_cmd(tui, f"delete {bp_num}")
            wait_screen(
                tui,
                "● main.c:5",
                "delete <编号> 后 BREAKPOINTS 仍显示断点",
                absent=True,
                timeout=6.0,
            )

            # 8) step 全称：main 第 11 行 -> 第 12 行；s（step 缩写）单步到
            #    第 13 行，再 s 进入 add 第 5 行。
            run_cmd(tui, "step")
            wait_screen(tui, "main main.c:12", "控制台输入 step 未到 main 第 12 行")
            run_cmd(tui, "s")
            wait_screen(tui, "main main.c:13", "控制台输入 s 未到 main 第 13 行")
            run_cmd(tui, "s")
            wait_screen(tui, "add main.c:5", "控制台输入 s 未进入 add 第 5 行")

            # 9) finish 返回 main 第 13 行；n 缩写执行调用并到第 14 行。
            run_cmd(tui, "finish")
            wait_screen(tui, "main main.c:13", "第二次 finish 未返回 main 第 13 行")
            run_cmd(tui, "n")
            wait_screen(tui, "main main.c:14", "控制台输入 n 未到 main 第 14 行")

            # 10) watch x：WATCH 出现 x = 4；delete <编号> 后移除。
            run_cmd(tui, "watch x")
            wait_until(
                tui,
                lambda: "x = 4" in watch_region(tui),
                "控制台 watch x 后 WATCH 面板未显示 x = 4",
            )
            watch_num = last_int(console_text(tui), r"watchpoint\s+(\d+):\s*x")
            run_cmd(tui, f"delete {watch_num}")
            wait_until(
                tui,
                lambda: "x = 4" not in watch_region(tui),
                "delete 删除 watch x 后 WATCH 面板仍显示 x",
            )

            # 11) rwatch g：WATCH 出现 g = 5；delete <编号> 后移除。
            run_cmd(tui, "rwatch g")
            wait_until(
                tui,
                lambda: "g = 5" in watch_region(tui),
                "控制台 rwatch g 后 WATCH 面板未显示 g = 5",
            )
            watch_num = last_int(console_text(tui), r"watchpoint\s+(\d+):\s*g")
            run_cmd(tui, f"delete {watch_num}")
            wait_until(
                tui,
                lambda: "g = 5" not in watch_region(tui),
                "delete 删除 rwatch g 后 WATCH 面板仍显示 g",
            )

            # 12) awatch g：WATCH 出现 g = 5；delete <编号> 后移除。
            run_cmd(tui, "awatch g")
            wait_until(
                tui,
                lambda: "g = 5" in watch_region(tui),
                "控制台 awatch g 后 WATCH 面板未显示 g = 5",
            )
            watch_num = last_int(console_text(tui), r"watchpoint\s+(\d+):\s*g")
            run_cmd(tui, f"delete {watch_num}")
            wait_until(
                tui,
                lambda: "g = 5" not in watch_region(tui),
                "delete 删除 awatch g 后 WATCH 面板仍显示 g",
            )

            # 12b) 面板删除同步：watch x + awatch x 两个 GDB watchpoint 只占
            #      WATCH 一行；点击该行 ✕ 同时删除两个编号，info watch 为空。
            console_cmd(tui, "watch x")
            wait_until(
                tui,
                lambda: "x = 4" in watch_region(tui),
                "watch x 未显示到 WATCH",
            )
            console_cmd(tui, "awatch x")
            wait_until(
                tui,
                lambda: watch_region(tui).count("x = 4") == 1,
                "watch x + awatch x 在 WATCH 中应只有一行 x",
            )
            remove_watch_by_x(tui, "x = 4")
            wait_info_watch_empty(tui, "删除 watch+awatch 生成的 x 行")

            # 12c) `watch -l`：GDB 的 MI what 为 "-location x"，WATCH 应显示
            #      可求值的表达式 x；删除后 info watch 为空。
            console_cmd(tui, "watch -l x")
            wait_until(
                tui,
                lambda: "x = 4" in watch_region(tui)
                and "-location" not in watch_region(tui),
                "watch -l x 未以表达式 x 显示到 WATCH",
            )
            remove_watch_by_x(tui, "x = 4")
            wait_info_watch_empty(tui, "删除 watch -l x")

            # 12d) `wa` / `rw` / `aw` 缩写创建 watchpoint 同样同步与可删除。
            for short_cmd, value in (("wa x", "x = 4"), ("rw g", "g = 5"), ("aw g", "g = 5")):
                console_cmd(tui, short_cmd)
                wait_until(
                    tui,
                    lambda value=value: value in watch_region(tui),
                    f"{short_cmd} 未显示到 WATCH",
                )
                remove_watch_by_x(tui, value)
                wait_info_watch_empty(tui, f"删除 {short_cmd}")

            # 12e) 两个表达式删除其中一个只移除对应 watchpoint；再删另一个清空。
            console_cmd(tui, "watch x")
            wait_until(tui, lambda: "x = 4" in watch_region(tui), "watch x(12e) 未显示")
            console_cmd(tui, "watch g")
            wait_until(tui, lambda: "g = 5" in watch_region(tui), "watch g(12e) 未显示")
            remove_watch_by_x(tui, "x = 4")
            wait_until(
                tui,
                lambda: "x = 4" not in watch_region(tui)
                and "g = 5" in watch_region(tui),
                "删除 x 后 WATCH 应仅保留 g",
            )
            wait_info_watch_only(tui, ["g"], ["x"], "删除 x 后 info watch 应只保留 g")
            remove_watch_by_x(tui, "g = 5")
            wait_info_watch_empty(tui, "删除剩余的 g")

            # 12f) 右键菜单 Remove Expression 同样同步删除 GDB watchpoint。
            console_cmd(tui, "watch g")
            wait_until(tui, lambda: "g = 5" in watch_region(tui), "watch g(12f) 未显示")
            _, gy = find_watch_remove_x(tui, "g = 5")
            expr_col = row_text(tui, gy).find("g = 5")
            right_click_at(tui, expr_col + 1, gy)
            wait_screen(tui, "Remove Expression", "WATCH 行右键菜单缺少 Remove Expression")
            mc, mr = find_row(tui, "Remove Expression")
            click_at(tui, mc + 1, mr)
            wait_until(
                tui,
                lambda: "g = 5" not in watch_region(tui),
                "右键 Remove Expression 后 WATCH 仍显示 g",
            )
            wait_info_watch_empty(tui, "右键 Remove Expression 删除 watchpoint")

            # 12g) 右键 Edit Expression：替换表达式时同步删除旧控制台 watchpoint。
            console_cmd(tui, "watch x")
            wait_until(tui, lambda: "x = 4" in watch_region(tui), "watch x(12g) 未显示")
            _, xy = find_watch_remove_x(tui, "x = 4")
            expr_col = row_text(tui, xy).find("x = 4")
            right_click_at(tui, expr_col + 1, xy)
            wait_screen(tui, "Edit Expression", "WATCH 行右键菜单缺少 Edit Expression")
            mc, mr = find_row(tui, "Edit Expression")
            click_at(tui, mc + 1, mr)
            wait_until(
                tui,
                lambda: "Edit Watch Expression" in tui.screen_text(),
                "未打开 Edit Watch Expression 输入弹窗",
            )
            # 弹窗预填 x：退格清空后输入 g 并提交。
            tui.send(b"\x7f", settle=0.15)
            send_text(tui, "g")
            tui.send(ENTER, settle=0.5)
            wait_until(
                tui,
                lambda: "g = 5" in watch_region(tui)
                and "x = 4" not in watch_region(tui),
                "编辑 WATCH 表达式后应显示 g 且不再显示 x",
            )
            wait_info_watch_empty(tui, "Edit Expression 替换旧表达式")

            # 12h) 键盘 Delete 删除当前选中的 WATCH 行，同样同步 GDB。
            console_cmd(tui, "watch g")
            wait_until(tui, lambda: "g = 5" in watch_region(tui), "watch g(12h) 未显示")
            _, gy = find_watch_remove_x(tui, "g = 5")
            expr_col = row_text(tui, gy).find("g = 5")
            click_at(tui, expr_col + 1, gy, settle=0.4)
            tui.send(b"\x1b[3~", settle=0.5)
            wait_until(
                tui,
                lambda: "g = 5" not in watch_region(tui),
                "键盘 Delete 后 WATCH 仍显示 g",
            )
            wait_info_watch_empty(tui, "键盘 Delete 删除 WATCH 行")

            # 12i) 先在前端添加同名表达式再在控制台 watch：WATCH 不重复，删除
            #      该行仍同步删除 GDB watchpoint。
            open_command_palette_command(
                tui, "Add Watch Expression", "Debug: Add Watch Expression"
            )
            wait_until(
                tui,
                lambda: "Type a command" not in tui.screen_text(),
                "Debug: Add Watch Expression 后命令面板未关闭",
            )
            send_text(tui, "g")
            tui.send(ENTER, settle=0.5)
            wait_until(tui, lambda: "g = 5" in watch_region(tui), "前端添加 watch g 未显示")
            wait_info_watch_empty(tui, "仅前端添加 watch 表达式时 GDB 应无 watchpoint")
            console_cmd(tui, "watch g")
            wait_until(
                tui,
                lambda: watch_region(tui).count("g = 5") == 1,
                "控制台 watch 同名表达式后 WATCH 不应重复",
            )
            wait_info_watch_only(tui, ["g"], [], "控制台 watch 同名表达式后 info watch 应列出 g")
            remove_watch_by_x(tui, "g = 5")
            wait_info_watch_empty(tui, "删除同名表达式对应 watchpoint")

            # 12j) 命令面板 Debug: Remove All Watch Expressions 清空 WATCH 同时
            #      删除所有控制台创建、且前端仍关联的 GDB watchpoint。
            console_cmd(tui, "watch x")
            wait_until(tui, lambda: "x = 4" in watch_region(tui), "watch x(12j) 未显示")
            console_cmd(tui, "watch g")
            wait_until(tui, lambda: "g = 5" in watch_region(tui), "watch g(12j) 未显示")
            open_command_palette_command(
                tui,
                "Remove All Watch Expressions",
                "Debug: Remove All Watch Expressions",
            )
            wait_until(
                tui,
                lambda: "x = 4" not in watch_region(tui)
                and "g = 5" not in watch_region(tui),
                "Remove All Watch Expressions 后 WATCH 未清空",
            )
            wait_info_watch_empty(tui, "Remove All Watch Expressions")

            # 13) 无参数 delete 同时删除控制台新增的断点与 watchpoint，并同步
            #     BREAKPOINTS 与 WATCH。
            run_cmd(tui, "break add")
            wait_screen(tui, "● main.c:5", "无参数 delete 前 break add 未显示到 BREAKPOINTS")
            run_cmd(tui, "watch x")
            wait_until(
                tui,
                lambda: "x = 4" in watch_region(tui),
                "无参数 delete 前 watch x 未显示到 WATCH",
            )
            run_cmd(tui, "delete")
            wait_until(
                tui,
                lambda: "● main.c:5" not in tui.screen_text(),
                "无参数 delete 后 BREAKPOINTS 仍显示 main.c:5",
            )
            wait_until(
                tui,
                lambda: "x = 4" not in watch_region(tui),
                "无参数 delete 后 WATCH 仍显示 x",
            )

            # 14) continue 全称：程序运行到结束。
            run_cmd(tui, "continue")
            wait_screen(
                tui,
                "Debug session ended",
                "控制台输入 continue 后程序未运行结束",
                timeout=10.0,
            )
        finally:
            tui.send(b"\x03", settle=0.2)
            tui.pump(0.3)
            try:
                tui.wait_exit(timeout=3.0)
            except Exception:
                tui.proc.kill()
    print("GDB_CONSOLE_COMMANDS_PTY_OK")


if __name__ == "__main__":
    main()
