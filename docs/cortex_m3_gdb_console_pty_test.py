#!/usr/bin/env python3
"""真实 PTY 端到端测试：Cortex-M3 调试控制台的 GDB 语法支持。

启动最新构建的 `croft` 二进制，连接本地模拟 RSP Server，在真实终端里
通过 Run and Debug 侧栏与底部 DEBUG CONSOLE 的真实用户路径验证：

1. 无前缀视图命令 `regs` / `help` 仍弹出 Cortex-M3 卡片，卡片说明包含 GDB 语法；
2. GDB 表达式命令：`p/x`、类型转换、字符/二进制字面量、值历史 `$1`/`$2`、
   寄存器别名、符号地址、内存/寄存器写、普通表达式不被误判；
3. 查看命令：`info registers|locals|args|frame|line|symbol|address|variables|
   functions|sources|target|threads|breakpoints|watchpoints`；
4. 源码与反汇编：`list`（行号/文件/函数/翻页/越界）、`x/i`、`disassemble`、
   `disas START, END`、旧 `disasm` 别名；
5. 栈与运行控制：`bt`/`frame`/`up`/`down`、`si`/`s`/`n`/`ni`/`finish`（含临时
   断点跳过函数调用）、最外层 `finish` 的明确报错；
6. 断点互操作：编辑器 F9 断点在控制台 `info breakpoints` 可见、控制台 `delete`
   移除编辑器断点；`break`/`hbreak`/`clear`/`condition`/`ignore`/`delete`、
   `*地址` 与函数名断点，RSP 报文与 BREAKPOINTS 同步；
7. watchpoint：`watch`/`rwatch`/`awatch`/`watch -l`、`info watch`、按编号与
   无参数 `delete`，WATCH 面板同一表达式只一行；暂停与运行中通过 WATCH 行
   ✕ 删除时分别立即/在下次停机同步发送 RSP `z` 报文；
8. 全部控制台输出可在 OUTPUT 面板的 Debug Console 通道查看，逃逸到本机
   shell/脚本解释器的命令被拒绝；
9. `memoryRegions` 将 RAM 标记为 executable 时，控制台 `watch` 与 DAP
   `Break When Value Changes` 仍能设置 watchpoint，而 `set` 写可执行 RAM
   依旧被拒绝；
10. compound 多会话的 `Debugging compound ...` 摘要在成员触发 `Continued`
    事件（控制台 `continue`）后仍保留，旧暂停文案仍会被清除。

用法（先构建最新二进制；默认 feature 已包含 cortex-m3-debug）：
    cargo build --locked --bin croft
    python3 docs/cortex_m3_gdb_console_pty_test.py
"""

from __future__ import annotations

import json
import os
import re
import struct
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cortex_m3_debug_pty_test as m3  # noqa: E402
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_D = m3.CTRL_SHIFT_D
ENTER = m3.ENTER
ESC = m3.ESC
F9 = m3.F9
SHIFT_F5 = m3.SHIFT_F5


class MockServer(m3.MockRspServer):
    """在基础模拟服务器上补上 `bx lr` 返回与运行到临时断点的行为。"""

    def _advance(self, pc: int) -> int:
        if m3.FLASH_BASE <= pc < m3.FLASH_BASE + m3.FLASH_LEN - 4:
            first = struct.unpack_from("<H", self.flash, pc - m3.FLASH_BASE)[0]
            if first == 0x4770:  # bx lr
                return self.lr & ~1
        return super()._advance(pc)


def wait_until(tui: vt.RealCroftPty, pred, label: str, *, timeout: float = 8.0):
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred():
            return last
    raise AssertionError(f"{label}\n{last}")


def submit(tui: vt.RealCroftPty, cmd: str, *, settle: float = 0.45) -> None:
    m3.send_text(tui, cmd, per_char=0.004)
    tui.send(ENTER, settle=settle)


def _log_content(line: str) -> str:
    """取屏幕某行右侧底部面板日志区的内容。"""
    return line.split("▕", 1)[1] if "▕" in line else line


def section_opt(out: str, cmd: str) -> str | None:
    """取屏幕文本中最近一次 `❯ cmd` 之后的输出区内容。"""
    lines = out.splitlines()
    marker = "❯ " + cmd
    start = None
    for i, line in enumerate(lines):
        if _log_content(line).rstrip().endswith(marker):
            start = i
    if start is None:
        return None
    body: list[str] = []
    for line in lines[start + 1 :]:
        content = _log_content(line)
        if "❯ " in content:
            break
        body.append(content)
    return "\n".join(body)


def console_section(out: str, cmd: str) -> str:
    sec = section_opt(out, cmd)
    if sec is None:
        raise AssertionError(f"屏幕中找不到命令 {cmd!r} 的回显：\n{out}")
    return sec


def submit_expect(
    tui: vt.RealCroftPty,
    cmd: str,
    *needles: str,
    settle: float = 0.45,
    absent: tuple[str, ...] = (),
) -> str:
    """提交命令并等待当前 DEBUG CONSOLE 输出满足断言。"""
    submit(tui, cmd, settle=settle)

    def matched() -> bool:
        sec = section_opt(tui.screen_text(), cmd)
        if sec is None:
            return False
        return all(n in sec for n in needles) and not any(n in sec for n in absent)

    wait_until(
        tui,
        matched,
        f"命令 {cmd!r} 输出缺少/多余预期内容：{needles} absent={absent}",
    )
    return console_section(tui.screen_text(), cmd)


def maximize_console(tui: vt.RealCroftPty) -> str:
    m3.open_output_channel(tui, "Debug Console")
    m3.maximize_bottom_panel(tui)
    tui.pump(0.45)
    return tui.screen_text()


def last_bp_num(tui: vt.RealCroftPty) -> int:
    found = re.findall(r"Breakpoint (\d+) at", tui.screen_text())
    if not found:
        raise AssertionError(f"找不到刚创建的断点编号：\n{tui.screen_text()}")
    return int(found[-1])


def watch_num_in(section: str, expr: str = "counter") -> int:
    found = re.search(
        rf"Hardware (?:read |access )?watchpoint (\d+): {re.escape(expr)}", section
    )
    if not found:
        raise AssertionError(f"找不到刚创建的 watchpoint 编号：{section!r}")
    return int(found.group(1))


