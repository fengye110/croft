#!/usr/bin/env python3
"""编辑器 Alt+W 关标签、Alt+J/K 切标签与上下文菜单导航的真实 PTY 回归测试。

覆盖真实终端多编码与状态矩阵：
* 编辑器多标签页（alpha.txt / beta.txt / gamma.txt）：
  - Alt+J（传统 Meta `ESC j` 与 kitty CSI-u `CSI 106;3u`）顺次切换并从末标签回绕至首标签；
  - Alt+K（传统 Meta `ESC k` 与 kitty CSI-u `CSI 107;3u`）反向切换并从首标签回绕至末标签；
* Vim Insert 模式下按 Alt+J 切标签：退出 INSERT 回到 NORMAL、不向旧文件或新文件写入 `j`；
* 上下文菜单打开时（编辑器右键菜单，Vim 关/开）：Alt+J / Alt+K 移动菜单高亮行而不切换标签，
  确认 Enter 执行的是移动后的菜单项（如第二行 Show Definition）；
* Alt+W（传统 Meta `ESC w` 与 kitty CSI-u `CSI 119;3u`）：
  - 在干净标签上直接关闭当前标签；
  - 在未保存脏标签上触发 `UNSAVED CHANGES` 确认弹窗，取消后保留修改，不丢失数据。

用法（仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/editor_alt_w_jk_pty_test.py
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

ALT_J_META = b"\x1bj"
ALT_K_META = b"\x1bk"
ALT_J_KITTY = b"\x1b[106;3u"
ALT_K_KITTY = b"\x1b[107;3u"
ALT_W_META = b"\x1bw"
ALT_W_KITTY = b"\x1b[119;3u"
ALT_M_META = b"\x1bm"
CTRL_P = b"\x10"
ESC = b"\x1b"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def open_via_quick_open(tui: vt.RealCroftPty, filename: str, marker: str) -> None:
    tui.send(CTRL_P, settle=0.15)
    wait_for(tui, lambda s: "Search files" in s or "Go to File" in s, "Quick Open")
    tui.send(filename, settle=0.15)
    wait_for(tui, lambda s: filename in s, f"Quick Open match {filename}")
    tui.send(b"\r", settle=0.20)
    wait_for(tui, lambda s: marker in s, f"opened {filename}")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Editor Alt+W close-tab & Alt+J/K tab/menu navigation Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-alt-w-jk-") as ws_str:
        ws = Path(ws_str)
        a = ws / "alpha.txt"
        b = ws / "beta.txt"
        c = ws / "gamma.txt"
        a.write_text("ALPHA_BODY_MARK\n")
        b.write_text("BETA_BODY_MARK\n")
        c.write_text("GAMMA_BODY_MARK\n")

        cfg = {"vim_mode": True, "suppress_terminal_warning": True}
        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=a, config=cfg, rows=34, cols=130, zen=True
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("ALPHA_BODY_MARK", timeout=5.0)

            open_via_quick_open(tui, "beta.txt", "BETA_BODY_MARK")
            open_via_quick_open(tui, "gamma.txt", "GAMMA_BODY_MARK")

            # 1) Alt+J 从末标签 gamma 回绕到首标签 alpha（Meta），再到 beta（kitty CSI-u）
            tui.send(ALT_J_META, settle=0.18)
            wait_for(tui, lambda s: "ALPHA_BODY_MARK" in s, "Alt+J wrap gamma -> alpha")
            tui.send(ALT_J_KITTY, settle=0.18)
            wait_for(tui, lambda s: "BETA_BODY_MARK" in s, "Alt+J kitty alpha -> beta")

            # 2) Alt+K 反向切回 alpha（Meta），再从 alpha 回绕到 gamma（kitty CSI-u）
            tui.send(ALT_K_META, settle=0.18)
            wait_for(tui, lambda s: "ALPHA_BODY_MARK" in s, "Alt+K beta -> alpha")
            tui.send(ALT_K_KITTY, settle=0.18)
            wait_for(tui, lambda s: "GAMMA_BODY_MARK" in s, "Alt+K wrap alpha -> gamma")

            # 3) 上下文菜单打开时 Alt+J/K 移动菜单高亮而不切标签：
            #    在有词位置按 Alt+M -> 首行 Find in Files -> Alt+J 移到第二行 Show Definition
            #    -> Alt+J 到 Go to Definition -> Alt+K 回 Show Definition -> Enter 触发 Show Definition
            tui.send(ALT_M_META, settle=0.15)
            wait_for(
                tui,
                lambda s: "Find in Files" in s and "Show Definition" in s,
                "editor menu for Alt+J/K",
            )
            tui.send(ALT_J_META, settle=0.10)
            tui.send(ALT_J_KITTY, settle=0.10)
            tui.send(ALT_K_META, settle=0.10)
            # 标签未切走（仍在 gamma）
            assert "GAMMA_BODY_MARK" in tui.screen_text()
            tui.send(b"\r", settle=0.18)
            screen = wait_for(
                tui,
                lambda s: "No hover information at the caret" in s
                and "Command Palette" not in s,
                "Show Definition chosen via menu Alt+J/K",
            )
            assert "GAMMA_BODY_MARK" in screen

            # 4) Vim Insert 模式下按 Alt+J 切标签：退出 INSERT 且不写入 `j`
            tui.send("i", settle=0.10)
            wait_for(tui, lambda s: "INSERT" in s, "entered Vim INSERT")
            tui.send(ALT_J_META, settle=0.18)
            screen = wait_for(
                tui,
                lambda s: "ALPHA_BODY_MARK" in s and "NORMAL" in s,
                "Alt+J leaves INSERT and switches to alpha",
            )
            assert "jALPHA_BODY_MARK" not in screen
            # 切回 gamma 确认 gamma 也没被写入 `j`
            tui.send(ALT_K_META, settle=0.18)
            screen = wait_for(tui, lambda s: "GAMMA_BODY_MARK" in s, "back to gamma")
            assert "jGAMMA_BODY_MARK" not in screen

            # 5) 干净标签按 Alt+W (kitty CSI-u) 关闭 gamma，按 MRU 回到上次访问的 alpha
            tui.send(ALT_W_KITTY, settle=0.20)
            wait_for(
                tui,
                lambda s: "gamma.txt" not in s and "ALPHA_BODY_MARK" in s,
                "Alt+W kitty closes clean gamma.txt",
            )

            # 6) 脏标签按 Alt+W (Meta) 弹出 UNSAVED CHANGES 确认框，Esc 取消保留修改
            tui.send("iDIRTY_", settle=0.10)
            tui.send(ESC, settle=0.08)
            wait_for(tui, lambda s: "DIRTY_ALPHA_BODY_MARK" in s, "alpha edited")
            tui.send(ALT_W_META, settle=0.20)
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" in s,
                "Alt+W on dirty tab raises UNSAVED CHANGES",
            )
            tui.send(ESC, settle=0.15)
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" not in s and "DIRTY_ALPHA_BODY_MARK" in s,
                "Esc cancels close and preserves dirty buffer",
            )

            # 还原 alpha 修改并用 Alt+W Meta 关闭干净 alpha，确认切到 beta
            tui.send("u", settle=0.12)
            wait_for(tui, lambda s: "DIRTY_" not in s, "undo dirty edit")
            tui.send(ALT_W_META, settle=0.20)
            wait_for(
                tui,
                lambda s: "alpha.txt" not in s and "BETA_BODY_MARK" in s,
                "Alt+W Meta closes clean alpha.txt",
            )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
            assert a.read_text() == "ALPHA_BODY_MARK\n"
            assert b.read_text() == "BETA_BODY_MARK\n"
            assert c.read_text() == "GAMMA_BODY_MARK\n"
        finally:
            tui.close()

    print("EDITOR ALT+W / ALT+J/K REAL PTY TEST PASSED!")


if __name__ == "__main__":
    main()
