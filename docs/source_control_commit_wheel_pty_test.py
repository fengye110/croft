#!/usr/bin/env python3
"""Source Control COMMIT 消息框鼠标滚轮真实 PTY 测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘路径验证：

* 工作区可编辑 COMMIT 消息框里有多行消息时，鼠标滚轮悬停在消息框上滚动消息
  本身（覆盖 SGR、X10 和 rxvt 三种终端滚轮编码），而不是滚动 CHANGES 列表；
  CHANGES 列表内容在滚轮期间保持不变；
* 滚轮到达消息首尾时 clamp，不越界；滚轮后编辑字符会恢复让光标行可见；
* 滚轮在 CHANGES 列表上仍然正常滚动 CHANGES；
* 历史详情只读 COMMIT 消息框（压缩到 1 行后）也支持鼠标滚轮滚动消息、首尾
  clamp，并且不影响详情 CHANGES 列表；CHANGES 上的滚轮仍可滚动详情列表。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/source_control_commit_wheel_pty_test.py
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
import source_control_resize_pty_test as sr  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
SHIFT_ENTER = b"\x1b[13;2u"
ESC = b"\x1b"

HIST_SUBJECT = "HIST_SUBJECT"
SECOND_SUBJECT = "SECOND_SUBJECT"
HIST_BODY = [f"HIST-BODY-{i:02d}" for i in range(1, 13)]
WORK_LINES = [f"WORK-{i:02d}" for i in range(1, 15)]
OLD_COUNT = 30
ROWS = 44
COLS = 160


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


def make_repo(ws: Path) -> dict[str, str]:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    git(ws, "config", "user.name", "Test")
    git(ws, "config", "user.email", "test@example.com")
    (ws / ".git" / "info" / "exclude").write_text(".home/\n")

    history = ws / "history.txt"
    history.write_text("history one\n")
    for i in range(1, OLD_COUNT + 1):
        (ws / f"old_{i:02d}.txt").write_text(f"old {i}\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", HIST_SUBJECT, "-m", "\n".join(HIST_BODY))
    hist_short = git(ws, "log", "-1", "--format=%h").strip()

    history.write_text("history one\nhistory two\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", SECOND_SUBJECT)

    # 工作区改动：history.txt + old_01..old_30 全部修改，使 CHANGES 列表可滚动。
    history.write_text("history one\nhistory two\nworking\n")
    for i in range(1, OLD_COUNT + 1):
        (ws / f"old_{i:02d}.txt").write_text(f"old {i}\nworking\n")
    return {"history": str(history), "hist_short": hist_short}


def wheel_sgr(tui: vt.RealCroftPty, col1: int, row1: int, up: bool) -> None:
    """真实 SGR 鼠标滚轮事件：向上 64 / 向下 65（坐标 1-based）。"""
    button = 64 if up else 65
    tui.send(f"\x1b[<{button};{col1};{row1}M", settle=0.22)


def wheel_x10(tui: vt.RealCroftPty, col1: int, row1: int, up: bool) -> None:
    """旧式 X10 鼠标滚轮编码：ESC [ M <Cb+32> <Cx+32> <Cy+32>。"""
    cb = (64 if up else 65) + 32
    tui.send(bytes([0x1b, ord("["), ord("M"), cb, col1 + 32, row1 + 32]), settle=0.22)


def wheel_rxvt(tui: vt.RealCroftPty, col1: int, row1: int, up: bool) -> None:
    """rxvt 鼠标滚轮编码：ESC [ <Cb+32> ; Cx ; Cy M。"""
    cb = (64 if up else 65) + 32
    tui.send(f"\x1b[{cb};{col1};{row1}M", settle=0.22)


def work_inner(tui: vt.RealCroftPty) -> list[str]:
    lines = tui.screen_text().splitlines()
    return cd.inner_rows(lines)[2]


def work_text(tui: vt.RealCroftPty) -> str:
    return "\n".join(work_inner(tui))


def work_commits_y(tui: vt.RealCroftPty, top: int) -> int:
    inner = work_inner(tui)
    for y in range(top, len(inner)):
        if "COMMITS" in inner[y]:
            return y
    raise AssertionError(f"找不到 COMMITS 标题：\n" + "\n".join(inner))


def work_changes_box(tui: vt.RealCroftPty, changes_top: int) -> str:
    """CHANGES 区域（从固定屏幕行到 COMMITS 标题前）；列表滚动后标题可能滚出。"""
    inner = work_inner(tui)
    commits = work_commits_y(tui, changes_top)
    return "\n".join(inner[changes_top:commits])


def detail_rows(tui: vt.RealCroftPty) -> list[str]:
    lines = tui.screen_text().splitlines()
    return cd.inner_rows(lines)[2]


def detail_changes_box(tui: vt.RealCroftPty, changes_top: int, commits_y: int) -> str:
    rows = detail_rows(tui)
    return "\n".join(rows[changes_top:commits_y])


def detail_msg_line(tui: vt.RealCroftPty, msg_row: int) -> str:
    return detail_rows(tui)[msg_row]


def assert_lines(tui: vt.RealCroftPty, text: str, present: list[str], absent: list[str], what: str) -> None:
    for line in present:
        assert line in text, f"{what}：应显示 {line!r}：\n{tui.screen_text()}"
    for line in absent:
        assert line not in text, f"{what}：不应显示 {line!r}：\n{tui.screen_text()}"


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control COMMIT 消息框鼠标滚轮真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-scm-wheel-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        hist_short = info["hist_short"]
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=Path(info["history"]),
            config={"suppress_terminal_warning": True},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("history.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.7)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("CHANGES", timeout=8.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            tui.wait_contains(HIST_SUBJECT, timeout=8.0)
            # COMMITS 行较窄时第二提交摘要会在作者列前截断，等待其可显示前缀。
            tui.wait_contains(SECOND_SUBJECT[:12], timeout=8.0)
            tui.pump(0.35)

            g = sr.geometry(tui)
            inner = g["inner"]
            msg = sr.need(g, "msg")
            left = g["left"]
            col1 = left + 6
            msg_row1 = msg + 1
            changes_top = sr.need(g, "changes")

            changes_before = work_changes_box(tui, changes_top)
            assert "history.txt" in changes_before, (
                f"工作区 CHANGES 应显示 history.txt：\n{changes_before}"
            )
            assert "old_01.txt" in changes_before, (
                f"工作区 CHANGES 应显示 old_01.txt：\n{changes_before}"
            )
            assert "old_30.txt" not in changes_before, (
                f"工作区 CHANGES 应需要滚动：\n{changes_before}"
            )

            # 点击消息框，输入 14 行提交消息（Shift+Enter 换行）。默认框高 6 行，
            # 初始光标在最后一行，所以显示末尾 WORK-09..WORK-14。
            sr.left_click(tui, col1, msg_row1)
            for i, line in enumerate(WORK_LINES):
                if i:
                    tui.send(SHIFT_ENTER, settle=0.05)
                tui.send(line, settle=0.04)
            tui.pump(0.4)
            before_wheel = work_text(tui)
            assert "WORK-14" in before_wheel and "WORK-09" in before_wheel, (
                f"长消息初始应显示光标所在末尾几行：\n{before_wheel}"
            )
            assert "WORK-01" not in before_wheel, (
                f"长消息初始不应显示第一行：\n{before_wheel}"
            )
            # 消息框自动增长到 6 行后 CHANGES 区域起点下移，重新读取。
            changes_top = sr.need(sr.geometry(tui), "changes")
            changes_before = work_changes_box(tui, changes_top)

            # 滚轮向上 3 格（SGR / X10 / rxvt 三种编码各一次）：逐段显示更早的行。
            wheel_sgr(tui, col1, msg_row1, up=True)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-06", "WORK-11"], ["WORK-01", "WORK-14"], "SGR 上滚 3 行")
            assert work_changes_box(tui, changes_top) == changes_before, (
                f"消息框上滚轮不应滚动 CHANGES：\n{work_changes_box(tui, changes_top)}"
            )

            wheel_x10(tui, col1, msg_row1, up=True)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-03", "WORK-08"], ["WORK-01", "WORK-09"], "X10 上滚 3 行")
            assert work_changes_box(tui, changes_top) == changes_before, "X10 滚轮不应滚动 CHANGES"

            wheel_rxvt(tui, col1, msg_row1, up=True)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-01", "WORK-06"], ["WORK-07", "WORK-14"], "rxvt 上滚到顶")
            assert work_changes_box(tui, changes_top) == changes_before, "rxvt 滚轮不应滚动 CHANGES"

            # 到顶后再上滚仍停在顶部。
            wheel_sgr(tui, col1, msg_row1, up=True)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-01", "WORK-06"], ["WORK-14"], "上滚越界 clamp")
            assert work_changes_box(tui, changes_top) == changes_before

            # 向下滚：SGR/X10/rxvt 每格 3 行，最终回到末尾。
            wheel_sgr(tui, col1, msg_row1, up=False)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-04", "WORK-09"], ["WORK-01", "WORK-14"], "SGR 下滚 3 行")
            assert work_changes_box(tui, changes_top) == changes_before

            wheel_x10(tui, col1, msg_row1, up=False)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-07", "WORK-12"], ["WORK-01", "WORK-13"], "X10 下滚 3 行")
            assert work_changes_box(tui, changes_top) == changes_before

            wheel_rxvt(tui, col1, msg_row1, up=False)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-09", "WORK-14"], ["WORK-01", "WORK-06"], "rxvt 下滚到底")
            assert work_changes_box(tui, changes_top) == changes_before

            wheel_sgr(tui, col1, msg_row1, up=False)
            text = work_text(tui)
            assert_lines(tui, text, ["WORK-09", "WORK-14"], ["WORK-01"], "下滚越界 clamp")
            assert work_changes_box(tui, changes_top) == changes_before

            # 滚回顶部后编辑一个字符：光标重新可见，跳到末尾并显示 WORK-14Q。
            for _ in range(3):
                wheel_sgr(tui, col1, msg_row1, up=True)
            assert "WORK-01" in work_text(tui), f"应已滚回顶部：\n{work_text(tui)}"
            tui.send("Q", settle=0.3)
            text = work_text(tui)
            assert "WORK-14Q" in text, f"编辑字符后光标行应重新可见：\n{text}"
            assert "WORK-01" not in text, f"编辑后应跟随光标到末尾：\n{text}"
            assert work_changes_box(tui, changes_top) == changes_before, "编辑字符不应改变 CHANGES"

            # 指针移到 CHANGES 列表上滚轮：CHANGES 本身仍会正常滚动，然后滚回顶部。
            changes_row1 = changes_top + 2
            wheel_sgr(tui, col1, changes_row1, up=False)
            wheel_sgr(tui, col1, changes_row1, up=False)
            moved = work_changes_box(tui, changes_top)
            assert moved != changes_before, (
                f"CHANGES 列表上滚轮应滚动列表：\n{moved}"
            )
            for _ in range(8):
                wheel_sgr(tui, col1, changes_row1, up=True)
            assert work_changes_box(tui, changes_top) == changes_before, (
                f"向上滚回应恢复 CHANGES 顶部：\n{work_changes_box(tui, changes_top)}"
            )

            # 点击历史提交进入详情：只读消息框默认按消息行数展开，先拖到 1 行。
            cd.click_graph_commit(tui, HIST_SUBJECT)
            deadline = time.monotonic() + 8.0
            while time.monotonic() < deadline:
                tui.pump(0.05)
                if f"Showing commit {hist_short}" in tui.screen_text():
                    break
            else:
                raise AssertionError(f"点击 {HIST_SUBJECT} 未进入详情：\n{tui.screen_text()}")

            dg = cd.detail_geometry(tui)
            assert dg["splitter"] is not None, dg["rows"]
            cd.drag_rows(tui, col1, dg["splitter"] + 1, 1)
            tui.pump(0.3)
            dg = cd.detail_geometry(tui)
            assert dg["splitter"] is not None, dg["rows"]
            rows = detail_rows(tui)
            # 1 行只读框的内容行：COMMIT 标题与分割条之间包含 HIST_SUBJECT 的行。
            msg_row = next(
                (
                    y
                    for y in range(dg["commit_header"] + 1, dg["splitter"])
                    if HIST_SUBJECT in rows[y]
                ),
                None,
            )
            assert msg_row is not None, (
                f"1 行只读框应显示标题 {HIST_SUBJECT!r}：\n" + "\n".join(rows)
            )
            msg_line = detail_msg_line(tui, msg_row)
            assert "HIST-BODY-01" not in msg_line, (
                f"1 行只读框不应显示正文：{msg_line!r}"
            )
            detail_changes_top = dg["changes"]
            detail_commits_y = dg["commits"]
            detail_changes_before = detail_changes_box(
                tui, detail_changes_top, detail_commits_y
            )
            assert "history.txt" in detail_changes_before, (
                f"详情 CHANGES 应显示 history.txt：\n{detail_changes_before}"
            )
            assert "old_30.txt" not in detail_changes_before, (
                f"详情 CHANGES 应需要滚动：\n{detail_changes_before}"
            )

            content_col1 = dg["left"] + 6
            content_row1 = msg_row + 1

            # 向下 SGR 滚 3 行：只读框 1 行可见，行 index 3 = HIST-BODY-02。
            wheel_sgr(tui, content_col1, content_row1, up=False)
            box = detail_msg_line(tui, msg_row)
            assert "HIST-BODY-02" in box and HIST_SUBJECT not in box, (
                f"详情 SGR 下滚 3 行应显示 HIST-BODY-02：{box!r}"
            )
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            ), (
                "详情只读框滚轮不应滚动 CHANGES：\n"
                + detail_changes_box(tui, detail_changes_top, detail_commits_y)
            )

            # X10 / rxvt 继续向下：依次 BODY-05、BODY-08；再滚到底 BODY-12。
            wheel_x10(tui, content_col1, content_row1, up=False)
            box = detail_msg_line(tui, msg_row)
            assert "HIST-BODY-05" in box, f"详情 X10 下滚应显示 HIST-BODY-05：{box!r}"
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            )

            wheel_rxvt(tui, content_col1, content_row1, up=False)
            box = detail_msg_line(tui, msg_row)
            assert "HIST-BODY-08" in box, f"详情 rxvt 下滚应显示 HIST-BODY-08：{box!r}"
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            )

            for _ in range(4):
                wheel_sgr(tui, content_col1, content_row1, up=False)
            box = detail_msg_line(tui, msg_row)
            assert "HIST-BODY-12" in box and HIST_SUBJECT not in box, (
                f"详情下滚到底应显示 HIST-BODY-12：{box!r}"
            )
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            )

            # 向上滚回顶部：SGR 每格 3 行，回到 HIST_SUBJECT。
            for _ in range(6):
                wheel_sgr(tui, content_col1, content_row1, up=True)
            box = detail_msg_line(tui, msg_row)
            assert HIST_SUBJECT in box and "HIST-BODY-12" not in box, (
                f"详情上滚到顶应显示 HIST_SUBJECT：{box!r}"
            )
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            )

            # 详情 CHANGES 上的滚轮仍能滚动列表。
            changes_row1 = detail_changes_top + 2
            wheel_sgr(tui, content_col1, changes_row1, up=False)
            wheel_sgr(tui, content_col1, changes_row1, up=False)
            moved = detail_changes_box(tui, detail_changes_top, detail_commits_y)
            assert moved != detail_changes_before, (
                f"详情 CHANGES 列表上滚轮应滚动：\n{moved}"
            )
            for _ in range(8):
                wheel_sgr(tui, content_col1, changes_row1, up=True)
            assert (
                detail_changes_box(tui, detail_changes_top, detail_commits_y)
                == detail_changes_before
            ), (
                "详情 CHANGES 向上滚回应恢复顶部：\n"
                + detail_changes_box(tui, detail_changes_top, detail_commits_y)
            )

            # Esc 回到工作区视图，再点击编辑器以便正常退出。
            tui.send(ESC, settle=0.4)
            assert "Showing working changes" in tui.screen_text(), tui.screen_text()

            print(
                "真实 PTY 测试通过：工作区与详情 COMMIT 消息框支持鼠标滚轮滚动消息"
                "（SGR/X10/rxvt），不滚动 CHANGES"
            )
            sr.left_click(tui, COLS - 20, 12)
            tui.pump(0.15)
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


if __name__ == "__main__":
    run()