def watch_region_text(tui: vt.RealCroftPty) -> str | None:
    screen = tui.screen_text()
    if "▾ WATCH" not in screen and "▸ WATCH" in screen:
        m3.click_needle(tui, "▸ WATCH")
        tui.pump(0.35)
        screen = tui.screen_text()
    # 只取侧栏那一列（`▕` 之前），并在 WATCH 后的下一个侧栏区段前停止；
    # 同时跳过不含分栏边界的顶部工具栏/底部状态栏行，避免把右侧 DEBUG
    # CONSOLE 输出或状态栏里的 `Stopped watching ...` 误当成 WATCH 内容。
    lines = screen.splitlines()
    start = None
    for i, line in enumerate(lines):
        if "▾ WATCH" in line.split("▕", 1)[0]:
            start = i
            break
    if start is None:
        return None
    out: list[str] = []
    for line in lines[start + 1 :]:
        if "▕" not in line:
            break
        left = line.split("▕", 1)[0]
        if any(
            f"{arrow} {title}" in left
            for arrow in ("▾", "▸")
            for title in ("BREAKPOINTS", "CONSOLE RESULTS")
        ):
            break
        if "─────" in left:
            break
        out.append(left)
    return "\n".join(out)


def click_watch_remove(tui: vt.RealCroftPty, needle: str) -> None:
    """点击侧栏 WATCH 区中包含 needle 的那一行右侧 ✕ 按钮。"""
    for row, line in enumerate(tui.screen_text().splitlines(), start=1):
        if needle not in line:
            continue
        left = line.split("▕", 1)[0]
        if "WATCH" in left or "Add Expression" in left:
            continue
        x = left.rfind("✕")
        if x >= 0:
            tui.send(f"\x1b[<0;{x + 1};{row}M\x1b[<0;{x + 1};{row}m", settle=0.45)
            return
    raise AssertionError(f"WATCH 区找不到 {needle!r} 的 ✕ 删除按钮：\n{tui.screen_text()}")


def step_and_wait(tui: vt.RealCroftPty, server: MockServer, cmd: str) -> None:
    """提交运行控制命令并等待服务器收到新的 s/c 报文及前端停机处理。"""
    start = len(server.snapshot())
    submit(tui, cmd, settle=0.15)
    deadline = time.monotonic() + 6.0
    while time.monotonic() < deadline:
        tui.pump(0.05)
        new_items = server.snapshot()[start:]
        if any(q in ("s", "c") for q in new_items):
            break
    else:
        raise AssertionError(
            f"{cmd!r} 未发送 s/c 报文；transcript={server.snapshot()[start:]}"
        )
    # 等待 adapter 收到停止响应、发送 regs 并把 stopped 事件渲染到界面。
    end = time.monotonic() + 0.35
    while time.monotonic() < end:
        tui.pump(0.05)


@contextmanager
def session(
    server: MockServer, *, rows: int = 190, cols: int = 180, exec_ram: bool = False
):
    with tempfile.TemporaryDirectory(prefix="croft-m3-gdb-console-") as tmp:
        ws = m3.make_workspace(Path(tmp), server.endpoint)
        launch = ws / ".croft" / "launch.json"
        cfg = json.loads(launch.read_text())
        cfg["configurations"][0]["allowRegisterWrite"] = True
        cfg["configurations"][0]["allowMemoryWrite"] = True
        if exec_ram:
            for region in cfg["configurations"][0]["memoryRegions"]:
                if region.get("kind") == "ram":
                    region["executable"] = True
        launch.write_text(json.dumps(cfg, indent=2))
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=cols,
            rows=rows,
            env_overrides={
                "LANG": "C.UTF-8",
                "LC_ALL": "C.UTF-8",
                "LC_MESSAGES": "C.UTF-8",
            },
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            m3.select_m3_config(tui)
            m3.wait_screen(tui, "CALL STACK", "attach 后未显示调用栈", timeout=10.0)
            m3.wait_screen(tui, "Paused (e", "初始停机未显示 Paused (entry)")
            # 焦点在 Run and Debug 侧栏时输入直接送往底部 DEBUG CONSOLE。
            tui.send(CTRL_SHIFT_D, settle=0.25)
            yield tui, ws
            tui.send(SHIFT_F5, settle=0.4)
            m3.wait_screen(tui, "Debug session stopped", "Shift+F5 未停止调试会话")
            server.wait_for("D", timeout=5.0)
            rc = m3.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server.close()


