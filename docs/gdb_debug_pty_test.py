#!/usr/bin/env python3
"""真实 PTY 端到端测试：外部本机 GNU GDB（`type: "gdb"` / `"x86_64-gdb"`）调试。

前提：Linux 系统的 PATH 中有 `gcc` 与 `gdb`（支持本机 x86-64 调试且允许
ptrace）。脚本临时生成 C 程序与 `.croft/launch.json`，启动最新编译的 `croft`
二进制，分三个场景走真实用户路径（场景 C 需要 ARM 工具链，缺失时跳过）：

场景 A（本机 launch）：
1. 在编辑器里按 F9 设置两个源码断点：`add` 的 `return a + b;` 行与
   `main` 的 `x = add(x, i);` 调用行；
2. `Ctrl+Shift+P` 打开命令面板，执行 `Debug: Select and Start Debugging`，
   选择 `Local GDB launch`（`type: "gdb"`、`stopOnEntry: true`、带空格参数、
   环境变量与 `cwd`）；停在 `main`，CALL STACK 显示 `main main.c:...`；
   OUTPUT 的 Debug Console 通道显示 `[gdb] -break-insert ...` 等已发送命令；
3. F5 先命中 `main` 的调用行断点；F11 单步进入 `add`（停在 `add` 断点处），
   Locals 显示 `a = 1 : int`、`b = 0 : int`；
4. 在 Run and Debug 的调试控制台输入 `/gdb info registers` 输出寄存器列表；
   直接输入 GDB 指令 `p/x a`（结果 `= 0x1`）、`b main`、`clear main`，并验证
   易误判表达式 `b + 1`、`a + b` 仍求值为 `1`、`/gdb monitor reset` 交由真实
   GDB 执行并显示 `GDB command failed`、`/gdb shell true` 被拒绝并显示
   `command not allowed`；OUTPUT 的 Debug Console 通道显示 `[gdb] ...` 命令日志；
5. 展开 Registers 验证寄存器变量 `rip = 0x...`；Shift+F11 单步跳出回到
   `main`，再在调试控制台输入 `i != 0` 与 `i/2`，验证以命令同名/斜杠开头的
   表达式都求值为 `0` 而非被误判为 GDB 命令；
6. 程序退出前先输出一批 burst 行，再输出 summary 与最后一行
   `tail-marker`；从 BREAKPOINTS 列表的 `✕` 移除两个断点，F10 在 `main`
   内单步，F5 运行到程序退出，OUTPUT 的 Debug Console 显示程序 stdout
   （含 `argc=2`、`argv1=two words`、`env=1`、`cwd=cwd-marker-ok`、`done 4`
   与最后一行 `tail-marker`，验证退出前输出不丢）；
7. 在 `main` 的 `x = add(x, i);` 行用 Shift+F9 设置条件断点 `i == 2`，
   在 `counter = x;` 行用命令面板 `Debug: Add Hit Count Breakpoint` 设置
   命中次数 `2`（两者均显示 `◆`）；选择 `Local x86_64-gdb launch`
   （`type: "x86_64-gdb"`、`stopOnEntry` 未开启）启动：先在第 2 次命中
   `counter = x;`（Locals `i = 1`，证明第 1 次命中被跳过），F5 后停在
   条件断点 `x = add(x, i);`（Locals `i = 2`）；
8. 在该暂停会话中用命令面板 `Debug: Add Logpoint` 在 `return 0;` 行添加
   日志断点；外部 GDB 拒绝日志断点时返回带 `source` 的 `verified:false`
   报告，编辑器 gutter 该行显示未验证空心圆 `○`。随后 Shift+F5 停止并退出。
9. 选择 `Local GDB string args launch`（`"args": "one two three=xc"`），
   验证字符串形式的 args 按空格拆分成独立参数：停到 `main` 后在调试
   控制台求值 `argc` 为 `4`，`argv[1..3]` 分别为 `one`、`two`、`three=xc`。

场景 B（本机 attach、暂停与 pickProcess）：
1. 脚本启动一个调用 `prctl(PR_SET_PTRACER, PR_SET_PTRACER_ANY)` 循环调用
   `tick()` 的 C 目标进程；配置不带断点的 `Attach GDB pause`、带
   `"processId": "${command:pickProcess}"` 的 `gdb` 与 `arm-none-eabi-gdb`
   attach 配置，以及带目标 PID 与 `"breakpoints": ["target.c:tick"]` 的
   `gdb` attach 配置；
2. 选择 `Attach GDB pause` 附加后自动暂停；F5 继续运行循环中的目标，F6
   中断使其显示 `Paused (p...)`，Shift+F5 停止；
3. 选择 `Attach GDB pick process` 打开进程选择器（标题
   `Attach "..." to process`），Esc 关闭；
4. 选择 `Attach ARM GDB pick process` 被拒绝并提示 `pickProcess` 仅支持
   LLDB 或本机 GDB attach，不打开进程选择器；
5. 选择 `Attach GDB by PID` 真实附加到目标进程，自动暂停并显示
   `Attached: Attach GDB by PID`；F5 继续后命中配置断点停在 `tick`，
   CALL STACK 显示 `tick target.c:` / `main target.c:`，Locals 显示 `i = N : int`；
6. Shift+F5 停止（detach）调试，退出码为 0。

场景 C（ARM GDB 加载 ELF、设置 SP/PC 与附加控制）：
1. 若存在 `arm-none-eabi-gcc` 与 `arm-none-eabi-gdb`（可用环境变量 `ARM_GCC`
   与 `ARM_GDB` 指定路径，缺失时跳过本场景），编译带 Cortex-M3 向量表的最小
   ARM ELF，并启动本地最小 GDB RSP 服务器模拟 Cortex-M3 GDB Server；
2. `ARM load` 配置（`loadOnAttach` 默认开启、`stopAtEntry: true`）：真实
   `arm-none-eabi-gdb` 完成 `-target-download`、设置初始 SP 与入口 PC；断言
   RSP 服务器收到 ELF 段写入且与 ELF 文件数据一致、SP 写入初始向量表值、
   PC 写入 ELF 入口（保留 Thumb 位），且没有继续运行请求；Croft 显示
   `Paused` / `Reset_Handler` / `[load] ELF loaded, PC = ...`，OUTPUT 的
   Debug Console 通道显示 `[gdb] target remote`、`[gdb] load`、
   `[gdb] set $pc = ...`；
3. `ARM auto` 配置（`stopAtEntry: false`）：真实 GDB 在加载后自动发送继续
   请求（`vCont;c`/`c`），服务器延迟回停止以观察 Croft 进入 `Running` 状态，
   再停止回 `Paused`，随后 Shift+F5 detach；
4. `ARM no load` 配置（`loadOnAttach: false`、`stopAtEntry: true`）：真实 GDB
   只建立只读附加，断言服务器没有收到任何内存写入或寄存器（SP/PC）写入，
   仍停在初始位置；
5. 三段均通过 Shift+F5 停止（detach），最终退出码为 0。

不在本脚本内执行（环境缺少真实工具链/服务器时）：真实 ARM Cortex-M3 板卡与
J-Link GDB Server、`target` 远端 x86-64 gdbserver attach，以及远端 ARM 的
`-break-insert -h`/`sourceFileMap` 行为。它们由 `crates/croft-gdb-mi` 的模拟
测试与 `crates/croft-gdb-mi/tests/smoke.py` 覆盖；真实 ARM 硬件需要在具备
对应探针和 GDB Server 的机器上验证。
"""

from __future__ import annotations

import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

F5 = b"\x1b[15~"
F6 = b"\x1b[17~"
F9 = b"\x1b[20~"
F10 = b"\x1b[21~"
F11 = b"\x1b[23~"
SHIFT_F5 = b"\x1b[15;2~"
SHIFT_F9 = b"\x1b[20;2~"
SHIFT_F11 = b"\x1b[23;2~"
CTRL_SHIFT_P = b"\x1b[112;6u"
CTRL_SHIFT_D = b"\x1b[100;6u"
CTRL_SHIFT_U = b"\x1b[117;6u"
ENTER = b"\r"
ESC = b"\x1b"

