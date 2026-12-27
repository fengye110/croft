#!/usr/bin/env python3
"""F05 内置图标图集无 Nerd Font 渲染与 iTerm2 局部重写真实 PTY 回归测试。

验证：
1. Kitty 协议（KITTY_WINDOW_ID=1 + cell_pixel=(10, 20)）：
   - 渲染 Explorer/标签栏/状态栏图标时发出 Kitty 透明列条（id >= KITTY_ID_ICON_STRIP_BASE），
     屏幕普通 UI 区域不泄露裸 PUA 字符；
   - 隐藏侧栏（Ctrl+B）使部分图标列消失后，发出 Kitty 删除序列（a=d,d=i,i=...）；
   - 嵌入式终端中输出位于图集内的 PUA 码点（U+EA80），该 PUA 原样保留在终端输出中，
     不被图集替换为空白或回退符号。
2. iTerm2 协议（TERM_PROGRAM=iTerm.app + cell_pixel=(10, 20)）：
   - 首帧发出 OSC 1337 连续行不透明 strip；
   - 在编辑器中键入字符使标签页从干净变为脏（图标变动）时，原地局部重写且增量输出中
     **不含** `\x1b[2J` 整屏清屏。
3. 辅助环境变量与嵌套门控：
   - `TERM=xterm-256color` + `GHOSTTY_RESOURCES_DIR` 识别为 Kitty 并发出图标列条；
   - `TERM_PROGRAM=croft` + `CROFT_INLINE_IMAGES=0` 继承 `KITTY_WINDOW_ID=1` 时不得发 Kitty 序列或 OSC 1337 图片；
   - `TERM_PROGRAM=croft` + `CROFT_FORCE_INLINE_IMAGES=1`（无 `CROFT_INLINE_IMAGES` 门控）时按 force 走 OSC 1337；
   - `TERM_PROGRAM=croft` + `CROFT_INLINE_IMAGES=0` + `CROFT_FORCE_INLINE_IMAGES=1` 同时继承外层协议变量时，门控优先，不得发 Kitty、OSC 1337 图片或 `SetColors`。

用法：
    cargo build --bin croft
    python3 docs/icon_atlas_rendering_pty_test.py
"""

from __future__ import annotations

import re
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

KITTY_ID_ICON_STRIP_BASE = 0x00C0F700 + 32  # 12646176
CTRL_B = b"\x02"
CTRL_J = b"\x0a"
CTRL_Q = b"\x11"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def wait_raw(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> bytes:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.05)
        raw = bytes(tui.raw_output)
        if pred(raw):
            return raw
    raise AssertionError(f"timed out waiting for raw output: {desc}")


def find_kitty_strip_ids(raw: bytes) -> set[int]:
    ids: set[int] = set()
    for m in re.finditer(rb"\x1b_G[^\\]*?i=(\d+)", raw):
        val = int(m.group(1))
        if val >= KITTY_ID_ICON_STRIP_BASE and val < KITTY_ID_ICON_STRIP_BASE + 512:
            ids.add(val)
    return ids