def run_expressions_and_memory() -> None:
    """无前缀视图卡片、GDB 表达式/转换/值历史、x 与 set 写。"""
    server = MockServer()
    with session(server) as (tui, _):
        # 无前缀视图命令仍直接弹出 Cortex-M3 卡片。
        submit(tui, "regs")
        m3.wait_screen(tui, "Cortex-M3  regs", "regs 未打开卡片")
        m3.wait_screen(tui, "M3 | regs", "regs 卡片缺少内容")
        tui.send(ESC, settle=0.3)
        m3.wait_screen(tui, "M3 | regs", "Esc 未关闭 regs 卡片", absent=True)
        submit(tui, "help")
        m3.wait_screen(tui, "Cortex-M3  help", "help 未打开卡片")
        m3.wait_screen(tui, "mem ADDRESS|REG", "help 卡片缺少无前缀命令说明")
        m3.wait_screen(tui, "GDB commands:", "help 卡片缺少 GDB 语法说明")
        m3.wait_screen(tui, "watch EXPR", "help 卡片缺少 watch 命令说明")
        tui.send(ESC, settle=0.3)
        m3.wait_screen(tui, "M3 | help", "Esc 未关闭 help 卡片", absent=True)

        submit_expect(tui, "help break", "Set a breakpoint: break LOCATION")
        submit_expect(tui, "p/x $pc", "$1 = 0x8000000")
        submit_expect(tui, "p/x *(int*)0x08000000", "$2 = 0x9000b081")
        submit_expect(tui, "p/x $1 + 1", "$3 = 0x8000001")
        submit_expect(tui, "p/x $2 + 1", "$4 = 0x9000b082")
        submit_expect(tui, "p (char)0x41", "$5 = 65 'A'")
        submit_expect(tui, "p '\\n'", "$6 = 10")
        submit_expect(tui, "p 0b1010", "$7 = 10")
        submit_expect(tui, "p/d (signed char)0xff", "$8 = -1")
        submit_expect(tui, "p/x (unsigned short)0x1234", "$9 = 0x1234")
        submit_expect(tui, "p/x &counter", "$10 = 0x8020048")
        submit_expect(tui, "p/x inc", "$11 = 0x8000000")
        submit_expect(tui, "/gdb p 'A'", "$12 = 65")
        # print 的其它格式分支（值 11 或 0x08000000）。
        submit_expect(tui, "p/o 11", "= 013")
        submit_expect(tui, "p/t 5", "= 101")
        submit_expect(tui, "p/u 0xffffffff", "= 4294967295")
        submit_expect(tui, "p/a 0x08000000", "= 0x8000000 <inc>")
        submit_expect(tui, "p/i 0x08000000", "= 0x8000000 <inc>")
        submit_expect(tui, "p/c 65", "= 65 'A'")
        submit_expect(tui, "p/f 0x3f800000", "= 1")

        submit_expect(
            tui,
            "x/4wx 0x20001000",
            "0x20001000: 0x0000000b 0x00000000 0x00000000 0x00000000",
        )
        submit_expect(
            tui,
            "x/8xb 0x20001000",
            "0x20001000: 0x0b 0x00 0x00 0x00 0x00 0x00 0x00 0x00",
        )
        submit_expect(tui, "x/2dw 0x20001000", "0x20001000: 11 0")
        submit_expect(tui, "x/1ow 0x20001000", "0x20001000: 013")
        submit_expect(tui, "x/1tw 0x20001000", "0x20001000: 1011")
        submit_expect(tui, "x/1aw 0x20001000", "0x20001000: 0xb")
        submit_expect(tui, "x/2hx 0x20001000", "0x20001000: 0x000b 0x0000")
        submit_expect(tui, "x/1gx 0x20001000", "0x20001000: 0x000000000000000b")
        submit_expect(tui, "x/1cb 0x20001000", "0x20001000: 0x0b")
        submit_expect(
            tui,
            "x 0x20001000",
            "0x20001000: 0x0000000b 0x00000000 0x00000000 0x00000000",
        )
        submit_expect(
            tui,
            "x 0x20001000 4",
            "0x20001000: 0x0b 0x00 0x00 0x00",
        )
        # 无格式 `x + 1` 按 GDB 地址表达式 `+ 1` 解释，不再被旧兼容分支
        # 误拆成“地址 `+` + 字节数 1”；`x + 0x20001000` 的地址是 0x20001000。
        submit_expect(tui, "x + 1", "memory denied 0x1")
        submit_expect(
            tui,
            "x + 0x20001000",
            "0x20001000: 0x0000000b 0x00000000 0x00000000 0x00000000",
        )
        submit_expect(
            tui,
            "x/4i $pc",
            "=> 0x8000000 <inc>:  sub sp, sp, 0x4",
            "0x8000006 <inc+0x6>:  adds r1, r0, 0x1",
        )

        submit(tui, "set {int}0x20000000 = 0x00414243")
        submit_expect(tui, "x/s 0x20000000", '0x20000000: "CBA"')
        submit_expect(tui, "p/s (char*)0x20000000", '= "CBA"')
        # 两个相邻 C 字符串：`x/2s` 按 NUL 结尾递增地址输出两个字符串。
        submit(tui, "set {int}0x20000004 = 0x00004241")
        submit_expect(
            tui,
            "x/2s 0x20000000",
            '0x20000000: "CBA"',
            '0x20000004: "AB"',
        )
        submit(tui, "set {int}0x20000008 = 0x3f800000")
        submit_expect(tui, "x/1fw 0x20000008", "0x20000008: 1")
        submit(tui, "set {int}0x20000000 = 0x11223344")
        submit_expect(tui, "x/1wx 0x20000000", "0x20000000: 0x11223344")
        submit(tui, "set *(int*)0x20000004 = 0x55667788")
        submit_expect(tui, "x/1wx 0x20000004", "0x20000004: 0x55667788")
        submit(tui, "set {unsigned char}0x20000000 = 0xab")
        submit_expect(tui, "x/4xb 0x20000000", "0x20000000: 0xab 0x33 0x22 0x11")
        submit(tui, "set $r0 = 0x12")
        info_r0 = submit_expect(tui, "info registers r0", "0x00000012")
        assert re.search(r"r0\s+0x00000012", info_r0), info_r0
        submit(tui, "set pagination off")
        # 普通表达式不被误判成 GDB 命令，仍按 Croft 表达式求值。
        # 单字母 `x` 无参数时仍是变量表达式；与 `p x` 等价（结果按 Croft
        # 调试控制台的十六进制格式显示）。
        submit_expect(tui, "counter + 1", "0x00000008")
        submit_expect(tui, "counter", "0x00000007")
        submit_expect(tui, "x", "0x0000000b")
        submit_expect(tui, "/gdb help", "Cortex-M3 GDB console:")

        out = maximize_console(tui)
        for needle in [
            "Set a breakpoint: break LOCATION",
            "$1 = 0x8000000",
            "$2 = 0x9000b081",
            "$3 = 0x8000001",
            "$4 = 0x9000b082",
            "$5 = 65 'A'",
            "$6 = 10",
            "$7 = 10",
            "$8 = -1",
            "$9 = 0x1234",
            "$10 = 0x8020048",
            "$11 = 0x8000000",
            "$12 = 65",
            '0x20000000: "CBA"',
            "0x20000004: 0x55667788",
            "0x20000000: 0xab 0x33 0x22 0x11",
            "Cortex-M3 GDB console:",
        ]:
            assert needle in out, f"Debug Console 输出缺少 {needle!r}:\n{out}"
    print("PASS Cortex-M3 GDB PTY 表达式/转换/值历史/x/set 与 Debug Console 通道")


