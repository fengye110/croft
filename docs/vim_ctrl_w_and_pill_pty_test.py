#!/usr/bin/env python3
"""F22 Vim Ctrl+W h/j/k/l 跨面板导航与状态栏 VIM 胶囊点击切换真实 PTY 回归测试。

覆盖核心真实用户路径：
* 编辑器 Normal 模式下按 `Ctrl+W h` 跳到 Explorer 侧栏，在普通 Explorer 中按 `j` 确认焦点在树上，
  再按 `Ctrl+W l` 返回编辑器（验证 `l` 不会展开/操作树，焦点回到编辑器）；
* 打开底部活终端面板（`Ctrl+J`），在编辑器按 `Ctrl+W j` 聚焦底部终端，验证活 shell
  响应命令；再在活终端中按 `Ctrl+W k` 返回编辑器（且 `k` 不泄露到 shell）；
* 状态栏 VIM 胶囊真实 SGR 点击切换：
  - Vim 开启时点击状态栏 `NORMAL` 胶囊 → 关闭 Vim（显示暗色 `VIM` 胶囊，按 `a` 直接输入字符）；
  - 再次点击状态栏 `VIM` 胶囊 → 重新开启 Vim（恢复 `NORMAL` 胶囊，按 `h` 移光标不输入字符）。

用法：
    cargo build --bin croft
    python3 docs/vim_ctrl_w_and_pill_pty_test.py
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_W = b"\x17"
CTRL_J = b"\x0a"
ENTER = b"\r"
ESC = b"\x1b"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 6.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def sgr_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_in_status(tui: vt.RealCroftPty, needle: str) -> tuple[int, int]:
    lines = tui.screen_text().splitlines()
    status_y = len(lines) - 1
    x = lines[status_y].find(needle)
    if x < 0:
        raise AssertionError(f"状态栏未找到 {needle!r}: {lines[status_y]!r}")
    return x + 1, status_y + 1


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("F22 Vim Ctrl+W cross-pane navigation & VIM pill click Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-f22-ctrlw-") as ws_str:
        ws = Path(ws_str)
        (ws / "alpha.txt").write_text("ALPHA_LINE_1\nALPHA_LINE_2\n")
        (ws / "beta.txt").write_text("BETA_FILE_CONTENT\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            zen=False,
            cols=120,
            rows=30,
            config={"vim_mode": True},
        )
        try:
            wait_for(
                tui,
                lambda s: "NORMAL" in s and "EXPLORER" in s and "ALPHA_LINE_1" in s,
                "编辑器与 Explorer 就绪",
                timeout=8.0,
            )
            tui.pump(0.40)

            # 1. 编辑器 -> Ctrl+W h -> Explorer，按 j 选 beta.txt + Enter 或直接校验焦点在 Explorer
            # 然后在普通 Explorer 按 Ctrl+W l 返回编辑器
            tui.send(CTRL_W, settle=0.10)
            tui.send(b"h", settle=0.30)
            # 在 Explorer 按 j 应把树光标移向 beta.txt（不在编辑器下移到 Ln 2）
            tui.send(b"j", settle=0.25)
            screen = tui.screen_text()
            assert "Ln 1, Col 1" in screen, f"焦点应在 Explorer，不应移动编辑器光标:\n{screen}"

            # 普通 Explorer 中按 Ctrl+W l 返回编辑器
            tui.send(CTRL_W, settle=0.10)
            tui.send(b"l", settle=0.30)
            # 验证已回到编辑器：按 j 应移到 Ln 2
            tui.send(b"j", settle=0.25)
            wait_for(tui, lambda s: "Ln 2, Col 1" in s, "Ctrl+W l 从 Explorer 返回编辑器后 j 移动到第 2 行")
            print("  Editor <-> Explorer (Ctrl+W h / Ctrl+W l): ok")

            # 2. zen=False 下底部面板默认已打开；先从编辑器 Ctrl+W j 跳进底部活终端，
            # 验证活 shell 响应，再从活终端 Ctrl+W k 返回编辑器
            wait_for(tui, lambda s: "TERMINAL" in s, "底部面板默认包含 TERMINAL")
            tui.send(CTRL_W, settle=0.12)
            tui.send(b"j", settle=0.35)
            tui.pump(0.40)
            # 在活终端中运行命令确认焦点确实在终端
            tui.send(b"echo LIVE_SHELL_OK\r", settle=0.45)
            wait_for(tui, lambda s: "LIVE_SHELL_OK" in s, "底部活终端响应输入")

            # 在活终端按 Ctrl+W k 返回编辑器（且 k 不泄露到 shell）
            tui.send(CTRL_W, settle=0.12)
            tui.send(b"k", settle=0.30)
            # 确认焦点已回编辑器：当前在第 2 行，按 k 应回到第 1 行
            tui.send(b"k", settle=0.25)
            wait_for(tui, lambda s: "Ln 1, Col 1" in s, "Ctrl+W k 从活终端返回编辑器")

            # 再从编辑器按 Ctrl+W j 跳回底部终端，运行命令验证确实回到活终端
            tui.send(CTRL_W, settle=0.12)
            tui.send(b"j", settle=0.30)
            tui.send(b"echo BACK_IN_TERM\r", settle=0.45)
            wait_for(tui, lambda s: "BACK_IN_TERM" in s, "Ctrl+W j 从编辑器跳回底部活终端")

            # 再次 Ctrl+W k 返回编辑器以便测试 VIM 状态栏胶囊点击
            tui.send(CTRL_W, settle=0.12)
            tui.send(b"k", settle=0.30)
            print("  Editor <-> live Terminal (Ctrl+W j / Ctrl+W k): ok")

            # 3. 状态栏 VIM 胶囊真实 SGR 点击切换（NORMAL -> VIM -> NORMAL）
            nx, ny = find_in_status(tui, "NORMAL")
            tui.send(sgr_click(nx, ny), settle=0.30)
            wait_for(
                tui,
                lambda s: "VIM" in s.splitlines()[-1] and "NORMAL" not in s.splitlines()[-1],
                "点击 NORMAL 胶囊关闭 Vim 模式并显示 VIM 胶囊",
            )
            # 非 Vim 模式下按普通字母 `Z` 直接键入文档
            tui.send(b"Z", settle=0.25)
            wait_for(tui, lambda s: "ZALPHA_LINE_1" in s, "关闭 Vim 后直接键入字符 Z")
            # 撤销刚才的字符保持整洁（Ctrl+Z）
            tui.send(b"\x1a", settle=0.25)
            wait_for(tui, lambda s: "ZALPHA_LINE_1" not in s, "Ctrl+Z 撤销测试字符")

            # 再次点击状态栏 `VIM` 胶囊重新开启 Vim 模式
            vx, vy = find_in_status(tui, "VIM")
            tui.send(sgr_click(vx, vy), settle=0.30)
            wait_for(
                tui,
                lambda s: "NORMAL" in s.splitlines()[-1],
                "点击 VIM 胶囊重新开启 Vim 模式并恢复 NORMAL 胶囊",
            )
            # 验证开启后处于 Normal 模式：按 `j` 移到第 2 行而不插入 `j`
            tui.send(b"j", settle=0.25)
            wait_for(
                tui,
                lambda s: "Ln 2, Col 1" in s and "jALPHA" not in s,
                "重新开启 Vim 后按 j 移动光标而非键入字符",
            )
            print("  Status bar VIM pill click toggle: ok")

            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("VIM CTRL+W & VIM PILL REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