def exercise_kitty_icon_strips_and_terminal_pua(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-f05-kitty-") as ws_str:
        ws = Path(ws_str)
        (ws / "main.rs").write_text("fn main() {}\n")
        (ws / "lib.rs").write_text("pub fn ok() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={"KITTY_WINDOW_ID": "1"},
        )
        try:
            wait_for(tui, lambda s: "EXPLORER" in s and "fn main()" in s, "Kitty 模式下 UI 就绪")
            raw = wait_raw(
                tui,
                lambda b: len(find_kitty_strip_ids(b)) >= 1,
                "Kitty 透明图标列条发出（id >= KITTY_ID_ICON_STRIP_BASE）",
            )
            strip_ids = find_kitty_strip_ids(raw)
            assert len(strip_ids) >= 1, "未检测到任何 Kitty 图标列条"

            # UI 区域不能泄露裸 PUA 码点
            screen = tui.screen_text()
            leaked = [ch for ch in screen if 0xE000 <= ord(ch) <= 0xF8FF]
            assert not leaked, f"Kitty 图片模式下屏幕泄露裸 PUA: {[hex(ord(c)) for c in leaked[:8]]}"

            # 隐藏侧栏（Ctrl+B），让侧栏图标列消失，应发出对应 Kitty 删除指令
            mark = len(tui.raw_output)
            tui.send(CTRL_B, settle=0.40)
            wait_for(tui, lambda s: "EXPLORER" not in s, "Ctrl+B 隐藏侧栏")
            del_raw = wait_raw(
                tui,
                lambda b: re.search(rb"\x1b_Ga=d,d=i,i=(\d+)", b[mark:]) is not None,
                "消失的图标列发出 Kitty delete 指令",
            )
            deleted_ids = {
                int(m.group(1))
                for m in re.finditer(rb"\x1b_Ga=d,d=i,i=(\d+)", del_raw[mark:])
                if KITTY_ID_ICON_STRIP_BASE <= int(m.group(1)) < KITTY_ID_ICON_STRIP_BASE + 512
            }
            assert deleted_ids, "未检测到图标列条对应的 Kitty 删除 id"

            # zen=False 下底部面板默认已开；点击 TERMINAL 聚焦嵌入式终端，输出图集内 PUA（U+EA80），验证原样保留
            screen = wait_for(tui, lambda s: "TERMINAL" in s, "底部终端面板可见")
            tx, ty = None, None
            for y, line in enumerate(screen.splitlines()):
                x = line.find("TERMINAL")
                if x >= 0:
                    tx, ty = x + 1, y + 1
                    break
            assert tx is not None and ty is not None
            tui.send(f"\x1b[<0;{tx};{ty}M\x1b[<0;{tx};{ty}m".encode(), settle=0.45)
            tui.send(b"printf 'PUA_KEEP:\\356\\252\\200:DONE\\n'\r", settle=0.45)
            wait_for(
                tui,
                lambda s: "PUA_KEEP:\uea80:DONE" in s,
                "嵌入式终端内 U+EA80 PUA 字符原样保留不被图集替换",
            )

            # 点击编辑器正文行切回编辑器焦点后再 Ctrl+Q 退出（避免 Ctrl+Q 透传进 shell）
            tui.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.20)
            tui.send(CTRL_Q, settle=0.10)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Kitty transparent icon strips / delete / terminal PUA guard: ok")


def exercise_iterm2_local_rewrite_no_screen_wipe(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-f05-iterm2-") as ws_str:
        ws = Path(ws_str)
        (ws / "note.rs").write_text("fn hello() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "note.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={"TERM_PROGRAM": "iTerm.app"},
        )
        try:
            wait_for(tui, lambda s: "EXPLORER" in s and "fn hello()" in s, "iTerm2 模式下 UI 就绪")
            wait_raw(
                tui,
                lambda b: b"\x1b]1337;File=" in b,
                "iTerm2 首帧发出 OSC 1337 图标 strip",
            )
            tui.pump(0.60)
            mark = len(tui.raw_output)

            # 在编辑器输入一个字符使标签页变脏（关闭图标变为脏点），验证局部重写而不发 \x1b[2J
            tui.send(b"X", settle=0.35)
            wait_for(tui, lambda s: "Xfn hello()" in s, "编辑器输入 X 使标签变脏")
            tui.pump(0.30)
            delta = bytes(tui.raw_output[mark:])
            assert b"\x1b[2J" not in delta, (
                "iTerm2 打字引起标签图标变化时不应触发 \\x1b[2J 全屏清屏"
            )
            assert b"\x1b]1337;File=" in delta or b"\x1b[s" in delta, (
                "iTerm2 标签图标变化应走局部重写或局部 strip 更新"
            )

            # 撤销改动后干净退出
            tui.send(b"\x1a", settle=0.25)
            # 点击编辑器正文行切回编辑器焦点后再 Ctrl+Q 退出（避免 Ctrl+Q 透传进 shell）
            tui.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.20)
            tui.send(CTRL_Q, settle=0.10)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  iTerm2 contiguous icon strips & in-place rewrite without 2J: ok")