def run_info_commands() -> None:
    """GDB `info` 系列、help 主题与逃逸命令拒绝。"""
    server = MockServer()
    with session(server) as (tui, _):
        submit_expect(tui, "help break", "Set a breakpoint: break LOCATION")
        submit_expect(tui, "help watch", "Watch memory: watch [-l] EXPR")
        submit_expect(tui, "/gdb help", "Cortex-M3 GDB console:")
        submit_expect(
            tui,
            "info registers r0 pc",
            "0x00000000",
            "0x08000000",
            "<inc>",
        )
        submit_expect(
            tui,
            "info registers",
            "xpsr",
            "0x01000000",
            "msp",
            "psp",
            "pc",
        )
        submit_expect(tui, "info locals", "x = 11")
        submit_expect(tui, "info args", "x = 11")
        submit_expect(
            tui,
            "info frame",
            "Stack level 0, frame at 0x08000000:",
            "pc = 0x08000000 in inc",
            "source line 2 of",
        )
        submit_expect(
            tui,
            "info line",
            "Line 2 of",
            "0x08000000 <inc>",
        )
        submit_expect(
            tui,
            "info line 3",
            "Line 3 of",
            "0x08000004 <inc>",
        )
        submit_expect(
            tui,
            "info line fw.c:3",
            "Line 3 of",
            "0x08000004 <inc>",
        )
        submit_expect(tui, "info line inc", "Line 2 of", "0x08000000 <inc>")
        submit_expect(
            tui,
            "info line *0x08000004",
            "Line 3 of",
            "0x08000004 <inc>",
        )
        submit_expect(
            tui,
            "info all",
            "xpsr",
            "Thread 1 (Cortex-M3)",
            "No breakpoints or watchpoints.",
            "No watchpoints.",
        )
        submit_expect(tui, "info symbol 0x08000000", "inc in section .text")
        submit_expect(tui, "info symbol 0x08000002", "inc + 2 in section .text")
        submit_expect(tui, "info symbol &counter", "counter in section .data")
        submit_expect(
            tui,
            "info address counter",
            'Symbol "counter" is at address 0x08020048.',
        )
        submit_expect(
            tui,
            "info address inc",
            'Symbol "inc" is a function at address 0x08000000.',
        )
        submit_expect(tui, "info variables", "unsigned int counter;")
        sec = submit_expect(tui, "info functions start", "0x08000018  start")
        assert "inc" not in sec, f"info functions start 不应列出 inc：{sec!r}"
        submit_expect(tui, "info functions", "inc", "start")
        submit_expect(tui, "info sources", "fw.c")
        submit_expect(
            tui,
            "info target",
            "Symbol file:",
            "Entry point: 0x08000019",
            "Memory regions:",
        )
        submit_expect(tui, "info threads", "* 1    Thread 1 (Cortex-M3)")
        submit_expect(tui, "-exec info threads", "Thread 1 (Cortex-M3)")
        submit_expect(tui, "info breakpoints", "No breakpoints or watchpoints.")
        submit_expect(tui, "info watch", "No watchpoints.")
        submit_expect(tui, "monitor version", "monitor is disabled")
        submit_expect(tui, "set args foo", "unsupported setting")
        # `cd` 不得修改整个 Croft 进程的工作目录；`cd /tmp` 也不能被 `/` 误判成表达式。
        cwd_before = os.readlink(f"/proc/{tui.proc.pid}/cwd")
        submit_expect(
            tui,
            "cd /tmp",
            "command not supported in Cortex-M3 attach session: cd",
        )
        submit_expect(
            tui,
            "pwd",
            "command not supported in Cortex-M3 attach session: pwd",
        )
        cwd_after = os.readlink(f"/proc/{tui.proc.pid}/cwd")
        assert cwd_after == cwd_before, (
            f"cd 不应修改 Croft 进程工作目录：{cwd_before!r} -> {cwd_after!r}"
        )
        submit_expect(tui, "shell ls", "command not allowed")
        submit_expect(tui, "!ls", "command not allowed")
        submit_expect(tui, "python 1+1", "command not allowed")

        out = maximize_console(tui)
        for needle in [
            "xpsr",
            "x = 11",
            "Stack level 0, frame at 0x08000000:",
            "Line 2 of",
            "Line 3 of",
            "inc in section .text",
            "inc + 2 in section .text",
            "counter in section .data",
            'Symbol "counter" is at address 0x08020048.',
            'Symbol "inc" is a function at address 0x08000000.',
            "unsigned int counter;",
            "0x08000018  start",
            "Thread 1 (Cortex-M3)",
            "No breakpoints or watchpoints.",
            "No watchpoints.",
            "command not allowed",
        ]:
            assert needle in out, f"Debug Console 输出缺少 {needle!r}:\n{out}"
    print("PASS Cortex-M3 GDB PTY info 系列命令、help 主题与逃逸命令拒绝")


def run_source_list_and_disassemble() -> None:
    """`list` 各定位分支、内存反汇编与 `disassemble` 范围。"""
    server = MockServer()
    with session(server) as (tui, _):
        for cmd in ["list", "list 3", "list -", "list fw.c:3", "list inc"]:
            submit_expect(
                tui,
                cmd,
                ">   2",
                "counter = x + 1;",
            )
        submit_expect(tui, "list 99", "Line 99 is out of range; file has 8 lines.")
        submit_expect(tui, "list +", "Line 9 is out of range; file has 8 lines.")
        submit_expect(
            tui,
            "x/2i $pc",
            "=> 0x8000000 <inc>:  sub sp, sp, 0x4",
            "0x8000002 <inc+0x2>:  str r0, [sp]",
        )
        submit_expect(
            tui,
            "disassemble inc",
            "Dump of assembler code for function inc:",
            "0x08000000 <inc>:  sub sp, sp, 0x4",
            "0x08000016 <inc+0x16>:  bx lr",
            "End of assembler dump.",
        )
        submit_expect(
            tui,
            "disas inc, inc+0x8",
            "0x8000000 <inc>:  sub sp, sp, 0x4",
            "0x8000006 <inc+0x6>:  adds r1, r0, 0x1",
            absent=("<inc+0x8>",),
        )
        submit_expect(
            tui,
            "disasm",
            "0x08000000  81b0  sub sp, sp, 0x4",
            "0x08000002  0090  str r0, [sp]",
        )
        submit_expect(
            tui,
            "disassemble 0x08000000, 0x08000008",
            "0x8000000 <inc>",
            "0x8000006 <inc+0x6>",
            absent=("<inc+0x8>",),
        )

        out = maximize_console(tui)
        for needle in [
            ">   2",
            "Line 99 is out of range; file has 8 lines.",
            "Dump of assembler code for function inc:",
            "End of assembler dump.",
            "0x08000000  81b0  sub sp, sp, 0x4",
            "0x8000006 <inc+0x6>:  adds r1, r0, 0x1",
        ]:
            assert needle in out, f"Debug Console 输出缺少 {needle!r}:\n{out}"
    print("PASS Cortex-M3 GDB PTY list 定位/翻页/越界与 disassemble/disas/disasm")


