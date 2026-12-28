#!/usr/bin/env python3
"""真实 PTY 端到端测试：ARM 汇编（`.s`/`.S`）语法高亮。

启动最新构建的 `croft` 二进制，在真实伪终端中打开 `.S` 与 `.s` 文件，
覆盖真实用户路径：

1. `.S`（C 预处理）：
   - 状态栏显示 `ARM Assembly`；
   - 注释（`//`、`/* */`、`@`）、指令（`ldr`/`mov`/带后缀 `bne.n`）、
     伪指令（`.syntax`/`.word`/.equ`）、寄存器（`r0`/`lr`）、立即数（`#13`）、
     标签（`Reset_Handler`）、字符串（`"hello"`）、预处理指令（`#include`/
     `#define`）与节标志（`%progbits`）都有可区分配色；
   - 用方向键真实移动光标到 `ldr`/`mov` 行，分别用传统 Ctrl+/（`0x1f`）
     和 kitty CSI-u（`CSI 47;5u`）触发 Toggle Line Comment，确认行首加上
     `// ` 且整行按注释着色，再按一次取消并恢复指令着色。
2. `.s`（小写扩展名）：
   - 同样识别为 `ARM Assembly`；
   - `.macro`/`.endm` 伪指令、宏名/宏调用 `UART_INIT`、局部数字标签
     `1:`/`1b`、宏标签 `loop\\@` 定义与引用、寄存器/立即数均正常着色。

用法（仓库根目录，先构建最新二进制）：
    cargo build --locked --bin croft
    python3 docs/arm_asm_highlight_pty_test.py
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

DOWN = b"\x1b[B"
UP = b"\x1b[A"
CTRL_SLASH_LEGACY = b"\x1f"
CTRL_SLASH_KITTY = b"\x1b[47;5u"

UPPER_SAMPLE = '''#include <rtconfig.h>
.syntax unified
.cpu cortex-m3
.thumb
.global Reset_Handler
#define MAGIC 0x4E323046
.equ IRQ_CNT, 240
.section .isr_vector,"ax",%progbits
.word Reset_Handler
Reset_Handler:
    ldr r0, =0x20000000
    mov r1, #13
    bne.n Reset_Handler
    bx lr
    // line comment
    /* block comment
       second line */
    .string "hello"
@ at comment
'''

LOWER_SAMPLE = r'''.macro UART_INIT
    ldr r9, =0x30002000
    str r8, [r9, 0]
.endm
UART_INIT
1:  subs r0, r0, #1
    bne 1b
loop\@:
    b loop\@
'''


def find_row(tui: vt.RealCroftPty, line_needle: str) -> tuple[int, str] | None:
    """在当前屏幕中找包含 `line_needle` 的行，返回 (行号, 行文本)。"""
    for y, line in enumerate(tui.screen_text().splitlines()):
        if line_needle in line:
            return y, line
    return None


def token_fg(tui: vt.RealCroftPty, line_needle: str, token: str) -> str | None:
    found = find_row(tui, line_needle)
    if found is None:
        return None
    y, line = found
    start = line.find(line_needle)
    x = line.find(token, max(0, start))
    if x < 0:
        return None
    return tui.cell_style(x, y)[0]


def nudge_redraw(tui: vt.RealCroftPty) -> None:
    """无事件输入时 croft 可能尚未轮询后台高亮；用真实方向键驱动一次 tick。"""
    tui.send(DOWN, settle=0.015)
    tui.send(UP, settle=0.015)


def wait_token_fg(
    tui: vt.RealCroftPty,
    line_needle: str,
    token: str,
    *,
    timeout: float = 8.0,
    expect: str | None = None,
) -> str:
    """等待屏幕上的 token 出现稳定前景色；`expect` 给定时等待该颜色。"""
    deadline = time.monotonic() + timeout
    last = ""
    last_fg: str | None = None
    ticks = 0
    while time.monotonic() < deadline:
        tui.pump(0.05)
        ticks += 1
        last = tui.screen_text()
        fg = token_fg(tui, line_needle, token)
        if fg is not None:
            if expect is not None:
                if fg == expect:
                    return fg
            elif fg != "default":
                # 连续两次读到相同颜色才认为高亮已稳定落地
                if fg == last_fg:
                    return fg
                last_fg = fg
        if ticks % 4 == 0:
            nudge_redraw(tui)
    raise AssertionError(
        f"等待高亮色超时: needle={line_needle!r} token={token!r} "
        f"expect={expect!r} last_fg={last_fg!r}\n{last}"
    )


def wait_standalone_call_fg(
    tui: vt.RealCroftPty,
    token: str,
    *,
    timeout: float = 8.0,
) -> str:
    """等待屏幕中某条单独调用语句（如 `5  UART_INIT`）里 `token` 的颜色。"""
    deadline = time.monotonic() + timeout
    last = ""
    last_fg: str | None = None
    ticks = 0
    while time.monotonic() < deadline:
        tui.pump(0.05)
        ticks += 1
        last = tui.screen_text()
        for y, line in enumerate(last.splitlines()):
            if ".macro" in line or not line.rstrip().endswith(token):
                continue
            x = line.rfind(token)
            fg = tui.cell_style(x, y)[0]
            if fg != "default":
                if fg == last_fg:
                    return fg
                last_fg = fg
                break
        if ticks % 4 == 0:
            nudge_redraw(tui)
    raise AssertionError(f"等待单独宏调用 {token!r} 高亮超时\n{last}")


def wait_line(
    tui: vt.RealCroftPty,
    pred,
    desc: str,
    *,
    timeout: float = 6.0,
) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if any(pred(line) for line in last.splitlines()):
            return last
    raise AssertionError(f"等待 {desc} 超时；屏幕:\n{last}")


def wait_cursor_row(tui: vt.RealCroftPty, row: int, timeout: float = 5.0) -> None:
    """等待状态栏报告光标在 `row` 行（1-based）。"""
    deadline = time.monotonic() + timeout
    last = (0, 0)
    while time.monotonic() < deadline:
        last = tui.wait_status_pos(timeout=max(0.2, deadline - time.monotonic()))
        if last[0] == row:
            return
    raise AssertionError(f"光标未移动到第 {row} 行，实际 Ln {last[0]}, Col {last[1]}")


def exercise_upper_sample(croft_bin: str) -> None:
    """`.S` 样例：各类别着色 + 两种 Ctrl+/ 编码的真实注释切换。"""
    with tempfile.TemporaryDirectory(prefix="croft-asm-pty-upper-") as tmp_str:
        ws = Path(tmp_str)
        path = ws / "startup_gcc.S"
        path.write_text(UPPER_SAMPLE, encoding="utf-8")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=path,
            zen=True,
            cols=120,
            rows=32,
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("Reset_Handler:", timeout=6.0)
            tui.wait_contains("ARM Assembly", timeout=6.0)

            # 七个核心类别必须各有不同前景色。
            roles = {
                "comment": wait_token_fg(tui, "// line comment", "//"),
                "directive": wait_token_fg(tui, ".syntax unified", ".syntax"),
                "instruction": wait_token_fg(tui, "ldr r0, =0x20000000", "ldr"),
                "register": wait_token_fg(tui, "ldr r0, =0x20000000", "r0"),
                "immediate": wait_token_fg(tui, "mov r1, #13", "13"),
                "label": wait_token_fg(tui, "Reset_Handler:", "Reset_Handler"),
                "string": wait_token_fg(tui, '.string "hello"', '"hello"'),
            }
            assert len(set(roles.values())) == len(roles), (
                f"注释/指令/伪指令/寄存器/立即数/标签/字符串颜色应互不相同，实际: {roles}"
            )

            # 同族/相关 token 的配色关系。
            assert wait_token_fg(tui, "/* block comment", "/*") == roles["comment"]
            assert wait_token_fg(tui, "second line */", "second") == roles["comment"]
            assert wait_token_fg(tui, "@ at comment", "@") == roles["comment"]
            assert wait_token_fg(tui, "bne.n Reset_Handler", "bne.n") == roles["instruction"]
            assert wait_token_fg(tui, "bne.n Reset_Handler", "Reset_Handler") == roles["label"]
            assert wait_token_fg(tui, "bx lr", "lr") == roles["register"]
            assert wait_token_fg(tui, ".word Reset_Handler", "Reset_Handler") == roles["label"]
            assert wait_token_fg(tui, ".global Reset_Handler", "Reset_Handler") == roles["label"]
            assert wait_token_fg(tui, "#include <rtconfig.h>", "<rtconfig.h>") == roles["string"]
            include_style = wait_token_fg(tui, "#include <rtconfig.h>", "#include")
            assert include_style not in (roles["instruction"], roles["directive"])
            macro_style = wait_token_fg(tui, "#define MAGIC", "MAGIC")
            assert macro_style not in (roles["instruction"], roles["directive"])
            equ_style = wait_token_fg(tui, ".equ IRQ_CNT", "IRQ_CNT")
            assert equ_style == roles["immediate"]
            assert equ_style not in (roles["instruction"], roles["directive"])
            assert wait_token_fg(tui, "%progbits", "%progbits") == roles["directive"]

            # 方向键移动光标：第 1 行 -> 第 11 行（ldr 行）。
            nudge_redraw(tui)
            for _ in range(10):
                tui.send(DOWN, settle=0.03)
            wait_cursor_row(tui, 11)
            assert wait_token_fg(tui, "ldr r0, =0x20000000", "ldr") == roles["instruction"]

            # 传统 Ctrl+/（0x1f）：注释 ldr 行，整行变注释色，再按一次恢复。
            tui.send(CTRL_SLASH_LEGACY, settle=0.15)
            wait_line(
                tui,
                lambda line: "ldr r0, =0x20000000" in line and "//" in line,
                "传统 Ctrl+/ 给 ldr 行加上 // 注释",
            )
            wait_token_fg(
                tui,
                "ldr r0, =0x20000000",
                "ldr",
                expect=roles["comment"],
            )
            tui.send(CTRL_SLASH_LEGACY, settle=0.15)
            wait_line(
                tui,
                lambda line: "ldr r0, =0x20000000" in line and "//" not in line,
                "再次传统 Ctrl+/ 取消 ldr 行注释",
            )
            wait_token_fg(
                tui,
                "ldr r0, =0x20000000",
                "ldr",
                expect=roles["instruction"],
            )

            # kitty CSI-u Ctrl+/（CSI 47;5u）：移动一行到 mov 行，同样注释/取消。
            tui.send(DOWN, settle=0.08)
            wait_cursor_row(tui, 12)
            tui.send(CTRL_SLASH_KITTY, settle=0.15)
            wait_line(
                tui,
                lambda line: "mov r1, #13" in line and "//" in line,
                "kitty Ctrl+/ 给 mov 行加上 // 注释",
            )
            wait_token_fg(tui, "mov r1, #13", "mov", expect=roles["comment"])
            tui.send(CTRL_SLASH_KITTY, settle=0.15)
            wait_line(
                tui,
                lambda line: "mov r1, #13" in line and "//" not in line,
                "再次 kitty Ctrl+/ 取消 mov 行注释",
            )
            wait_token_fg(
                tui,
                "mov r1, #13",
                "mov",
                expect=roles["instruction"],
            )
        finally:
            tui.quit_and_wait()
    print("PASS ARM 汇编 .S：预处理/伪指令/指令/寄存器/立即数/标签/注释配色与双编码 Ctrl+/")


def exercise_lower_sample(croft_bin: str) -> None:
    """`.s` 小写扩展名：宏、局部数字标签、宏标签 `\\@` 与引用着色。"""
    with tempfile.TemporaryDirectory(prefix="croft-asm-pty-lower-") as tmp_str:
        ws = Path(tmp_str)
        path = ws / "boot.s"
        path.write_text(LOWER_SAMPLE, encoding="utf-8")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=path,
            zen=True,
            cols=120,
            rows=24,
        )
        try:
            tui.wait_ready("NORMAL", timeout=10.0)
            tui.wait_contains("UART_INIT", timeout=6.0)
            tui.wait_contains("ARM Assembly", timeout=6.0)

            directive = wait_token_fg(tui, ".macro UART_INIT", ".macro")
            assert wait_token_fg(tui, ".endm", ".endm") == directive
            macro_def = wait_token_fg(tui, ".macro UART_INIT", "UART_INIT")
            macro_call = wait_standalone_call_fg(tui, "UART_INIT")
            instruction = wait_token_fg(tui, "ldr r9, =0x30002000", "ldr")
            assert macro_def == macro_call, (
                f"宏定义名与宏调用应同色: def={macro_def} call={macro_call}"
            )
            assert macro_call != instruction, "宏调用不应被当作指令色"
            assert directive != instruction

            register = wait_token_fg(tui, "ldr r9, =0x30002000", "r9")
            immediate = wait_token_fg(tui, "ldr r9, =0x30002000", "0x30002000")
            subs = wait_token_fg(tui, "1:  subs r0, r0, #1", "subs")
            assert subs == instruction, "subs 带 s 后缀应识别为指令"
            label_local = wait_token_fg(tui, "1:  subs r0, r0, #1", "1")
            assert label_local != instruction and label_local != directive
            local_ref = wait_token_fg(tui, "bne 1b", "1b")
            assert local_ref == label_local, (
                f"数字局部标签 1: 与 1b 引用应同色: {label_local} vs {local_ref}"
            )
            loop_label = wait_token_fg(tui, r"loop\@:", r"loop\@")
            loop_ref = wait_token_fg(tui, r"b loop\@", r"loop\@")
            assert loop_ref == loop_label, (
                f"宏标签 loop\\@ 定义与引用应同色: {loop_label} vs {loop_ref}"
            )
            assert loop_label not in (instruction, directive, register, immediate)
        finally:
            tui.quit_and_wait()
    print("PASS ARM 汇编 .s：小写扩展名、宏、数字局部标签与宏标签 \\@ 着色")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    exercise_upper_sample(croft_bin)
    exercise_lower_sample(croft_bin)
    print("ARM_ASM_HIGHLIGHT_PTY_OK")


if __name__ == "__main__":
    run()