def exercise_ghostty_and_nested_croft_gate(croft_bin: str) -> None:
    """验证 GHOSTTY_RESOURCES_DIR 启用 Kitty 图片协议，而 TERM_PROGRAM=croft 禁用门控不越权。"""
    with tempfile.TemporaryDirectory(prefix="croft-f05-ghostty-") as ws_str:
        ws = Path(ws_str)
        (ws / "main.rs").write_text("fn main() {}\n")
        # 1) GHOSTTY_RESOURCES_DIR 非空 + TERM=xterm-256color -> 启用 Kitty 图标列条
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={"GHOSTTY_RESOURCES_DIR": "/usr/share/ghostty"},
        )
        try:
            wait_for(tui, lambda s: "EXPLORER" in s and "fn main()" in s, "Ghostty 模式下 UI 就绪")
            wait_raw(
                tui,
                lambda b: len(find_kitty_strip_ids(b)) >= 1,
                "GHOSTTY_RESOURCES_DIR 发出 Kitty 图标列条",
            )
            tui.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.15)
            tui.send(CTRL_Q, settle=0.10)
            assert tui.wait_exit(timeout=5.0) == 0
        finally:
            tui.close()

        # 2) TERM_PROGRAM=croft + CROFT_INLINE_IMAGES=0 + 继承 KITTY_WINDOW_ID=1 -> 严禁发 Kitty 图片
        tui2 = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={
                "TERM_PROGRAM": "croft",
                "CROFT_INLINE_IMAGES": "0",
                "KITTY_WINDOW_ID": "1",
            },
        )
        try:
            wait_for(tui2, lambda s: "EXPLORER" in s and "fn main()" in s, "嵌套 croft 禁用门控 UI 就绪")
            tui2.pump(0.50)
            assert b"\x1b_G" not in tui2.raw_output, (
                "TERM_PROGRAM=croft 且 CROFT_INLINE_IMAGES=0 时不得被外层 KITTY_WINDOW_ID 越权发 Kitty 序列"
            )
            assert b"\x1b]1337;File=" not in tui2.raw_output, (
                "TERM_PROGRAM=croft 且 CROFT_INLINE_IMAGES=0 时也不得发 OSC 1337 图片序列"
            )
            tui2.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.15)
            tui2.send(CTRL_Q, settle=0.10)
            assert tui2.wait_exit(timeout=5.0) == 0
        finally:
            tui2.close()

        # 3) 远程 croft 启动命令留下的环境：TERM_PROGRAM=croft + CROFT_FORCE_INLINE_IMAGES=1
        #    而没有 CROFT_INLINE_IMAGES 门控；此时必须按 force 走 iTerm2/OSC 1337 输出图标图集。
        tui3 = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={
                "TERM_PROGRAM": "croft",
                "CROFT_FORCE_INLINE_IMAGES": "1",
            },
        )
        try:
            wait_for(tui3, lambda s: "EXPLORER" in s and "fn main()" in s, "远程 croft force 环境 UI 就绪")
            wait_raw(
                tui3,
                lambda b: b"\x1b]1337;File=" in b,
                "TERM_PROGRAM=croft + CROFT_FORCE_INLINE_IMAGES=1 应发出 OSC 1337 图标 strip",
            )
            tui3.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.15)
            tui3.send(CTRL_Q, settle=0.10)
            assert tui3.wait_exit(timeout=5.0) == 0
        finally:
            tui3.close()

        # 4) 门控优先于 force：TERM_PROGRAM=croft + CROFT_INLINE_IMAGES=0 +
        #    CROFT_FORCE_INLINE_IMAGES=1 + 外层 Kitty/Ghostty 泄漏变量，协议与
        #    SetColors/底色判定都必须保持关闭，不得发 Kitty、OSC 1337 图片或 SetColors。
        tui4 = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            zen=False,
            cols=120,
            rows=28,
            cell_pixel=(10, 20),
            config={"vim_mode": False},
            env_overrides={
                "TERM_PROGRAM": "croft",
                "CROFT_INLINE_IMAGES": "0",
                "CROFT_FORCE_INLINE_IMAGES": "1",
                "KITTY_WINDOW_ID": "1",
                "GHOSTTY_RESOURCES_DIR": "/usr/share/ghostty",
            },
        )
        try:
            wait_for(tui4, lambda s: "EXPLORER" in s and "fn main()" in s, "嵌套 croft 门控优先 UI 就绪")
            tui4.pump(0.50)
            assert b"\x1b_G" not in tui4.raw_output, (
                "TERM_PROGRAM=croft 且 CROFT_INLINE_IMAGES=0 时不得继承外层 Kitty/Ghostty 变量发 Kitty 序列"
            )
            assert b"\x1b]1337;File=" not in tui4.raw_output, (
                "CROFT_INLINE_IMAGES=0 必须优先于 CROFT_FORCE_INLINE_IMAGES=1，不得发 OSC 1337 图片"
            )
            assert b"\x1b]1337;SetColors=" not in tui4.raw_output, (
                "嵌套 croft 门控关闭图片时，SetColors/底色支持判定也不得被 force 打开"
            )
            tui4.send(b"\x1b[<0;20;4M\x1b[<0;20;4m", settle=0.15)
            tui4.send(CTRL_Q, settle=0.10)
            assert tui4.wait_exit(timeout=5.0) == 0
        finally:
            tui4.close()
    print("  Ghostty env detection, nested croft gate & remote force: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("F05 Font-free icon atlas & iTerm2 in-place rewrite Real PTY test...")
    exercise_kitty_icon_strips_and_terminal_pua(croft_bin)
    exercise_iterm2_local_rewrite_no_screen_wipe(croft_bin)
    exercise_ghostty_and_nested_croft_gate(croft_bin)
    print("ICON ATLAS RENDERING REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