def run_frames_and_stepping() -> None:
    """栈帧选择影响寄存器/表达式求值，以及 si/s/n/ni/finish 参数传递。"""
    server = MockServer()
    with session(server) as (tui, _):
        submit_expect(
            tui,
            "bt",
            "#0  0x08000000 in inc ()",
            " #1  0x0800002c in start ()",
        )
        submit_expect(tui, "frame 1", "#1  0x0800002c in start () at")
        submit_expect(
            tui,
            "info frame",
            "Stack level 1, frame at 0x0800002c:",
            "pc = 0x0800002c in start",
            "source line 7 of",
        )
        submit_expect(tui, "info registers pc", "0x0800002c", "<start>")
        submit_expect(tui, "p/x $pc", "= 0x800002c")
        submit_expect(
            tui,
            "bt",
            " #0  0x08000000 in inc ()",
            "#1  0x0800002c in start ()",
        )
        submit_expect(tui, "frame", "#1  0x0800002c in start () at")
        submit_expect(tui, "down", "#0  0x08000000 in inc ()")
        submit_expect(tui, "up", "#1  0x0800002c in start () at")
        submit_expect(tui, "down", "#0  0x08000000 in inc ()")
        bt1 = submit_expect(tui, "bt 1", "#0  0x08000000 in inc ()")
        assert "in start" not in bt1, f"bt 1 只应显示顶帧：{bt1!r}"

        step_and_wait(tui, server, "si")
        submit_expect(tui, "p/x $pc", "= 0x8000002")
        step_and_wait(tui, server, "s")
        submit_expect(tui, "p/x $pc", "= 0x8000004")
        step_and_wait(tui, server, "n")
        submit_expect(tui, "p/x $pc", "= 0x8000012")
        submit_expect(tui, "bt", "in inc () at", "fw.c:4")
        step_and_wait(tui, server, "ni")
        submit_expect(tui, "p/x $pc", "= 0x8000014")

        # finish 走临时硬件断点到调用者 start 的返回地址。
        server.continue_mode = "to_bp"
        step_and_wait(tui, server, "finish")
        submit_expect(tui, "p/x $pc", "= 0x800002c")
        submit_expect(tui, "bt", "#0  0x0800002c in start () at", "fw.c:7")
        submit_expect(tui, "info registers pc", "0x0800002c", "<start>")

        # 已在最外层栈帧时 finish 给出明确错误，而不是泛化的字段缺失。
        submit_expect(
            tui,
            "finish",
            "no caller frame (finish from outermost frame)",
        )
        step_and_wait(tui, server, "ni")
        submit_expect(tui, "p/x $pc", "= 0x800002e")
        sec = submit_expect(tui, "info registers pc", "pc              0x0800002e")
        assert "<0x0800002e>" not in sec, f"未知地址不应重复尖括号符号：{sec!r}"

        # nexti 落在 start 的 bl inc 上：使用临时硬件断点跳过调用，停在
        # 返回地址 0x0800002c，而不是进入 inc。
        submit(tui, "set $pc = 0x08000028")
        submit_expect(tui, "p/x $pc", "= 0x8000028")
        base = len(server.snapshot())
        server.continue_mode = "to_bp"
        step_and_wait(tui, server, "ni")
        submit_expect(tui, "p/x $pc", "= 0x800002c")
        bt = submit_expect(tui, "bt", "in start ()")
        assert "in inc" not in bt, f"nexti 在 bl 上不应进入 inc：{bt!r}"
        new_items = server.snapshot()[base:]
        assert "Z1,800002c,2" in new_items, f"nexti 未设置临时断点：{new_items}"
        assert "z1,800002c,2" in new_items, f"nexti 未清理临时断点：{new_items}"

        out = maximize_console(tui)
        for needle in [
            "#0  0x08000000 in inc ()",
            "#1  0x0800002c in start ()",
            "no caller frame (finish from outermost frame)",
            "pc              0x0800002e",
        ]:
            assert needle in out, f"Debug Console 输出缺少 {needle!r}:\n{out}"
    print("PASS Cortex-M3 GDB PTY 栈帧选择与 si/s/n/ni/finish 运行控制")


