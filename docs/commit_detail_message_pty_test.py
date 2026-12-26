#!/usr/bin/env python3
"""历史详情 COMMIT 消息框高度/悬浮全文与 COMMITS 方向键导航的真实 PTY 测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实键盘/鼠标路径验证：

* 长 commit 消息（远超旧的 6 行上限）在历史详情中默认按消息行数展开，所有
  消息行直接显示在只读消息框内；
* 拖动消息框下方分隔条可把框压缩到 1 行，也可拖到超过 6 行并利用下方空余
  空间；拖到最大时仍为 CHANGES 标题与至少一行文件保留空间；
* 只读消息框被压缩显示不全时，鼠标悬浮在框上显示的 tips 含全部消息行（不
  因框高或滚动截断）；
* COMMITS 中方向键（↑/↓、PageUp/PageDown、Home/End）移动选中后立即像鼠标
  点击一样更新 CHANGES 与 COMMIT，无需按 Enter；选中 commit 加载详情，选中
  working tree 行关闭详情回到工作区；覆盖 xterm CSI、SS3 与 kitty CSI-u
  方向键编码。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_detail_message_pty_test.py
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
import commit_detail_pty_test as cd  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
ESC = b"\x1b"
UP = b"\x1b[A"
DOWN = b"\x1b[B"
UP_SS3 = b"\x1bOA"
DOWN_SS3 = b"\x1bOB"
UP_KITTY = b"\x1b[57419u"
DOWN_KITTY = b"\x1b[57420u"
PAGE_UP = b"\x1b[5~"
PAGE_DOWN = b"\x1b[6~"
HOME = b"\x1b[H"
END = b"\x1b[F"

ROWS = 60
COLS = 160
BODY_LINES = [f"BODY-{i:02d}" for i in range(1, 11)]
OLD_SUBJECT = "OLD_SUBJECT"
MID_SUBJECT = "MID_SUBJECT"
NEW_SUBJECT = "NEW_SUBJECT"


def git(ws: Path, *args: str) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    return subprocess.run(
        [
            "git",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            *args,
        ],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def make_repo(ws: Path) -> dict[str, Path | str]:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    base = ws / "base.txt"
    mid = ws / "mid.txt"
    new = ws / "new.txt"

    base.write_text("base one\n")
    git(ws, "add", "base.txt")
    git(ws, "commit", "-m", OLD_SUBJECT, "-m", "\n".join(BODY_LINES))
    old_short = git(ws, "log", "-1", "--format=%h").strip()

    base.write_text("base one\nbase two\n")
    mid.write_text("mid\n")
    git(ws, "add", "-A")
    git(ws, "commit", "-m", MID_SUBJECT)
    mid_short = git(ws, "log", "-1", "--format=%h").strip()

    new.write_text("new\n")
    git(ws, "add", "-A")
    git(ws, "commit", "-m", NEW_SUBJECT)
    new_short = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区未暂存修改：working tree 视图的 CHANGES 有 base.txt。
    base.write_text("base one\nbase two\nworking\n")
    return {
        "base": base,
        "old_short": old_short,
        "mid_short": mid_short,
        "new_short": new_short,
    }


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def clear_tooltip(tui: vt.RealCroftPty) -> None:
    """把指针移到编辑器区域，关闭残留的 hover tips。"""
    tui.send(f"\x1b[<35;{COLS - 8};6M", settle=0.35)


def hover_message_box(tui: vt.RealCroftPty, g: dict) -> None:
    """把指针停在只读消息框的内容行上，等待显示完整消息 tips。"""
    splitter = g["splitter"]
    assert splitter is not None, f"找不到消息框分隔条：\n" + "\n".join(g["rows"])
    row1 = (splitter - 2) + 1
    col1 = g["left"] + 6
    tui.send(f"\x1b[<35;{col1};{row1}M", settle=0.05)


def assert_detail(
    tui: vt.RealCroftPty,
    short: str,
    subject: str,
    changes_path: str,
    what: str,
) -> None:
    """等待目标提交详情出现并验证 COMMIT 消息与 CHANGES 已更新（无需 Enter）。"""
    wait_for(
        tui,
        lambda s: f"Showing commit {short}" in s,
        what,
    )
    _header, msg_box, changes_box = cd.detail_parts(tui)
    assert subject in msg_box, (
        f"{what}：COMMIT 应立即更新为 {subject!r}，实际：\n{msg_box}"
    )
    assert changes_path in changes_box, (
        f"{what}：CHANGES 应立即列出 {changes_path!r}，实际：\n{changes_box}"
    )


def assert_working_view(tui: vt.RealCroftPty, what: str) -> None:
    """选中 working tree 行后详情关闭，恢复可编辑 COMMIT 与工作区 CHANGES。"""
    wait_for(
        tui,
        lambda s: "Showing working changes" in s and "Showing commit " not in s,
        what,
    )
    work = cd.sidebar_text(tui)
    assert "Message" in work, f"{what}：应恢复可编辑提交框（Message 占位）：\n{work}"
    assert "base.txt" in work, f"{what}：工作区 CHANGES 应显示 base.txt：\n{work}"


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMIT 消息框拖拽/悬浮全文与 COMMITS 方向键导航真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-msg-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        old_short = str(info["old_short"])
        mid_short = str(info["mid_short"])
        new_short = str(info["new_short"])
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=Path(info["base"]),
            config={"suppress_terminal_warning": True},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("base.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for summary in (OLD_SUBJECT, MID_SUBJECT, NEW_SUBJECT):
                tui.wait_contains(summary, timeout=8.0)
            tui.wait_contains("CHANGES", timeout=5.0)
            tui.pump(0.4)

            # 1. 点击长消息提交：默认高度应按消息行数展开，不封顶在旧的 6 行。
            cd.click_graph_commit(tui, OLD_SUBJECT)
            wait_for(
                tui,
                lambda s: f"Showing commit {old_short}" in s,
                "点击长消息提交进入详情",
            )
            _header, msg_box, changes_box = cd.detail_parts(tui)
            assert OLD_SUBJECT in msg_box, f"COMMIT 缺少标题行：\n{msg_box}"
            for line in BODY_LINES:
                assert line in msg_box, (
                    f"长消息默认应完整显示 {line!r}（不再封顶 6 行）：\n{msg_box}"
                )
            assert "base.txt" in changes_box, f"CHANGES 缺少 base.txt：\n{changes_box}"

            g0 = cd.detail_geometry(tui)
            assert g0["splitter"] is not None, g0["rows"]
            col1 = g0["left"] + 6

            # 2. 拖到最小 1 行：消息框折叠成仅显示第一行，后面正文不可见。
            clear_tooltip(tui)
            cd.drag_rows(tui, col1, g0["splitter"] + 1, 1)
            tui.pump(0.25)
            g1 = cd.detail_geometry(tui)
            assert g1["splitter"] is not None, g1["rows"]
            assert g1["splitter"] < g0["splitter"], (
                f"向上拖动后分隔条应上移：{g0['splitter']} -> {g1['splitter']}\n"
                + "\n".join(g1["rows"])
            )
            _h, msg_box, _c = cd.detail_parts(tui)
            assert OLD_SUBJECT in msg_box, f"1 行内容应仍显示标题行：\n{msg_box}"
            for line in BODY_LINES:
                assert line not in cd.sidebar_text(tui), (
                    f"缩到 1 行后 {line!r} 不应在消息框内可见：\n{cd.sidebar_text(tui)}"
                )

            # 3. 消息框显示不全时悬浮：tips 应显示所有消息行（不只框内可见行）。
            clear_tooltip(tui)
            hover_message_box(tui, g1)
            screen = wait_for(
                tui,
                lambda s: all(line in s for line in BODY_LINES)
                and OLD_SUBJECT in s,
                "悬浮只读消息框显示所有消息 tips",
                timeout=5.0,
            )
            for line in BODY_LINES:
                assert line in screen, f"悬浮 tips 缺少消息行 {line!r}：\n{screen}"
            # 把指针移回编辑器空白区，tips 关闭。
            clear_tooltip(tui)
            wait_for(
                tui,
                lambda s: all(line not in s for line in BODY_LINES),
                "移开指针后消息 tips 关闭",
            )

            # 4. 向下拖动：先拖到 9 行内容（超过旧的 6 行上限），再拖到极限，
            #    确认可利用下方空间且 CHANGES 标题与文件仍保留。
            g1 = cd.detail_geometry(tui)
            cd.drag_rows(
                tui,
                col1,
                g1["splitter"] + 1,
                g1["splitter"] + 1 + 8,
            )
            tui.pump(0.25)
            g2 = cd.detail_geometry(tui)
            assert g2["splitter"] is not None, g2["rows"]
            assert g2["splitter"] > g1["splitter"], (
                f"向下拖动后分隔条应下移：{g1['splitter']} -> {g2['splitter']}\n"
                + "\n".join(g2["rows"])
            )
            _h, msg_box, changes_box = cd.detail_parts(tui)
            # 9 行内容：标题、空行、BODY-01..BODY-07；旧的 6 行上限只到 BODY-04。
            assert "BODY-07" in msg_box, (
                f"拖动应能超过 6 行显示到 BODY-07：\n{msg_box}"
            )
            assert "BODY-08" not in cd.sidebar_text(tui), (
                "9 行高度下 BODY-08 不应在框内可见：\n" + cd.sidebar_text(tui)
            )
            assert "base.txt" in changes_box, f"CHANGES 应保留 base.txt：\n{changes_box}"

            # 拖到最大：超过最大限制被 clamp，但仍为 CHANGES 标题和一行文件留空间。
            g2 = cd.detail_geometry(tui)
            target_row1 = max(g2["splitter"] + 1, g2["commits"])
            cd.drag_rows(tui, col1, g2["splitter"] + 1, target_row1)
            tui.pump(0.25)
            g3 = cd.detail_geometry(tui)
            assert g3["changes"] is not None and g3["commits"] is not None, g3["rows"]
            _h, msg_box, changes_box = cd.detail_parts(tui)
            for line in BODY_LINES:
                assert line in msg_box, (
                    f"拖到最大后应完整显示所有消息 {line!r}：\n{msg_box}"
                )
            assert "base.txt" in changes_box, (
                f"拖到最大后 CHANGES 标题与文件仍应保留：\n{changes_box}"
            )

            # 再拖回最小 1 行。
            g3 = cd.detail_geometry(tui)
            cd.drag_rows(tui, col1, g3["splitter"] + 1, 1)
            tui.pump(0.25)
            for line in BODY_LINES:
                assert line not in cd.sidebar_text(tui), (
                    f"拖回 1 行后 {line!r} 不应可见：\n{cd.sidebar_text(tui)}"
                )

            # 5. COMMITS 方向键导航：退出详情后选中仍为 OLD；按 ↑ 到 MID、再到
            #    NEW 应立即更新 CHANGES 与 COMMIT，无需 Enter。
            clear_tooltip(tui)
            tui.send(ESC, settle=0.35)
            assert_working_view(tui, "Esc 退出长消息详情")
            # 重新点击 OLD 进入详情再 Esc，确保焦点落在 COMMITS（真实用户路径）。
            cd.click_graph_commit(tui, OLD_SUBJECT)
            wait_for(
                tui,
                lambda s: f"Showing commit {old_short}" in s,
                "方向键测试前重新聚焦 OLD",
            )
            tui.send(ESC, settle=0.3)
            assert_working_view(tui, "重新聚焦后 Esc 退出详情")

            tui.send(UP, settle=0.45)
            assert_detail(
                tui,
                mid_short,
                MID_SUBJECT,
                "mid.txt",
                "方向键 ↑ 从 OLD 到 MID 立即更新详情（CSI 编码）",
            )
            tui.send(UP_KITTY, settle=0.45)
            assert_detail(
                tui,
                new_short,
                NEW_SUBJECT,
                "new.txt",
                "方向键 ↑ 从 MID 到 NEW 立即更新详情（kitty CSI-u）",
            )
            tui.send(DOWN, settle=0.45)
            assert_detail(
                tui,
                mid_short,
                MID_SUBJECT,
                "mid.txt",
                "方向键 ↓ 从 NEW 到 MID 立即更新详情（CSI 编码）",
            )
            tui.send(DOWN_KITTY, settle=0.45)
            assert_detail(
                tui,
                old_short,
                OLD_SUBJECT,
                "base.txt",
                "方向键 ↓ 从 MID 到 OLD 立即更新详情（kitty CSI-u）",
            )
            tui.send(UP_KITTY, settle=0.45)
            assert_detail(
                tui,
                mid_short,
                MID_SUBJECT,
                "mid.txt",
                "方向键 ↑ 从 OLD 到 MID 立即更新详情（kitty CSI-u）",
            )
            tui.send(UP_SS3, settle=0.45)
            assert_detail(
                tui,
                new_short,
                NEW_SUBJECT,
                "new.txt",
                "方向键 ↑ 从 MID 到 NEW 立即更新详情（SS3 编码）",
            )
            tui.send(DOWN_SS3, settle=0.45)
            assert_detail(
                tui,
                mid_short,
                MID_SUBJECT,
                "mid.txt",
                "方向键 ↓ 从 NEW 到 MID 立即更新详情（SS3 编码）",
            )

            # 从最新提交 NEW 再按 ↑ 到固定 working tree 行：关闭详情回到工作区。
            tui.send(UP, settle=0.45)
            assert_detail(
                tui,
                new_short,
                NEW_SUBJECT,
                "new.txt",
                "方向键 ↑ 从 MID 到 NEW 立即更新详情",
            )
            tui.send(UP, settle=0.45)
            assert_working_view(tui, "方向键 ↑ 选到 working tree 行关闭详情")

            # 6. PageDown/PageUp、Home/End 导航同样立即更新/关闭详情。
            tui.send(PAGE_DOWN, settle=0.45)
            assert_detail(
                tui,
                old_short,
                OLD_SUBJECT,
                "base.txt",
                "PageDown 从 working tree 跳到最后提交并立即更新详情",
            )
            tui.send(PAGE_UP, settle=0.45)
            assert_working_view(tui, "PageUp 跳回 working tree 关闭详情")
            tui.send(END, settle=0.45)
            assert_detail(
                tui,
                old_short,
                OLD_SUBJECT,
                "base.txt",
                "End 选到最后提交并立即更新详情",
            )
            tui.send(HOME, settle=0.45)
            assert_working_view(tui, "Home 选到 working tree 关闭详情")
            tui.send(DOWN, settle=0.45)
            assert_detail(
                tui,
                new_short,
                NEW_SUBJECT,
                "new.txt",
                "从 working tree 按 ↓ 到最新提交立即更新详情",
            )

            # 边界：最新提交按 ↑ 到 working tree；在 working tree 再按 ↑
            # 选中不变，保持工作区视图。
            tui.send(UP, settle=0.45)
            assert_working_view(tui, "从最新提交按 ↑ 走到 working tree")
            tui.send(UP, settle=0.3)
            assert_working_view(tui, "working tree 行按 ↑ 保持工作区视图")

            print("真实 PTY 测试通过：COMMIT 拖拽/悬浮全文、方向键立即更新详情")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