SOURCE = """#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

volatile int counter = 0;

int add(int a, int b) {
    return a + b;
}

int main(int argc, char **argv) {
    const char *env = getenv("CROFT_GDB_TEST_ENV");
    char marker[64] = "missing";
    FILE *f = fopen("cwd_marker.txt", "r");
    if (f) {
        if (fgets(marker, sizeof(marker), f)) {
            char *nl = marker;
            while (*nl && *nl != '\\n') {
                ++nl;
            }
            *nl = '\\0';
        }
        fclose(f);
    }
    int x = 1;
    for (int i = 0; i < 3; ++i) {
        x = add(x, i);
        counter = x;
    }
    for (int j = 0; j < 5000; ++j) {
        printf("burst %03d 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz\\n", j);
    }
    printf("argc=%d argv1=%s argv2=%s argv3=%s env=%s cwd=%s done %d\\n",
           argc, argc > 1 ? argv[1] : "-", argc > 2 ? argv[2] : "-",
           argc > 3 ? argv[3] : "-", env ? env : "-", marker, counter);
    // 运行时拼出 marker，避免编辑器源码本身出现与 Debug Console 相同的字符串。
    printf("tail-%s\\n", "marker");
    return 0;
}
"""

TARGET_SOURCE = """#include <sys/prctl.h>
#include <unistd.h>

volatile int tick_count = 0;

__attribute__((noinline)) int tick(int i) {
    tick_count = i;
    return i + 1;
}

int main(void) {
    prctl(PR_SET_PTRACER, PR_SET_PTRACER_ANY, 0, 0, 0);
    for (int i = 0;; ++i) {
        tick(i);
        usleep(50000);
    }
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


def wait_screen_regex(
    tui: vt.RealCroftPty,
    pattern: re.Pattern[str],
    label: str,
    *,
    timeout: float = 8.0,
) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pattern.search(last):
            return last
    raise AssertionError(f"{label}：屏幕上未匹配 /{pattern.pattern}/\n{last}")


def click_needle(tui: vt.RealCroftPty, needle: str, *, settle: float = 0.25) -> None:
    screen = tui.screen_text()
    for row, line in enumerate(screen.splitlines(), start=1):
        col = line.find(needle)
        if col >= 0:
            x = col + 1
            tui.send(f"\x1b[<0;{x};{row}M\x1b[<0;{x};{row}m", settle=settle)
            return
    raise AssertionError(f"屏幕上找不到 {needle!r}:\n{screen}")


def click_editor(tui: vt.RealCroftPty) -> None:
    col = max(60, tui.cols * 3 // 4)
    row = max(8, tui.rows // 2)
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.2)


def goto_line(tui: vt.RealCroftPty, line: int) -> None:
    click_editor(tui)
    tui.send("gg", settle=0.2)
    for _ in range(line - 1):
        tui.send("j", settle=0.06)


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


def open_output_channel(tui: vt.RealCroftPty, channel: str) -> None:
    tui.send(CTRL_SHIFT_U, settle=0.25)
    wait_screen(tui, "OUTPUT", "未显示 OUTPUT 面板")
    open_command_palette(tui)
    send_text(tui, "Select Channel", per_char=0.008)
    wait_screen(tui, "Output: Select Channel", "命令面板未显示 Output: Select Channel")
    tui.send(ENTER, settle=0.3)
    wait_screen(tui, "Output Channels", "未打开 Output Channels 通道选择器")
    send_text(tui, channel, per_char=0.008)
    wait_screen(tui, channel, f"通道选择器未显示 {channel}")
    tui.send(ENTER, settle=0.35)
    wait_screen(tui, channel, f"OUTPUT 未切换到 {channel} 通道")


def remove_breakpoint(tui: vt.RealCroftPty, label: str) -> None:
    """点击 BREAKPOINTS 列表里目标行右侧的 `✕`。

    栈帧/变量树刷新时列表可能短暂重排或整个区段暂时消失；等目标行出现后
    点击，若未移除目标行，按最新屏幕位置重试。
    """
    needle = f"● {label}"
    last = ""
    clicked = False
    deadline = time.monotonic() + 6.0
    while time.monotonic() < deadline:
        tui.pump(0.1)
        screen = tui.screen_text()
        last = screen
        lines = screen.splitlines()
        start = next((i for i, line in enumerate(lines) if "BREAKPOINTS" in line), None)
        if start is None:
            continue
        hit = None
        for idx in range(start + 1, len(lines)):
            if needle not in lines[idx]:
                continue
            close = lines[idx].rfind("✕")
            assert close >= 0, f"断点行没有 ✕: {lines[idx]!r}"
            hit = (close + 1, idx + 1)
            break
        if hit is None:
            if clicked:
                return
            continue
        x, row = hit
        clicked = True
        tui.send(f"\x1b[<0;{x};{row}M\x1b[<0;{x};{row}m", settle=0.35)
        click_deadline = min(deadline, time.monotonic() + 1.2)
        gone_since = None
        while time.monotonic() < click_deadline:
            tui.pump(0.05)
            current = tui.screen_text().splitlines()
            last = "\n".join(current)
            start2 = next(
                (i for i, line in enumerate(current) if "BREAKPOINTS" in line), None
            )
            if start2 is None:
                # 断点列表清空后 BREAKPOINTS 区段整体隐藏；若区段持续消失
                # 一小段时间，视为目标行已移除。
                gone_since = gone_since or time.monotonic()
                if time.monotonic() - gone_since >= 0.5:
                    return
                continue
            gone_since = None
            if not any(needle in line for line in current[start2 + 1 :]):
                return
    if not clicked:
        raise AssertionError(f"BREAKPOINTS 中找不到 {label}:\n{last}")
    raise AssertionError(f"点击 ✕ 后 BREAKPOINTS 仍显示 {label}（等待超时）:\n{last}")


def watch_region_text(tui: vt.RealCroftPty) -> str:
    """侧栏 WATCH 区域文本（只取左侧面板，不含编辑器/底部面板）。"""
    lines = tui.screen_text().splitlines()
    out: list[str] = []
    in_watch = False
    for line in lines:
        if "WATCH" in line and ("▾" in line or "▸" in line):
            in_watch = True
            out.append(line.split("▕")[0])
            continue
        if not in_watch:
            continue
        if any(title in line for title in ("BREAKPOINTS", "CONSOLE RESULTS", "CALL STACK")):
            break
        if "▕" not in line:
            break
        out.append(line.split("▕")[0])
    return "\n".join(out)


def remove_watch_row(tui: vt.RealCroftPty, needle: str) -> None:
    """点击侧栏 WATCH 区域中含 `needle` 的行右侧 ✕，等待该行消失。"""
    deadline = time.monotonic() + 8.0
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        lines = last.splitlines()
        start = next(
            (i for i, line in enumerate(lines) if "WATCH" in line and ("▾" in line or "▸" in line)),
            None,
        )
        if start is None:
            continue
        hit = None
        for idx in range(start + 1, len(lines)):
            if "▕" not in lines[idx]:
                break
            left = lines[idx].split("▕")[0]
            if needle in left:
                close = left.rfind("✕")
                if close >= 0:
                    hit = (close + 1, idx + 1)
                break
        if hit is not None:
            x, row = hit
            tui.send(f"\x1b[<0;{x};{row}M\x1b[<0;{x};{row}m", settle=0.35)
        if needle not in watch_region_text(tui):
            # 行已消失（可能刚点击生效），再确认一次避免读到旧帧。
            tui.pump(0.15)
            if needle not in watch_region_text(tui):
                return
            continue
        if hit is not None:
            # 已点击但行仍在，等下一轮重试。
            continue
    raise AssertionError(f"点击 WATCH ✕ 后 {needle!r} 仍显示：\n{last}")


def wait_repl_value(
    tui: vt.RealCroftPty, echo: str, value: str, *, timeout: float = 6.0
) -> str:
    """等待底部调试控制台回显 `echo` 且紧随的下一行显示独立结果 `value`。"""
    result = re.compile(r"[=\s]*" + re.escape(value) + r"\s*")
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        lines = last.splitlines()
        for idx, line in enumerate(lines):
            col = line.find(echo)
            if col < 0:
                continue
            for nxt in lines[idx + 1 : idx + 3]:
                if col < len(nxt) and result.fullmatch(nxt[col:].rstrip()):
                    return last
                if col >= len(nxt) and result.fullmatch(nxt.strip()):
                    return last
    raise AssertionError(
        f"调试控制台未在 {echo!r} 后显示 {value!r}:\n{last}"
    )


def open_command_palette(tui: vt.RealCroftPty) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.25)
    wait_screen(tui, "Type a command", "Ctrl+Shift+P 未打开命令面板")


def run_palette_command(tui: vt.RealCroftPty, query: str, label: str) -> None:
    open_command_palette(tui)
    send_text(tui, query, per_char=0.008)
    wait_screen(tui, label, f"命令面板未显示 {label}")
    tui.send(ENTER, settle=0.3)


def wait_gutter_mark(
    tui: vt.RealCroftPty,
    source_text: str,
    mark: str,
    label: str,
    *,
    line_no: int | None = None,
    timeout: float = 6.0,
) -> str:
    """等待编辑器中出现 gutter 标记 mark。

    默认按 source_text 子串匹配；给定 line_no 时按 `mark 行号` 匹配，避免
    LSP inlay hints（如 `add(a: x, b: i)`）插入文本后子串失配。
    """
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        for line in last.splitlines():
            if line_no is not None:
                if re.search(rf"{re.escape(mark)}\s+{line_no}\b", line):
                    return last
            elif source_text in line and mark in line:
                return last
    raise AssertionError(
        f"{label}：未在含 {source_text!r}（行 {line_no}）的行看到 {mark!r}\n{last}"
    )


def set_conditional_breakpoint(
    tui: vt.RealCroftPty, line: int, condition: str
) -> None:
    goto_line(tui, line)
    wait_screen(tui, f"Ln {line},", "条件断点：光标未移到目标行")
    tui.send(SHIFT_F9, settle=0.3)
    wait_screen(
        tui,
        f"Add Conditional Breakpoint · line {line}",
        "条件断点：Shift+F9 未打开条件弹窗",
    )
    send_text(tui, condition, per_char=0.01)
    tui.send(ENTER, settle=0.3)


def set_hit_count_breakpoint(
    tui: vt.RealCroftPty, line: int, hits: int
) -> None:
    goto_line(tui, line)
    wait_screen(tui, f"Ln {line},", "命中次数：光标未移到目标行")
    run_palette_command(tui, "Add Hit Count Breakpoint", "Debug: Add Hit Count Breakpoint")
    wait_screen(
        tui,
        "Pause after how many hits?",
        "命中次数：未打开命中次数弹窗",
    )
    send_text(tui, str(hits), per_char=0.01)
    tui.send(ENTER, settle=0.3)


def add_logpoint(tui: vt.RealCroftPty, line: int, message: str) -> None:
    goto_line(tui, line)
    wait_screen(tui, f"Ln {line},", "日志断点：光标未移到目标行")
    run_palette_command(tui, "Add Logpoint", "Debug: Add Logpoint")
    wait_screen(tui, f"Add Logpoint · line {line}", "日志断点：未打开日志弹窗")
    send_text(tui, message, per_char=0.01)
    tui.send(ENTER, settle=0.3)
    wait_screen(
        tui,
        f"main.c:{line} log",
        "日志断点：BREAKPOINTS 未显示日志断点",
    )
    # 未绑定原因在窄状态栏中可能被截断成 “1 breakpoint…utable code on that line)”，
    # 等提示尾部而不是中间的完整文案。
    wait_screen(
        tui,
        "on that line",
        "日志断点：外部 GDB 拒绝后未显示未绑定提示",
    )


def quit_tui(tui: vt.RealCroftPty) -> int:
    click_editor(tui)
    return tui.quit_and_wait()


def wait_pty_ready(tui: vt.RealCroftPty, marker: str) -> None:
    tui.wait_ready("NORMAL", timeout=10.0)
    tui.wait_contains(marker, timeout=6.0)


def env_overrides() -> dict[str, str]:
    return {"LANG": "C.UTF-8", "LC_ALL": "C.UTF-8", "LC_MESSAGES": "C.UTF-8"}


def run_launch_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-gdb-pty-") as tmp_str:
        ws = Path(tmp_str)
        src = ws / "main.c"
        src.write_text(SOURCE)
        (ws / "cwd_marker.txt").write_text("cwd-marker-ok\n")
        (ws / "build").mkdir()
        subprocess.run(
            ["gcc", "-g", "-O0", "-no-pie", str(src), "-o", str(ws / "build/app")],
            check=True,
        )
        (ws / ".croft").mkdir()
        (ws / ".croft/launch.json").write_text(
            json.dumps(
                {
                    "version": "0.2.0",
                    "configurations": [
                        {
                            "name": "Local GDB launch",
                            "type": "gdb",
                            "request": "launch",
                            "program": "${workspaceFolder}/build/app",
                            "cwd": "${workspaceFolder}",
                            "args": ["two words"],
                            "env": {"CROFT_GDB_TEST_ENV": "1"},
                            "stopOnEntry": True,
                        },
                        {
                            "name": "Local x86_64-gdb launch",
                            "type": "x86_64-gdb",
                            "request": "launch",
                            "program": "${workspaceFolder}/build/app",
                            "cwd": "${workspaceFolder}",
                        },
                        {
                            "name": "Local GDB string args launch",
                            "type": "gdb",
                            "request": "launch",
                            "program": "${workspaceFolder}/build/app",
                            "cwd": "${workspaceFolder}",
                            "args": "one two three=xc",
                            "stopOnEntry": True,
                        },
                    ],
                },
                indent=2,
            )
        )
        bp_line = next(
            i
            for i, s in enumerate(SOURCE.splitlines(), 1)
            if "return a + b;" in s
        )
        call_line = next(
            i
            for i, s in enumerate(SOURCE.splitlines(), 1)
            if "x = add(x, i);" in s
        )
        hit_line = next(
            i
            for i, s in enumerate(SOURCE.splitlines(), 1)
            if s.strip() == "counter = x;"
        )
        return_line = next(
            i
            for i, s in enumerate(SOURCE.splitlines(), 1)
            if s.strip() == "return 0;"
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=src,
            zen=False,
            cols=160,
            rows=46,
            env_overrides=env_overrides(),
        )
        try:
            wait_pty_ready(tui, "main.c")

            # 1) F9 设置 add 内与 main 调用行两个源码断点。
            goto_line(tui, bp_line)
            wait_screen(tui, f"Ln {bp_line},", "本机 GDB：光标未移到 add 断点行")
            tui.send(F9, settle=0.3)
            wait_screen(
                tui,
                f"Breakpoint set at main.c:{bp_line}",
                "本机 GDB：F9 未设置 add 断点",
            )
            goto_line(tui, call_line)
            wait_screen(
                tui, f"Ln {call_line},", "本机 GDB：光标未移到 main 调用行"
            )
            tui.send(F9, settle=0.3)
            wait_screen(
                tui,
                f"Breakpoint set at main.c:{call_line}",
                "本机 GDB：F9 未设置调用行断点",
            )

            # 2) 启动 type=gdb launch，stopOnEntry 停在 main。
            select_config(tui, "Local GDB launch")
            wait_screen(tui, "Paused (", "本机 GDB：启动后未暂停", timeout=15.0)
            wait_screen(
                tui,
                "main main.c:",
                "本机 GDB：stopOnEntry 未停在 main（CALL STACK 无 main）",
            )
            screen = tui.screen_text()
            assert f"● main.c:{bp_line}" in screen, (
                f"本机 GDB：BREAKPOINTS 未显示 main.c:{bp_line}:\n{screen}"
            )
            assert f"● main.c:{call_line}" in screen, (
                f"本机 GDB：BREAKPOINTS 未显示 main.c:{call_line}:\n{screen}"
            )
            # F9 断点在启动时下发为 GDB 的断点 MI 命令，并记录到 OUTPUT 的
            # Debug Console 通道。
            open_output_channel(tui, "Debug Console")
            wait_screen(
                tui,
                "[gdb] -break-insert ",
                "本机 GDB：OUTPUT 未显示断点 GDB 命令",
                timeout=6.0,
            )
            click_editor(tui)

            # 3) F5 先命中 main 调用行断点；F11 单步进入 add（停在 add 断点），
            #    检查调用栈与局部变量。
            tui.send(F5, settle=0.4)
            wait_screen(
                tui,
                f"main main.c:{call_line}",
                "本机 GDB：继续后未命中 main 调用行断点",
                timeout=10.0,
            )
            tui.send(F11, settle=0.4)
            wait_screen(
                tui,
                "add main.c:",
                "本机 GDB：F11 未单步进入 add",
                timeout=10.0,
            )
            wait_screen(tui, "a = 1 : int", "本机 GDB：Locals 未显示 a", timeout=8.0)
            wait_screen(tui, "b = 0 : int", "本机 GDB：Locals 未显示 b", timeout=5.0)
            screen = tui.screen_text()
            assert "main main.c:" in screen, f"本机 GDB：调用栈缺少 main:\n{screen}"

            # 4) 调试控制台：/gdb 命令、直接输入 GDB 指令、表达式求值，
            #    并确认发送的 GDB 命令记录到 OUTPUT 的 Debug Console 通道。
            tui.send(CTRL_SHIFT_D, settle=0.25)
            send_text(tui, "/gdb info registers", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "fs_base",
                "本机 GDB：/gdb info registers 未输出寄存器",
                timeout=6.0,
            )
            send_text(tui, "p/x a", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "= 0x1",
                "本机 GDB：调试控制台直接输入 p/x a 未输出 GDB 求值结果",
                timeout=6.0,
            )
            send_text(tui, "b main", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "main.c, line",
                "本机 GDB：调试控制台直接输入 b main 未在 GDB 中设置断点",
                timeout=6.0,
            )
            send_text(tui, "clear main", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "Deleted breakpoint",
                "本机 GDB：调试控制台直接输入 clear main 未删除 GDB 断点",
                timeout=6.0,
            )
            send_text(tui, "b + 1", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(tui, "❯ b + 1", "本机 GDB：调试控制台未回显 b + 1")
            wait_repl_value(tui, "❯ b + 1", "1")
            send_text(tui, "a + b", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(tui, "❯ a + b", "本机 GDB：调试控制台未回显表达式")
            wait_repl_value(tui, "❯ a + b", "1")
            send_text(tui, "/gdb monitor reset", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "GDB command failed",
                "本机 GDB：/gdb 任意命令未交给真实 GDB 执行",
                timeout=6.0,
            )
            open_output_channel(tui, "Debug Console")
            wait_screen(
                tui,
                "[gdb] ",
                "本机 GDB：发送的 GDB 命令未写入 OUTPUT 的 Debug Console 通道",
                timeout=6.0,
            )
            wait_screen(
                tui,
                "[gdb] monitor reset",
                "本机 GDB：OUTPUT 未显示用户输入的 GDB 命令",
                timeout=6.0,
            )
            tui.send(CTRL_SHIFT_D, settle=0.3)
            send_text(tui, "/gdb shell true", per_char=0.008)
            tui.send(ENTER, settle=0.4)
            wait_screen(
                tui,
                "command not allowed",
                "本机 GDB：/gdb shell 命令未被拒绝",
                timeout=6.0,
            )

            # 5) 展开 Registers；F10 单步回到 main。
            if "▸ Registers" in tui.screen_text():
                click_needle(tui, "▸ Registers")
            wait_screen(
                tui,
                "rip = 0x",
                "本机 GDB：Registers 未显示 rip = 0x...",
                timeout=6.0,
            )
            click_needle(tui, "▾ Registers")
            wait_screen(tui, "▸ Registers", "本机 GDB：Registers 未折叠")
            tui.send(SHIFT_F11, settle=0.4)
            wait_screen(
                tui,
                "main main.c:",
                "本机 GDB：Shift+F11 未单步跳出回到 main",
                timeout=10.0,
            )

            # 5b) 在 main 帧验证以命令同名/斜杠开头的表达式不被误判为
            #     GDB 命令（i == 0）：`i != 0` 与 `i/2` 都应求值为 0。
            tui.send(CTRL_SHIFT_D, settle=0.25)
            for expr in ("i != 0", "i/2"):
                send_text(tui, expr, per_char=0.008)
                tui.send(ENTER, settle=0.4)
                wait_screen(tui, f"❯ {expr}", f"本机 GDB：调试控制台未回显 {expr}")
                wait_repl_value(tui, f"❯ {expr}", "0")

            # 6) 从 BREAKPOINTS 的 ✕ 移除两个断点，F10 单步并 F5 运行到退出。
            for line in (call_line, bp_line):
                # 以 BREAKPOINTS 列表实际移除为准；状态栏提示在窄窗口里会被截断。
                remove_breakpoint(tui, f"main.c:{line}")
                wait_screen(
                    tui,
                    f"● main.c:{line}",
                    f"本机 GDB：移除后 BREAKPOINTS 仍显示 main.c:{line}",
                    absent=True,
                    timeout=5.0,
                )
            click_editor(tui)
            tui.send(F10, settle=0.4)
            wait_screen(tui, "Paused (s", "本机 GDB：移除断点后 F10 单步未暂停", timeout=10.0)
            wait_screen(
                tui,
                "main main.c:",
                "本机 GDB：F10 单步后 CALL STACK 不在 main",
            )
            tui.send(F5, settle=0.4)
            wait_screen(tui, "Debug session ended", "本机 GDB：程序未运行结束", timeout=10.0)
            open_output_channel(tui, "Debug Console")
            wait_screen(tui, "argc=2", "本机 GDB：stdout 未显示 argc=2", timeout=6.0)
            wait_screen(
                tui, "argv1=two words", "本机 GDB：stdout 未原样传递 args", timeout=20.0
            )
            wait_screen(tui, "env=1", "本机 GDB：stdout 未显示 env=1", timeout=5.0)
            wait_screen(
                tui,
                "cwd=cwd-marker-ok",
                "本机 GDB：未在配置的 cwd 中启动程序",
                timeout=5.0,
            )
            wait_screen(tui, "done 4", "本机 GDB：stdout 未显示 done 4", timeout=5.0)
            wait_screen(
                tui,
                "tail-marker",
                "本机 GDB：程序退出前最后一行 stdout 丢失",
                timeout=5.0,
            )

            # 7) 条件断点（Shift+F9）与命中次数（命令面板），用 x86_64-gdb
            #    stopOnEntry=false 启动验证真实命中/跳过。
            set_conditional_breakpoint(tui, call_line, "i == 2")
            wait_gutter_mark(
                tui,
                "x = add(x, i);",
                "◆",
                "本机 GDB：条件断点未显示条件菱形",
                line_no=call_line,
            )
            set_hit_count_breakpoint(tui, hit_line, 2)
            wait_gutter_mark(
                tui,
                "counter = x;",
                "◆",
                "本机 GDB：命中次数断点未显示条件菱形",
                line_no=hit_line,
            )
            screen = tui.screen_text()
            assert f"● main.c:{call_line}" in screen, (
                f"本机 GDB：BREAKPOINTS 未显示条件断点行:\n{screen}"
            )
            assert f"● main.c:{hit_line}" in screen, (
                f"本机 GDB：BREAKPOINTS 未显示命中次数断点行:\n{screen}"
            )
            select_config(tui, "Local x86_64-gdb launch")
            wait_screen(
                tui,
                f"main main.c:{hit_line}",
                "本机 GDB：命中次数断点未在第 2 次命中时停在 counter = x;",
                timeout=15.0,
            )
            wait_screen(
                tui,
                "i = 1 : int",
                "本机 GDB：命中次数断点未跳过第 1 次命中（期望 i = 1）",
                timeout=8.0,
            )
            tui.send(F5, settle=0.4)
            wait_screen(
                tui,
                f"main main.c:{call_line}",
                "本机 GDB：条件断点 i == 2 未在 i=2 时命中",
                timeout=10.0,
            )
            wait_screen(
                tui,
                "i = 2 : int",
                "本机 GDB：条件断点命中时 Locals 未显示 i = 2",
                timeout=8.0,
            )

            # 8) 日志断点会被 GDB 后端拒绝；带 source 的 verified:false 报告
            #    应让编辑器 gutter 显示未验证空心圆，而非日志断点菱形。
            add_logpoint(tui, return_line, "gdb-logpoint")
            wait_gutter_mark(
                tui,
                "return 0;",
                "○",
                "本机 GDB：GDB 拒绝的日志断点未显示未验证空心圆",
                line_no=return_line,
            )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "本机 GDB：Shift+F5 未停止调试",
                timeout=8.0,
            )

            # 9) 字符串 args 按空格拆分为独立参数：`args: "one two three=xc"`
            #    应传成 argc=4，argv[1..3] 分别是 one / two / three=xc。
            select_config(tui, "Local GDB string args launch")
            wait_screen(
                tui,
                "Paused (",
                "本机 GDB：字符串 args 配置启动后未暂停",
                timeout=15.0,
            )
            wait_screen(
                tui,
                "main main.c:",
                "本机 GDB：字符串 args 配置 stopOnEntry 未停在 main",
                timeout=8.0,
            )
            tui.send(CTRL_SHIFT_D, settle=0.25)
            for expr, expected in (
                ("p argc", "= 4"),
                ("p argv[1]", '"one"'),
                ("p argv[2]", '"two"'),
                ("p argv[3]", '"three=xc"'),
            ):
                send_text(tui, expr, per_char=0.008)
                tui.send(ENTER, settle=0.4)
                wait_screen(tui, f"❯ {expr}", f"本机 GDB：调试控制台未回显 {expr}")
                wait_screen(
                    tui,
                    expected,
                    f"本机 GDB：字符串 args 未拆分传递给程序（{expr} 未得到 {expected}）",
                    timeout=6.0,
                )
            click_editor(tui)
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "本机 GDB：字符串 args 会话 Shift+F5 未停止调试",
                timeout=8.0,
            )
            rc = quit_tui(tui)
            assert rc == 0, f"本机 GDB：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
    print(
        "PASS GDB PTY 场景 A：launch/stopOnEntry/args/env/cwd/退出前突发输出/"
        "断点/F10/F11/Shift+F11/求值/易误判表达式/寄存器/直接输入 GDB 指令/"
        "危险命令拒绝/OUTPUT 命令日志/移除断点/条件断点/命中次数/x86_64-gdb/"
        "未验证日志断点/Shift+F5/字符串 args 按空格拆分"
    )


def run_attach_scenario() -> None:
    with tempfile.TemporaryDirectory(prefix="croft-gdb-attach-") as tmp_str:
        ws = Path(tmp_str)
        src = ws / "target.c"
        src.write_text(TARGET_SOURCE)
        (ws / "build").mkdir()
        subprocess.run(
            ["gcc", "-g", "-O0", "-no-pie", str(src), "-o", str(ws / "build/target")],
            check=True,
        )
        target = subprocess.Popen([str(ws / "build/target")])
        try:
            time.sleep(0.3)
            (ws / ".croft").mkdir()
            (ws / ".croft/launch.json").write_text(
                json.dumps(
                    {
                        "version": "0.2.0",
                        "configurations": [
                            {
                                "name": "Attach GDB pause",
                                "type": "gdb",
                                "request": "attach",
                                "processId": target.pid,
                                "program": "${workspaceFolder}/build/target",
                            },
                            {
                                "name": "Attach GDB pick process",
                                "type": "gdb",
                                "request": "attach",
                                "processId": "${command:pickProcess}",
                                "program": "${workspaceFolder}/build/target",
                            },
                            {
                                "name": "Attach ARM GDB pick process",
                                "type": "arm-none-eabi-gdb",
                                "request": "attach",
                                "processId": "${command:pickProcess}",
                                "program": "${workspaceFolder}/build/target",
                            },
                            {
                                "name": "Attach GDB by PID",
                                "type": "gdb",
                                "request": "attach",
                                "processId": target.pid,
                                "program": "${workspaceFolder}/build/target",
                                "breakpoints": ["target.c:tick"],
                            },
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
                cols=160,
                rows=46,
                env_overrides=env_overrides(),
            )
            try:
                wait_pty_ready(tui, "target.c")

                # 0) 无断点 attach；F5 继续循环中的目标，F6 中断暂停。
                select_config(tui, "Attach GDB pause")
                wait_screen(
                    tui,
                    "Attached: Attach GDB pause",
                    "GDB attach：无断点配置未显示已附加状态",
                    timeout=15.0,
                )
                wait_screen(tui, "Paused", "GDB attach：附加后未暂停", timeout=10.0)
                tui.send(F5, settle=0.4)
                tui.pump(0.6)
                tui.send(F6, settle=0.4)
                wait_screen(
                    tui,
                    "Paused (p",
                    "GDB attach：F6 未让运行中的目标暂停",
                    timeout=10.0,
                )
                tui.send(SHIFT_F5, settle=0.4)
                wait_screen(
                    tui,
                    "Debug session stopped",
                    "GDB attach：F6 暂停后 Shift+F5 未停止调试",
                    timeout=8.0,
                )

                # 1) gdb attach 的 pickProcess 打开进程选择器，Esc 关闭。
                select_config(tui, "Attach GDB pick process")
                wait_screen(
                    tui,
                    'Attach "Attach GDB pick process" to process',
                    "GDB attach：pickProcess 未打开进程选择器",
                )
                tui.send(ESC, settle=0.3)
                wait_screen(
                    tui,
                    'Attach "Attach GDB pick process" to process',
                    "GDB attach：Esc 未关闭进程选择器",
                    absent=True,
                    timeout=5.0,
                )

                # 2) ARM GDB 的 pickProcess 被拒绝，不打开选择器。
                select_config(tui, "Attach ARM GDB pick process")
                wait_screen(
                    tui,
                    "supported for LLDB or native GDB attach only",
                    "GDB attach：ARM GDB pickProcess 未被拒绝",
                    timeout=6.0,
                )
                wait_screen(
                    tui,
                    'Attach "Attach ARM GDB pick process" to process',
                    "GDB attach：ARM GDB pickProcess 不应打开进程选择器",
                    absent=True,
                    timeout=3.0,
                )

                # 3) 真实 PID attach；configurationDone 后自动暂停。
                select_config(tui, "Attach GDB by PID")
                wait_screen(
                    tui,
                    "Attached: Attach GDB by PID",
                    "GDB attach：未显示已附加状态",
                    timeout=15.0,
                )
                wait_screen(tui, "Paused", "GDB attach：附加后未暂停", timeout=10.0)
                wait_screen(
                    tui,
                    "● target.c:",
                    "GDB attach：launch.json 配置的函数断点未进入 BREAKPOINTS",
                    timeout=5.0,
                )

                # 4) F5 继续命中配置断点 tick，检查调用栈和局部变量。
                tui.send(F5, settle=0.4)
                wait_screen(
                    tui,
                    "tick target.c:",
                    "GDB attach：继续后未命中 tick 断点",
                    timeout=10.0,
                )
                wait_screen(
                    tui,
                    "main target.c:",
                    "GDB attach：命中后调用栈缺少 main",
                    timeout=5.0,
                )
                wait_screen_regex(
                    tui,
                    re.compile(r"i = \d+ : int"),
                    "GDB attach：Locals 未显示参数 i",
                )

                # 5) Shift+F5 停止（detach）并退出。
                tui.send(SHIFT_F5, settle=0.4)
                wait_screen(
                    tui,
                    "Debug session stopped",
                    "GDB attach：Shift+F5 未停止调试",
                    timeout=8.0,
                )
                rc = quit_tui(tui)
                assert rc == 0, f"GDB attach：croft 退出码应为 0，实际 {rc}"
            finally:
                tui.close()
        finally:
            target.terminate()
            try:
                target.wait(timeout=3)
            except subprocess.TimeoutExpired:
                target.kill()
                target.wait()
    print(
        "PASS GDB PTY 场景 B：无断点 attach+F5+F6 暂停/pickProcess 选择器/"
        "ARM pickProcess 拒绝/PID attach/配置断点命中/Locals/Shift+F5"
    )


ARM_START_SOURCE = """.syntax unified
.thumb
.section .isr_vector, "a", %progbits
.word _estack
.word Reset_Handler
.section .text
.thumb_func
.global Reset_Handler
Reset_Handler:
    b main
