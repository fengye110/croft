#!/usr/bin/env python3
"""Source Control COMMIT 消息框只允许鼠标点击提交的真实 PTY 测试。

用最新构建的 croft 二进制在真实伪终端里运行，走真实键盘与 SGR 鼠标路径：

* 空消息框的提示不再宣传 Enter 提交，只提示 Enter 换行；
* 在 COMMIT 消息框中输入消息后按普通 Enter、Shift+Enter、kitty 裸 Enter
  （CSI-u）只换行，不提交；
* Alt+Enter 的 Meta 前缀（ESC CR）、xterm modifyOtherKeys（CSI 27;3;13~）
  与 kitty CSI-u（CSI 13;3u）都只换行，不提交；
* Ctrl+Enter、Cmd+Enter（kitty CSI-u）以及 xterm Ctrl+Enter（CSI 27;5;13~）
  不提交、不推送；
* 只有真实鼠标点击 Commit 按钮才真正执行 git commit，并提交完整的多行消息；
* 提交后消息框清空并恢复占位提示。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/source_control_commit_mouse_only_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import source_control_resize_pty_test as sr  # noqa: E402

# View: Show Source Control（kitty CSI-u：'s' with Shift+Ctrl）。
CTRL_SHIFT_S = b"\x1b[115;6u"
ENTER = b"\r"
SHIFT_ENTER = b"\x1b[13;2u"
CTRL_ENTER = b"\x1b[13;5u"
CMD_ENTER = b"\x1b[13;9u"
KITTY_ENTER = b"\x1b[13u"
ALT_ENTER_META = b"\x1b\r"
ALT_ENTER_KITTY = b"\x1b[13;3u"
XTERM_ALT_ENTER = b"\x1b[27;3;13~"
XTERM_CTRL_ENTER = b"\x1b[27;5;13~"


def git(ws: Path, *args: str) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    return subprocess.run(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.com", *args],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def head(ws: Path) -> str:
    return git(ws, "rev-parse", "HEAD").strip()


def wait_committed(tui: vt.RealCroftPty, ws: Path, before: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.1)
        now = head(ws)
        if now != before:
            return now
    raise AssertionError(f"点击 Commit 按钮后未提交，HEAD 仍为 {before}：\n{tui.screen_text()}")


def assert_not_committed(tui: vt.RealCroftPty, ws: Path, before: str, what: str) -> None:
    tui.pump(0.35)
    assert head(ws) == before, f"{what} 不应提交消息：\n{tui.screen_text()}"
    screen = tui.screen_text()
    assert "Committing" not in screen and "Committed:" not in screen, (
        f"{what} 后不应出现提交状态：\n{screen}"
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control COMMIT 消息框仅鼠标提交真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-scm-mouse-only-pty-") as ws_str:
        ws = Path(ws_str)
        (ws / ".home").mkdir()
        git(ws, "init", "-b", "main")
        git(ws, "config", "user.name", "Test")
        git(ws, "config", "user.email", "test@example.com")
        (ws / ".git" / "info" / "exclude").write_text(".home/\n")
        seed = ws / "seed.txt"
        seed.write_text("one\n")
        git(ws, "add", ".")
        git(ws, "commit", "-m", "init")
        seed.write_text("one\nchanged\n")
        initial = head(ws)

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=seed,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("seed.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("CHANGES", timeout=8.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            tui.pump(0.3)

            g = sr.geometry(tui)
            inner = g["inner"]
            msg = sr.need(g, "msg")
            left = g["left"]

            # 占位提示只说明 Enter 换行，不再显示 Enter commit 的快捷键提示。
            placeholder = inner[msg]
            assert "Message" in placeholder, f"消息框占位未显示：{placeholder!r}"
            low = placeholder.lower()
            assert "commit" not in low, f"占位提示不应再提 Enter 提交：{placeholder!r}"
            assert "newline" in low or "line" in low, (
                f"占位提示应显示 Enter 换行：{placeholder!r}"
            )

            # 真实点击消息框聚焦，输入 subject。
            col1 = left + 6
            sr.left_click(tui, col1, msg + 1)
            tui.send("subj", settle=0.15)
            assert "subj" in "\n".join(sr.geometry(tui)["inner"]), tui.screen_text()

            # Ctrl+Enter、Cmd+Enter（kitty CSI-u）与 xterm Ctrl+Enter 都不再提交/推送。
            tui.send(CTRL_ENTER, settle=0.25)
            assert_not_committed(tui, ws, initial, "Ctrl+Enter")
            tui.send(CMD_ENTER, settle=0.25)
            assert_not_committed(tui, ws, initial, "Cmd+Enter")
            tui.send(XTERM_CTRL_ENTER, settle=0.25)
            assert_not_committed(tui, ws, initial, "xterm Ctrl+Enter")

            # 普通 Enter、Shift+Enter（CSI-u）、kitty 裸 Enter，以及 Alt+Enter
            # 的 Meta 前缀 / kitty CSI-u / xterm modifyOtherKeys 都只插入换行。
            tui.send(ENTER, settle=0.2)
            tui.send("body", settle=0.15)
            tui.send(SHIFT_ENTER, settle=0.2)
            tui.send("tail", settle=0.15)
            tui.send(KITTY_ENTER, settle=0.2)
            tui.send("fourth", settle=0.15)
            tui.send(ALT_ENTER_META, settle=0.2)
            tui.send("meta", settle=0.15)
            tui.send(ALT_ENTER_KITTY, settle=0.2)
            tui.send("kitty", settle=0.15)
            tui.send(XTERM_ALT_ENTER, settle=0.2)
            tui.send("xterm", settle=0.15)
            tui.pump(0.4)
            assert_not_committed(tui, ws, initial, "Enter / Shift+Enter / Alt+Enter")

            # 消息共 7 行，6 行视口在光标贴底时显示最后 6 行；首行 subj
            # 由最终提交消息的完整断言验证。
            work = "\n".join(sr.geometry(tui)["inner"])
            for line in ("body", "tail", "fourth", "meta", "kitty", "xterm"):
                assert line in work, f"Enter 应换行并保留 {line!r}：\n{work}"

            # 输入多行消息后再按 Ctrl+Enter（kitty/xterm 编码）仍不提交。
            tui.send(CTRL_ENTER, settle=0.3)
            assert_not_committed(tui, ws, initial, "输入多行消息后的 Ctrl+Enter")
            tui.send(XTERM_CTRL_ENTER, settle=0.3)
            assert_not_committed(
                tui, ws, initial, "输入多行消息后的 xterm Ctrl+Enter"
            )

            # 只有鼠标点击 Commit 按钮才提交，提交消息包含所有换行内容。
            commit = sr.need(sr.geometry(tui), "commit")
            sr.left_click(tui, col1, commit + 1)
            new_head = wait_committed(tui, ws, initial)
            assert new_head != initial
            got = git(ws, "log", "-1", "--format=%B").strip()
            assert got == "subj\nbody\ntail\nfourth\nmeta\nkitty\nxterm", (
                f"鼠标点击提交的多行消息不符：{got!r}\n{tui.screen_text()}"
            )

            # 提交后清空消息框并恢复占位提示（反馈行会回显提交摘要，不能按整侧栏检查）。
            tui.pump(0.5)
            g_after = sr.geometry(tui)
            after_inner = g_after["inner"]
            msg_after = sr.need(g_after, "msg")
            commit_after = sr.need(g_after, "commit")
            box_after = "\n".join(after_inner[msg_after:commit_after])
            assert "Message" in box_after, f"提交后消息框应清空并显示占位：\n{box_after}"
            assert "subj" not in box_after, f"提交后不应残留消息内容：\n{box_after}"

            # 第二轮：命令行/输入仍不提交，点击按钮才提交。
            second_before = head(ws)
            seed.write_text("one\nchanged\nagain\n")
            tui.pump(0.5)
            g2 = sr.geometry(tui)
            msg2 = sr.need(g2, "msg")
            sr.left_click(tui, col1, msg2 + 1)
            tui.send("second", settle=0.15)
            tui.send(SHIFT_ENTER, settle=0.2)
            tui.send("line", settle=0.15)
            tui.send(CTRL_ENTER, settle=0.3)
            assert_not_committed(tui, ws, second_before, "第二轮 Ctrl+Enter")
            tui.send(XTERM_CTRL_ENTER, settle=0.3)
            assert_not_committed(tui, ws, second_before, "第二轮 xterm Ctrl+Enter")
            commit2 = sr.need(sr.geometry(tui), "commit")
            sr.left_click(tui, col1, commit2 + 1)
            wait_committed(tui, ws, second_before)
            got2 = git(ws, "log", "-1", "--format=%B").strip()
            assert got2 == "second\nline", f"第二轮提交消息不符：{got2!r}"

            # 回到编辑器再退出（Source Control 面板里的按键会当作消息编辑）。
            sr.left_click(tui, 90, 12)
            tui.pump(0.15)
            print(
                "真实 PTY 测试通过：Enter/Ctrl+Enter/Cmd+Enter 不提交，"
                "仅鼠标点击 Commit 按钮提交"
            )
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


if __name__ == "__main__":
    run()