def run_breakpoints_and_watches() -> None:
    """断点与 watchpoint 的命令、面板同步及暂停/运行中删除。"""
    server = MockServer()
    with session(server) as (tui, _):
        # 1) 编辑器 F9 添加的断点在控制台 info breakpoints 中可见，控制台删除后
        #    BREAKPOINTS 与编辑器断点同步移除。
        tui.send(F9, settle=0.45)
        m3.wait_screen(tui, "● fw.c:2", "F9 未添加行 2 断点")
        submit_expect(
            tui,
            "info breakpoints",
            "hw breakpoint",
            "fw.c:2",
        )
        submit_expect(tui, "delete 1", "Deleted breakpoint 1")
        m3.wait_screen(
            tui, "● fw.c:2", "控制台 delete 未移除编辑器断点", absent=True, timeout=6.0
        )
        submit_expect(tui, "info breakpoints", "No breakpoints or watchpoints.")

        # 2) 条件/编号/条件修改/按编号删除。
        submit(tui, "break 3 if x == 11")
        m3.wait_screen(tui, "● fw.c:3", "break 3 if 未显示到 BREAKPOINTS")
        num = last_bp_num(tui)
        submit_expect(tui, "info breakpoints", "fw.c:3", "stop only if x == 11")
        submit_expect(tui, f"condition {num} x == 11", f"Breakpoint {num} condition: x == 11")
        submit_expect(tui, f"delete {num}", f"Deleted breakpoint {num}")
        m3.wait_screen(
            tui, "● fw.c:3", "delete 未移除 fw.c:3 断点", absent=True, timeout=6.0
        )
        submit_expect(tui, "info breakpoints", "No breakpoints or watchpoints.")

        # 3) hbreak + clear 分支。
        submit(tui, "hbreak start")
        m3.wait_screen(tui, "● fw.c:6", "hbreak start 未显示到 BREAKPOINTS")
        num = last_bp_num(tui)
        submit_expect(tui, "info breakpoints", "hw breakpoint", "fw.c:6")
        submit_expect(tui, "clear start", f"Deleted breakpoint {num}")
        m3.wait_screen(
            tui, "● fw.c:6", "clear start 未移除 fw.c:6 断点", absent=True, timeout=6.0
        )

        # 4) ignore 命中次数 + continue 自动跨过忽略次数。
        submit(tui, "break 3")
        m3.wait_screen(tui, "● fw.c:3", "break 3 未显示到 BREAKPOINTS")
        num = last_bp_num(tui)
        submit_expect(tui, f"ignore {num} 1", f"Will ignore next 1 crossings of breakpoint {num}.")
        server.continue_mode = "hit"
        submit(tui, "continue", settle=0.6)
        m3.wait_screen(tui, "Paused (b", "控制台 continue 未命中源码断点", timeout=8.0)
        submit_expect(
            tui,
            "info breakpoints",
            "hit condition ==2",
            "breakpoint already hit 2 time(s)",
        )
        submit_expect(tui, f"delete {num}", f"Deleted breakpoint {num}")
        m3.wait_screen(
            tui, "● fw.c:3", "delete 未移除 ignore 断点", absent=True, timeout=6.0
        )

        # 5) file:line、地址断点（b *ADDR）与函数名断点（b inc）。
        submit(tui, "break fw.c:4")
        m3.wait_screen(tui, "● fw.c:4", "break fw.c:4 未显示到 BREAKPOINTS")
        num = last_bp_num(tui)
        submit_expect(tui, "info breakpoints", "fw.c:4")
        submit_expect(tui, "clear fw.c:4", f"Deleted breakpoint {num}")
        m3.wait_screen(
            tui, "● fw.c:4", "clear fw.c:4 未移除断点", absent=True, timeout=6.0
        )
        submit_expect(tui, "b *0x08000006", "Breakpoint", "at 0x8000006")
        num = last_bp_num(tui)
        submit_expect(tui, "info breakpoints", "*0x08000006")
        submit_expect(tui, "clear *0x08000006", f"Deleted breakpoint {num}")
        submit(tui, "b inc")
        m3.wait_screen(tui, "● fw.c:2", "b inc 未显示到 BREAKPOINTS")
        submit_expect(tui, "info breakpoints", "Breakpoint", "fw.c:2")
        submit(tui, "delete")
        m3.wait_screen(
            tui, "● fw.c:2", "delete 未移除函数断点", absent=True, timeout=6.0
        )
        submit_expect(tui, "info breakpoints", "No breakpoints or watchpoints.")

        # 6) 表达式对象与 2 字节 watchpoint，以及非法对象拒绝。
        base = len(server.snapshot())
        sec = submit_expect(
            tui,
            "watch *(short*)0x20000000",
            "Hardware watchpoint",
            "*(short*)0x20000000",
        )
        short_num = watch_num_in(sec, "*(short*)0x20000000")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "*(short*)0x20000000" in region,
            "watch *(short*)... 后 WATCH 未显示表达式",
        )
        wait_until(
            tui,
            lambda: any(q == "Z2,20000000,2" for q in server.snapshot()[base:]),
            "2 字节对象 watch 未发送 Z2,20000000,2",
        )
        submit_expect(
            tui,
            f"delete {short_num}",
            f"Deleted watchpoint {short_num}: *(short*)0x20000000",
        )
        wait_until(
            tui,
            lambda: any(q == "z2,20000000,2" for q in server.snapshot()[base:]),
            "删除 2 字节 watch 未发送 z2,20000000,2",
        )
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "*(short*)0x20000000" not in region,
            "删除 2 字节 watch 后 WATCH 仍显示表达式",
        )
        submit_expect(tui, "watch *(int*)0x20000001", "unaligned address")
        submit_expect(
            tui,
            "watch *(int*)0x10000000",
            "outside RAM",
        )

        # 7) watch / rwatch / awatch / watch -l：WATCH 一行、info 列出各编号。
        sec = submit_expect(tui, "watch counter", "Hardware watchpoint", ": counter")
        n1 = watch_num_in(sec)
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" in region,
            "watch counter 后 WATCH 未显示 counter 值",
        )
        sec = submit_expect(
            tui, "rwatch counter", "Hardware read watchpoint", ": counter"
        )
        n2 = watch_num_in(sec)
        sec = submit_expect(
            tui, "awatch counter", "Hardware access watchpoint", ": counter"
        )
        n3 = watch_num_in(sec)
        sec = submit_expect(tui, "watch -l counter", "Hardware watchpoint", ": counter")
        n4 = watch_num_in(sec)
        watch_info = submit_expect(
            tui,
            "info watch",
            "hw watchpoint",
            "hw read watchpoint",
            "hw access watchpoint",
            "counter",
        )
        for n in (n1, n2, n3, n4):
            assert f"{n}" in watch_info, f"info watch 缺少编号 {n}：{watch_info!r}"
        submit_expect(tui, "info breakpoints", "hw watchpoint", "counter")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and region.count("counter = 0x00000007") == 1,
            "同一表达式多个 watchpoint 在 WATCH 中应只占一行",
        )

        # 按编号只删掉一个 watchpoint，其它同表达式编号仍保留。
        submit_expect(tui, f"delete {n1}", f"Deleted watchpoint {n1}: counter")
        watch_info = submit_expect(tui, "info watch", "hw read watchpoint", "hw access watchpoint")
        assert not re.search(rf"(?m)^\s*{n1}\s+hw\b", watch_info), (
            f"已删除的 watchpoint {n1} 仍在 info watch：{watch_info!r}"
        )
        for n in (n2, n3, n4):
            assert re.search(rf"(?m)^\s*{n}\s+hw\b", watch_info), (
                f"info watch 缺少保留编号 {n}：{watch_info!r}"
            )
        # 无参数 delete 清空剩余断点与 watchpoint。
        submit(tui, "delete")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" not in region,
            "无参数 delete 后 WATCH 仍显示 counter",
        )
        submit_expect(tui, "info watch", "No watchpoints.")
        submit_expect(tui, "info breakpoints", "No breakpoints or watchpoints.")

        # 8) 暂停中点击 WATCH 行 ✕：经 croft/deleteBreakpoints 立即卸载 RSP watch。
        submit_expect(tui, "watch counter", "Hardware watchpoint", ": counter")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" in region,
            "再次 watch counter 后 WATCH 未显示",
        )
        base = len(server.snapshot())
        click_watch_remove(tui, "counter = 0x00000007")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" not in region,
            "暂停中点击 WATCH ✕ 后仍显示 counter",
        )
        wait_until(
            tui,
            lambda: any(q == "z2,8020048,4" for q in server.snapshot()[base:]),
            "暂停中 WATCH ✕ 未发送 z2 卸载 watchpoint",
        )
        submit_expect(tui, "info watch", "No watchpoints.")

        # 9) 运行中通过命令面板 Debug: Remove All Watch Expressions 删除：
        #    请求在目标运行中排队，F6 停机后才发送 z2。
        submit_expect(tui, "watch counter", "Hardware watchpoint", ": counter")
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" in region,
            "运行前 watch counter 后 WATCH 未显示",
        )
        server.continue_mode = "wait_pause"
        base = len(server.snapshot())
        submit(tui, "continue", settle=0.3)
        wait_until(
            tui,
            lambda: "Running" in tui.screen_text(),
            "continue 后未进入 Running 状态",
        )
        tui.send(m3.CTRL_SHIFT_P, settle=0.25)
        m3.wait_screen(tui, "Command Palette", "运行中 Ctrl+Shift+P 未打开命令面板")
        m3.send_text(tui, "Remove All Watch Expressions", per_char=0.006)
        m3.wait_screen(
            tui,
            "Debug: Remove All Watch Expressions",
            "命令面板未显示 Remove All Watch Expressions",
        )
        tui.send(ENTER, settle=0.45)
        tui.pump(0.25)
        # 运行中尚未发送 z 报文。
        assert not any(q == "z2,8020048,4" for q in server.snapshot()[base:]), (
            f"运行中不应立即发送 z2：{server.snapshot()[base:]}"
        )
        tui.send(m3.F6, settle=0.35)
        server.wait_for("<pause>", start=base, timeout=5.0)
        m3.wait_screen(tui, "Paused (p", "F6 未让运行中的目标暂停")
        wait_until(
            tui,
            lambda: any(q == "z2,8020048,4" for q in server.snapshot()[base:]),
            "停机后未发送排队中的 z2 卸载 watchpoint",
        )
        submit_expect(tui, "info watch", "No watchpoints.")

        out = maximize_console(tui)
        for needle in [
            "No watchpoints.",
            "No breakpoints or watchpoints.",
            "Deleted watchpoint",
            "Hardware read watchpoint",
            "Hardware access watchpoint",
            "Paused (p",
        ]:
            assert needle in out, f"Debug Console 输出缺少 {needle!r}:\n{out}"
    print("PASS Cortex-M3 GDB PTY 断点/条件/ignore 与 watchpoint 面板同步")