.thumb_func
.global main
main:
    b main
"""

ARM_LINK_SCRIPT = """ENTRY(Reset_Handler)
MEMORY { RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 0x10000 }
SECTIONS {
  .text : { KEEP(*(.isr_vector)) *(.text*) *(.rodata*) } > RAM
  .data : { *(.data*) } > RAM
  .bss : { *(.bss*) *(COMMON) } > RAM
  _estack = ORIGIN(RAM) + LENGTH(RAM);
}
"""


def read_arm_elf(path: Path) -> tuple[int, int, list[tuple[int, bytes]]]:
    """解析 ELF32 LE ARM：返回入口、向量表初始 SP 与 PT_LOAD 段（加载地址、数据）。"""
    data = path.read_bytes()
    assert data[:4] == b"\x7fELF" and data[4] == 1 and data[5] == 1
    entry = struct.unpack_from("<I", data, 24)[0]
    phoff = struct.unpack_from("<I", data, 28)[0]
    phentsize = struct.unpack_from("<H", data, 42)[0]
    phnum = struct.unpack_from("<H", data, 44)[0]
    segments: list[tuple[int, bytes]] = []
    vector: tuple[int, bytes] | None = None
    for i in range(phnum):
        off = phoff + i * phentsize
        p_type, p_offset, p_vaddr, p_paddr, p_filesz, _memsz, _flags, _align = (
            struct.unpack_from("<IIIIIIII", data, off)
        )
        if p_type != 1:
            continue
        payload = data[p_offset : p_offset + p_filesz]
        segments.append((p_paddr, payload))
        key = min(p_vaddr, p_paddr)
        if vector is None or key < vector[0]:
            vector = (key, payload)
    assert segments and vector is not None and len(vector[1]) >= 8
    initial_sp, reset = struct.unpack_from("<II", vector[1], 0)
    assert reset & 1 and (reset & ~1) == (entry & ~1), (
        f"向量表 reset={reset:#x} 与入口 {entry:#x} 不匹配"
    )
    assert initial_sp != 0 and initial_sp % 4 == 0, f"非法初始 SP {initial_sp:#x}"
    return entry, initial_sp, segments


class ArmRspServer:
    """供真实 arm-none-eabi-gdb 使用的最小 GDB RSP 服务器（Cortex-M3 模拟）。

    采用 GDB 默认 ARM 寄存器布局（r0-r12/sp/lr/pc 为 0..15，xpsr 在 25），
    支持内存读写（m/M/X）、寄存器读写（g/G/p/P）、CPU 内存映射读取
    （0xe000ed00 返回 Cortex-M3 CPUID）及停止/线程查询；记录内存写入与
    寄存器写入供测试断言。
    """

    RAM_BASE = 0x20000000
    RAM_LEN = 0x80000

    def __init__(self, *, resume_delay: float = 0.0) -> None:
        self.lock = threading.Lock()
        self.resume_delay = resume_delay
        self.ram = bytearray(self.RAM_LEN)
        self.regs = [0] * 16
        self.xpsr = 0x01000000  # Thumb T 位
        self.mem_writes: list[tuple[int, int]] = []
        self.reg_writes: list[tuple[int, int]] = []
        self.resume_count = 0
        self.pkts: list[str] = []
        self.sock = socket.socket()
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(1)
        self.endpoint = "127.0.0.1:%d" % self.sock.getsockname()[1]
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass

    def reset(self, *, pc: int = 0, sp: int = 0x20080000) -> None:
        """在两次调试会话之间重置被调目标的内存、寄存器与事务记录。"""
        with self.lock:
            self.ram[:] = bytes(self.RAM_LEN)
            self.regs = [0] * 16
            self.regs[13] = sp
            self.regs[15] = pc
            self.xpsr = 0x01000000
            self.mem_writes.clear()
            self.reg_writes.clear()
            self.resume_count = 0
            self.pkts.clear()

    def snapshot_regs(self) -> list[int]:
        with self.lock:
            return list(self.regs)

    def snapshot_mem_writes(self) -> list[tuple[int, int]]:
        with self.lock:
            return list(self.mem_writes)

    def snapshot_reg_writes(self) -> list[tuple[int, int]]:
        with self.lock:
            return list(self.reg_writes)

    def snapshot_resume_count(self) -> int:
        with self.lock:
            return self.resume_count

    def snapshot_pkts(self) -> list[str]:
        with self.lock:
            return list(self.pkts)

    def ram_bytes(self, addr: int, n: int) -> bytes:
        off = addr - self.RAM_BASE
        with self.lock:
            if off < 0 or off + n > len(self.ram):
                return b""
            return bytes(self.ram[off : off + n])

    def _read_mem(self, addr: int, n: int) -> bytes:
        if addr == 0xE000ED00:
            cpuid = struct.pack("<I", 0x412FC230)
            return (cpuid + bytes(max(0, n - 4)))[:n]
        off = addr - self.RAM_BASE
        with self.lock:
            if 0 <= off and off + n <= len(self.ram):
                return bytes(self.ram[off : off + n])
        # 其它地址（如 0 / 外设）返回零，保证 GDB 的辅助读取不报错。
        return bytes(n)

    def _write_mem(self, addr: int, data: bytes) -> None:
        off = addr - self.RAM_BASE
        with self.lock:
            self.mem_writes.append((addr, len(data)))
            if 0 <= off and off + len(data) <= len(self.ram):
                self.ram[off : off + len(data)] = data

    def _regs_g(self) -> bytes:
        with self.lock:
            core = b"".join(struct.pack("<I", r) for r in self.regs)
            fpa = bytes(8 * 12)
            fps = bytes(4)
            xpsr = struct.pack("<I", self.xpsr)
            return core + fpa + fps + xpsr

    def _set_reg(self, idx: int, raw: int) -> None:
        with self.lock:
            self.reg_writes.append((idx, raw))
            if idx < 16:
                # Cortex-M 硬件 PC 读回 bit0 为 0（Thumb 位在 xPSR.T）。
                self.regs[idx] = raw & ~1 if idx == 15 else raw
            elif idx == 25:
                self.xpsr = raw

    def _reply(self, raw: bytes) -> bytes:
        q = raw.decode("latin1")
        if q.startswith("qSupported"):
            return b"PacketSize=1000;swbreak+;hwbreak+;vContSupported+"
        if q == "vCont?":
            return b"vCont;c;s"
        if q == "vMustReplyEmpty":
            return b""
        if q in ("Hg0", "Hg1", "Hc-1", "Hc0"):
            return b"OK"
        if q == "qTStatus":
            return b""
        if q == "?":
            return b"S05"
        if q == "qfThreadInfo":
            return b"m1"
        if q == "qsThreadInfo":
            return b"l"
        if q == "qC":
            return b"QC1"
        if q == "qAttached":
            return b"1"
        if q == "qOffsets":
            return b"Text=0;Data=0;Bss=0"
        if q.startswith("qSymbol"):
            return b"OK"
        if q.startswith(("qXfer", "qThreadExtraInfo")):
            return b""
        if q.startswith("qRcmd"):
            return b"OK"
        if q == "g":
            return self._regs_g().hex().encode()
        if q.startswith("p"):
            try:
                idx = int(q[1:], 16)
            except ValueError:
                return b"E01"
            with self.lock:
                if idx < 16:
                    return struct.pack("<I", self.regs[idx]).hex().encode()
                if idx == 25:
                    return struct.pack("<I", self.xpsr).hex().encode()
                if 16 <= idx < 24:
                    return (b"00" * 12)
                if idx == 24:
                    return b"00000000"
            return b"E01"
        if q.startswith("P"):
            try:
                eq = q.index("=")
                idx = int(q[1:eq], 16)
                val = int.from_bytes(bytes.fromhex(q[eq + 1 :]), "little")
            except ValueError:
                return b"E01"
            self._set_reg(idx, val)
            return b"OK"
        if q.startswith("G"):
            try:
                data = bytes.fromhex(q[1:])
                for i in range(16):
                    self._set_reg(i, struct.unpack_from("<I", data, i * 4)[0])
                if len(data) >= 168:
                    self._set_reg(25, struct.unpack_from("<I", data, 164)[0])
            except (ValueError, struct.error):
                return b"E01"
            return b"OK"
        if q.startswith("m"):
            try:
                addr_s, len_s = q[1:].split(",")
                return self._read_mem(int(addr_s, 16), int(len_s, 16)).hex().encode()
            except ValueError:
                return b"E01"
        if q.startswith("M"):
            try:
                head, hexdata = q[1:].split(":", 1)
                addr_s, _len_s = head.split(",")
                self._write_mem(int(addr_s, 16), bytes.fromhex(hexdata))
            except ValueError:
                return b"E01"
            return b"OK"
        if q.startswith("X"):
            try:
                head, binary = raw[1:].split(b":", 1)
                addr_s, _len_s = head.split(b",")
                out = bytearray()
                i = 0
                while i < len(binary):
                    b = binary[i]
                    if b == 0x7D:
                        i += 1
                        b = binary[i] ^ 0x20
                    out.append(b)
                    i += 1
                self._write_mem(int(addr_s, 16), bytes(out))
            except (ValueError, IndexError):
                return b"E01"
            return b"OK"
        if q.startswith(("vCont;c", "vCont;C")) or q == "c":
            with self.lock:
                self.resume_count += 1
                delay = self.resume_delay
            # 非零延迟让真实 GDB/客户端在服务器回停止前保持运行状态，
            # 便于测试断言 Croft 进入 Running，而不仅是收到继续请求。
            if delay > 0:
                time.sleep(delay)
            return b"S05"
        if q.startswith("vCont;") or q == "s":
            return b"S05"
        if q.startswith(("Z", "z", "T", "D")):
            return b"OK"
        if q in ("k",) or q.startswith("vKill"):
            return b""
        return b""

    def _send(self, conn: socket.socket, payload: bytes) -> None:
        conn.sendall(b"$" + payload + b"#" + f"{sum(payload) % 256:02x}".encode())

    def _serve(self) -> None:
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            with conn:
                f = conn.makefile("rb")
                while True:
                    b = f.read(1)
                    if not b:
                        break
                    if b in (b"+", b"-"):
                        continue
                    if b == b"\x03":
                        self._send(conn, b"S02")
                        continue
                    if b != b"$":
                        continue
                    payload = bytearray()
                    while True:
                        ch = f.read(1)
                        if not ch or ch == b"#":
                            break
                        payload.extend(ch)
                    csum = f.read(2)
                    if len(csum) < 2 or int(csum, 16) != sum(payload) % 256:
                        conn.sendall(b"-")
                        continue
                    conn.sendall(b"+")
                    with self.lock:
                        self.pkts.append(payload.decode("latin1")[:100])
                    self._send(conn, self._reply(bytes(payload)))


def run_arm_load_scenario() -> None:
    arm_gcc = os.environ.get("ARM_GCC") or shutil.which("arm-none-eabi-gcc")
    arm_gdb = os.environ.get("ARM_GDB") or shutil.which("arm-none-eabi-gdb")
    if not arm_gcc or not arm_gdb:
        print(
            "SKIP GDB PTY 场景 C：未找到 arm-none-eabi-gcc 或 arm-none-eabi-gdb"
            "（可设置 ARM_GCC/ARM_GDB 指定路径）"
        )
        return
    with tempfile.TemporaryDirectory(prefix="croft-gdb-arm-") as tmp_str:
        ws = Path(tmp_str)
        (ws / "build").mkdir()
        (ws / "start.s").write_text(ARM_START_SOURCE)
        (ws / "link.ld").write_text(ARM_LINK_SCRIPT)
        (ws / "watch_var.c").write_text("volatile int phy_need_reset = 0;\n")
        placeholder = ws / "placeholder.c"
        placeholder.write_text("int placeholder = 1;\n")
        elf = ws / "build/app.elf"
        subprocess.run(
            [
                arm_gcc,
                "-mcpu=cortex-m3",
                "-mthumb",
                "-O0",
                "-g",
                "-nostdlib",
                "-T",
                str(ws / "link.ld"),
                str(ws / "start.s"),
                str(ws / "watch_var.c"),
                "-o",
                str(elf),
            ],
            check=True,
        )
        entry, initial_sp, segments = read_arm_elf(elf)
        server = ArmRspServer(resume_delay=4.0)
        configs = lambda endpoint: [
            {
                "name": "ARM load",
                "type": "arm-none-eabi-gdb",
                "request": "attach",
                "program": "${workspaceFolder}/build/app.elf",
                "target": endpoint,
                "gdbPath": arm_gdb,
                "loadOnAttach": True,
                "stopAtEntry": True,
            },
            {
                "name": "ARM auto",
                "type": "arm-none-eabi-gdb",
                "request": "attach",
                "program": "${workspaceFolder}/build/app.elf",
                "target": endpoint,
                "gdbPath": arm_gdb,
                "stopAtEntry": False,
            },
            {
                "name": "ARM no load",
                "type": "arm-none-eabi-gdb",
                "request": "attach",
                "program": "${workspaceFolder}/build/app.elf",
                "target": endpoint,
                "gdbPath": arm_gdb,
                "loadOnAttach": False,
                "stopAtEntry": True,
            },
        ]
        (ws / ".croft").mkdir()
        (ws / ".croft/launch.json").write_text(
            json.dumps(
                {"version": "0.2.0", "configurations": configs(server.endpoint)},
                indent=2,
            )
        )
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=placeholder,
            zen=False,
            cols=160,
            rows=46,
            env_overrides=env_overrides(),
        )
        try:
            wait_pty_ready(tui, "placeholder.c")

            # 1) 默认 loadOnAttach=true + stopAtEntry=true：加载 ELF 并停在入口。
            server.reset()
            select_config(tui, "ARM load")
            wait_screen(
                tui,
                "Paused (",
                "ARM GDB：加载 ELF 后未停在入口",
                timeout=20.0,
            )
            wait_screen(
                tui,
                "Reset_Handler start.s:",
                "ARM GDB：暂停调用栈未显示入口 Reset_Handler",
                timeout=10.0,
            )
            wait_screen(
                tui,
                "[load] ELF loaded, PC = ",
                "ARM GDB：调试控制台未显示 ELF 加载与入口日志",
                timeout=8.0,
            )
            open_output_channel(tui, "Debug Console")
            wait_screen(
                tui,
                "[gdb] set $pc = ",
                "ARM GDB：OUTPUT 未显示设置入口 PC 的 GDB 命令",
                timeout=6.0,
            )
            wait_screen(
                tui,
                "[gdb] load",
                "ARM GDB：OUTPUT 未显示 load 命令",
                timeout=6.0,
            )
            wait_screen(
                tui,
                "[gdb] target remote ",
                "ARM GDB：OUTPUT 未显示 target remote 连接命令",
                timeout=6.0,
            )
            click_editor(tui)
            regs = server.snapshot_regs()
            assert regs[13] == initial_sp, (
                f"ARM GDB：SP 应为初始向量表值 {initial_sp:#x}，实际 {regs[13]:#x}"
            )
            assert (regs[15] & ~1) == (entry & ~1), (
                f"ARM GDB：PC 应为 ELF 入口 {entry:#x}，实际 {regs[15]:#x}"
            )
            writes = server.snapshot_reg_writes()
            assert any(idx == 13 and val == initial_sp for idx, val in writes), (
                f"ARM GDB：未通过 GDB 写入初始 SP {initial_sp:#x}；寄存器写入={writes}"
            )
            assert any(
                idx == 15 and (val & ~1) == (entry & ~1) for idx, val in writes
            ), f"ARM GDB：未通过 GDB 写入入口 PC {entry:#x}；寄存器写入={writes}"
            for addr, payload in segments:
                loaded = server.ram_bytes(addr, len(payload))
                assert loaded == payload, (
                    f"ARM GDB：ELF 段未加载到目标 RAM {addr:#x}："
                    f"期望 {payload.hex()} 实际 {loaded.hex()}"
                )
            assert server.snapshot_resume_count() == 0, (
                "ARM GDB：stopAtEntry=true 下不应发送继续运行请求"
            )

            # 真实 arm-none-eabi-gdb 的控制台 watch / awatch / watch -l：
            # 创建后同步显示到 WATCH（`-location` 前缀不进入表达式），从
            # WATCH 面板点击 ✕ 删除后 GDB 侧 `info watch` 为空。
            tui.send(CTRL_SHIFT_D, settle=0.3)
            for cmd in (
                "awatch phy_need_reset",
                "watch -l phy_need_reset",
                "watch phy_need_reset",
            ):
                send_text(tui, cmd, per_char=0.006)
                tui.send(ENTER, settle=0.5)
                expected = "phy_need_reset = 0"
                wait_screen(
                    tui,
                    expected,
                    f"ARM GDB：{cmd} 未在 WATCH 显示 {expected}",
                    timeout=10.0,
                )
                assert "-location" not in watch_region_text(tui), (
                    f"ARM GDB：{cmd} 的 WATCH 行不应带 -location 前缀：\n"
                    f"{watch_region_text(tui)}"
                )
                remove_watch_row(tui, "phy_need_reset")
                send_text(tui, "/gdb info watch", per_char=0.006)
                tui.send(ENTER, settle=0.5)
                wait_screen(
                    tui,
                    "No watchpoints.",
                    f"ARM GDB：删除 {cmd} 的 WATCH 行后 info watch 仍显示 watchpoint",
                    timeout=10.0,
                )

            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "ARM GDB：Shift+F5 未停止调试",
                timeout=8.0,
            )
            time.sleep(0.2)

            # 2) stopAtEntry=false：加载后真实 GDB 自动继续，Croft 先进入
            #    Running，再收到服务器延迟后的停止事件回到 Paused。
            click_editor(tui)
            server.reset()
            select_config(tui, "ARM auto")
            wait_screen(
                tui,
                " Running ",
                "ARM GDB：stopAtEntry=false 未进入运行状态",
                timeout=20.0,
            )
            # Running 由 DAP 的 configurationDone 响应驱动，真实 GDB 发往
            # GDB Server 的继续包可能稍晚到达，轮询等待。
            resume_deadline = time.monotonic() + 5.0
            while (
                time.monotonic() < resume_deadline
                and server.snapshot_resume_count() < 1
            ):
                tui.pump(0.05)
            assert server.snapshot_resume_count() >= 1, (
                "ARM GDB：stopAtEntry=false 下真实 GDB 未发送继续运行请求"
            )
            assert any(
                pkt.startswith(("vCont;c", "vCont;C")) or pkt == "c"
                for pkt in server.snapshot_pkts()
            ), f"ARM GDB：未记录到 RSP 继续包：{server.snapshot_pkts()!r}"
            writes = server.snapshot_reg_writes()
            assert any(idx == 13 and val == initial_sp for idx, val in writes), (
                f"ARM GDB：自动继续前未写入初始 SP {initial_sp:#x}；寄存器写入={writes}"
            )
            assert any(
                idx == 15 and (val & ~1) == (entry & ~1) for idx, val in writes
            ), f"ARM GDB：自动继续前未写入入口 PC {entry:#x}；寄存器写入={writes}"
            for addr, payload in segments:
                loaded = server.ram_bytes(addr, len(payload))
                assert loaded == payload, (
                    f"ARM GDB：自动继续前 ELF 段未加载到目标 RAM {addr:#x}："
                    f"期望 {payload.hex()} 实际 {loaded.hex()}"
                )
            wait_screen(
                tui,
                "Paused (",
                "ARM GDB：自动继续后未回到暂停状态",
                timeout=12.0,
            )
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "ARM GDB：自动继续后 Shift+F5 未停止调试",
                timeout=8.0,
            )
            time.sleep(0.2)

            # 3) loadOnAttach=false：只读附加，不下载 ELF、不写 SP/PC。
            click_editor(tui)
            server.reset(pc=entry & ~1, sp=0x2007FF00)
            select_config(tui, "ARM no load")
            wait_screen(
                tui,
                "Paused (",
                "ARM GDB：loadOnAttach=false 未停在附加位置",
                timeout=20.0,
            )
            wait_screen(
                tui,
                "Reset_Handler start.s:",
                "ARM GDB：只读附加调用栈未显示初始 PC 对应符号",
                timeout=10.0,
            )
            assert server.snapshot_mem_writes() == [], (
                "ARM GDB：loadOnAttach=false 不应写入目标内存："
                f"{server.snapshot_mem_writes()!r}"
            )
            assert server.snapshot_reg_writes() == [], (
                "ARM GDB：loadOnAttach=false 不应写入 SP/PC："
                f"{server.snapshot_reg_writes()!r}"
            )
            assert server.snapshot_resume_count() == 0, (
                "ARM GDB：loadOnAttach=false 且 stopAtEntry=true 不应继续运行"
            )
            regs = server.snapshot_regs()
            assert regs[13] == 0x2007FF00 and (regs[15] & ~1) == (entry & ~1), (
                f"ARM GDB：loadOnAttach=false 改变了初始寄存器："
                f"SP={regs[13]:#x} PC={regs[15]:#x}"
            )
            tui.send(SHIFT_F5, settle=0.4)
            wait_screen(
                tui,
                "Debug session stopped",
                "ARM GDB：只读附加 Shift+F5 未停止调试",
                timeout=8.0,
            )
            rc = quit_tui(tui)
            assert rc == 0, f"ARM GDB：croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()
    print(
        "PASS GDB PTY 场景 C：ARM GDB load ELF 到 RAM/设置初始 SP+入口 PC/"
        "OUTPUT 显示 target remote/load/set $pc/stopAtEntry 停入口/"
        "stopAtEntry=false 自动继续并 Running/loadOnAttach=false 只读附加/"
        "控制台 awatch/watch -l/watch 同步 WATCH 且删除后 info watch 为空/Shift+F5"
    )


def main() -> None:
    missing = [tool for tool in ("gcc", "gdb") if shutil.which(tool) is None]
    if missing:
        sys.exit("缺少真实 PTY GDB 测试所需工具: " + ", ".join(missing))
    run_launch_scenario()
    run_attach_scenario()
    run_arm_load_scenario()
    print("GDB_DEBUG_PTY_OK")


if __name__ == "__main__":
    main()