def run_watch_in_executable_ram() -> None:
    """可执行 SRAM（kind=ram executable=true）中可设置 watchpoint。"""
    server = MockServer()
    with session(server, exec_ram=True) as (tui, _):
        # 1) 控制台符号 watch 与表达式 watch 都允许可执行 RAM，并安装 RSP Z2。
        base = len(server.snapshot())
        sec = submit_expect(tui, "watch counter", "Hardware watchpoint", ": counter")
        watch_num_in(sec)
        wait_until(
            tui,
            lambda: any(q == "Z2,8020048,4" for q in server.snapshot()[base:]),
            "可执行 RAM 中 watch counter 未发送 Z2,8020048,4",
        )
        wait_until(
            tui,
            lambda: (region := watch_region_text(tui)) is not None
            and "counter = 0x00000007" in region,
            "可执行 RAM 中 watch counter 后 WATCH 未显示 counter 值",
        )
        submit_expect(
            tui,
            "watch *(int*)0x20001000",
            "Hardware watchpoint",
            "*(int*)0x20001000",
        )
        wait_until(
            tui,
            lambda: any(q == "Z2,20001000,4" for q in server.snapshot()[base:]),
            "可执行 RAM 中 watch *(int*)0x20001000 未发送 Z2,20001000,4",
        )
        submit_expect(
            tui,
            "info watch",
            "hw watchpoint",
            "counter",
            "*(int*)0x20001000",
        )
        # 2) 写保护不应被放宽：可执行 RAM 仍拒绝 set 写入。
        submit_expect(
            tui,
            "set *(int*)0x20001000 = 1",
            "memory writes allowed only in non-executable RAM",
        )
        submit(tui, "delete")
        wait_until(
            tui,
            lambda: any(q == "z2,20001000,4" for q in server.snapshot()[base:]),
            "delete 未卸载可执行 RAM 中的 watchpoint",
        )
        submit_expect(tui, "info watch", "No watchpoints.")

        # 3) DAP 数据断点（dataBreakpointInfo -> watch_id 路径）同样允许可执行 RAM。
        m3.click_needle(tui, "CALL STACK")
        m3.wait_screen(tui, "▸ CALL STACK", "未折叠 CALL STACK")
        m3.click_needle(tui, "Registers")
        m3.wait_screen(tui, "▸ Registers", "未折叠 Registers")
        m3.click_needle(tui, "Globals / Statics")
        m3.wait_screen(tui, "▾ Globals / Statics", "未展开 Globals / Statics")
        m3.wait_screen(
            tui,
            "counter = 0x00000007",
            "Globals / Statics 未显示 counter",
            timeout=10.0,
        )
        base = len(server.snapshot())
        tui.send(m3.CTRL_SHIFT_P, settle=0.25)
        m3.wait_screen(tui, "Command Palette", "Ctrl+Shift+P 未打开命令面板")
        m3.send_text(tui, "Break When Value Changes", per_char=0.006)
        m3.wait_screen(
            tui,
            "Debug: Break When Value Changes",
            "命令面板未显示 Break When Value Changes",
        )
        tui.send(ENTER, settle=0.35)
        m3.wait_screen(
            tui,
            "Break when this variable changes",
            "未打开 Break when this variable changes 输入提示",
        )
        m3.wait_screen(
            tui,
            "Enter to pause when this variable",
            "未显示数据断点弹窗提示",
        )
        m3.send_text(tui, "counter", per_char=0.008)
        tui.send(ENTER, settle=0.35)
        m3.wait_screen(tui, "Pausing when", "未显示数据断点状态")
        wait_until(
            tui,
            lambda: any(q == "Z2,8020048,4" for q in server.snapshot()[base:]),
            "可执行 RAM 中 Break When Value Changes 未发送 Z2,8020048,4",
        )
        base = len(server.snapshot())
        tui.send(m3.CTRL_SHIFT_P, settle=0.25)
        m3.wait_screen(tui, "Command Palette", "Ctrl+Shift+P 未打开命令面板")
        m3.send_text(tui, "Remove All Data Breakpoints", per_char=0.006)
        m3.wait_screen(
            tui,
            "Debug: Remove All Data Breakpoints",
            "命令面板未显示 Remove All Data Breakpoints",
        )
        tui.send(ENTER, settle=0.35)
        wait_until(
            tui,
            lambda: any(q == "z2,8020048,4" for q in server.snapshot()[base:]),
            "Remove All Data Breakpoints 未发送 z2,8020048,4",
        )
    print("PASS Cortex-M3 GDB PTY 可执行 RAM watch 与控制台/DAP 数据断点")


def run_compound_continued_feedback() -> None:
    """compound 摘要不被成员 `Continued` 事件清空。"""
    server_a = MockServer()
    server_b = MockServer()
    with tempfile.TemporaryDirectory(prefix="croft-m3-compound-") as tmp:
        ws = m3.make_workspace(Path(tmp), server_a.endpoint)
        launch = ws / ".croft" / "launch.json"
        cfg = json.loads(launch.read_text())
        base = cfg["configurations"][0]
        a = dict(base, name="A", target=server_a.endpoint)
        b = dict(base, name="B", target=server_b.endpoint)
        for c in (a, b):
            # 使用默认内存范围（ram exec）并让成员加载后自动继续，从而在
            # compound 摘要已写入后发出 DAP continued 事件。
            c.pop("memoryRegions", None)
            c.pop("loadOnAttach", None)
            c["stopAtEntry"] = False
            c["allowRegisterWrite"] = True
            c["allowMemoryWrite"] = True
        cfg["configurations"] = [a, b]
        cfg["compounds"] = [
            {"name": "Pair", "configurations": ["A", "B"], "stopAll": True}
        ]
        launch.write_text(json.dumps(cfg, indent=2))
        server_a.continue_mode = "wait_pause"
        server_b.continue_mode = "wait_pause"
        tui = vt.RealCroftPty(
            vt.find_croft_bin(),
            ws,
            open_file=ws / "fw.c",
            zen=False,
            cols=180,
            rows=190,
            env_overrides={
                "LANG": "C.UTF-8",
                "LC_ALL": "C.UTF-8",
                "LC_MESSAGES": "C.UTF-8",
            },
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("fw.c", timeout=6.0)
            tui.send(m3.CTRL_SHIFT_P, settle=0.25)
            m3.wait_screen(tui, "Command Palette", "compound：未打开命令面板")
            m3.send_text(tui, "Select and Start Debugging", per_char=0.008)
            m3.wait_screen(
                tui,
                "Debug: Select and Start Debugging",
                "compound：命令面板未显示选择配置命令",
            )
            tui.send(ENTER, settle=0.25)
            m3.wait_screen(tui, "Debug Configuration", "compound：未打开配置选择器")
            m3.send_text(tui, "Pair", per_char=0.008)
            m3.wait_screen(tui, "Pair", "compound：配置选择器未列出 Pair")
            tui.send(ENTER, settle=0.5)
            # 两个成员自动继续后各自发出 DAP continued 事件；侧栏顶部的运行
            # 状态仍应是 compound 摘要，不能退回成 Running。
            wait_until(
                tui,
                lambda: "c" in server_a.snapshot() and "c" in server_b.snapshot(),
                "compound 成员未自动继续（未发送 c）",
                timeout=15.0,
            )
            tui.pump(0.5)

            def sidebar_has_debug() -> bool:
                # 只检查带分栏边界的侧栏列；底部状态栏（不含 `▕`）同样会显示
                # `Debugging compound ...` 文案，不能拿来证明侧栏 feedback 未清空。
                return any(
                    "▕" in line and "Debuggi" in line.split("▕", 1)[0]
                    for line in tui.screen_text().splitlines()
                )

            wait_until(
                tui,
                sidebar_has_debug,
                "Continued 事件清掉了 compound 摘要（侧栏应继续显示 Debugging...）",
            )
            tui.send(SHIFT_F5, settle=0.4)
            m3.wait_screen(tui, "Debug session stopped", "compound Shift+F5 未停止调试")
            rc = m3.quit_tui(tui)
            assert rc == 0, f"croft 退出码应为 0，实际 {rc}"
        finally:
            tui.close()
            server_a.close()
            server_b.close()
    print("PASS Cortex-M3 GDB PTY compound 摘要不被 Continued 事件清空")


def main() -> None:
    run_expressions_and_memory()
    run_info_commands()
    run_source_list_and_disassemble()
    run_frames_and_stepping()
    run_breakpoints_and_watches()
    run_watch_in_executable_ram()
    run_compound_continued_feedback()
    print("CORTEX_M3_GDB_CONSOLE_PTY_OK")


if __name__ == "__main__":
    main()
