#!/usr/bin/env python3
"""COMMITS 图提交比较功能的真实 PTY 端到端测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* 没有选中 commit 时 Ctrl+点击（真实 SGR 鼠标字节）等同普通点击，只打开补丁；
* 右键菜单有 Compare with Working Tree / Select for Compare，且无基准时没有
  Compare with Selected；
* Compare with Working Tree 打开 `git diff <短 hash>`，包含暂存与未暂存的
  已跟踪文件修改，不包含未跟踪文件；
* Select for Compare 设置基准并高亮，不改选中行、不打开补丁；右键该基准
  commit 显示 Unselect for Compare，可取消选择并清除高亮；
* 右键其他 commit 出现 `Compare with Selected (<基准短 hash>)`，执行后打开
  `git diff <基准短 hash>..<右键短 hash>`，两个 commit 均高亮，基准保留可
  继续用于下一次比较；
* Ctrl+点击另一行立即以当前选中为左、点击行为右打开比较 diff，选中行不变，
  不打开第二行的补丁，选中行成为新的基准，点击行作次级高亮；普通点击
  （或 Ctrl+点击当前已选中行）清掉比较对象高亮但保留基准；
* Ctrl+点击当前已选中行不发比较，按普通点击处理。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/commit_compare_pty_test.py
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

CTRL_SHIFT_S = b"\x1b[115;6u"
BAR = "\u258e"  # ▎ 比较色条 / 选中行条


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


def make_repo(ws: Path) -> tuple[Path, dict[str, str]]:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    notes = ws / "notes.txt"

    notes.write_text("alpha\nbeta\n")
    git(ws, "add", "notes.txt")
    git(ws, "commit", "-m", "first commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\n")
    git(ws, "add", "notes.txt")
    git(ws, "commit", "-m", "second commit")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\nthird\n")
    git(ws, "add", "notes.txt")
    git(ws, "commit", "-m", "third commit")
    s3 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\nthird\nfourth\n")
    (ws / "extra.txt").write_text("keep\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "fourth commit")

    # 暂存与未暂存的已跟踪修改，以及一个未跟踪文件。
    (ws / "extra.txt").write_text("keep\nstaged-marker\n")
    git(ws, "add", "extra.txt")
    notes.write_text("alpha\nBETA\nsecond\nthird\nfourth\n")
    (ws / "untracked.txt").write_text("UNTRACKED_MARKER\n")

    return notes, {"first": s1, "second": s2, "third": s3}


def screen(tui: vt.RealCroftPty) -> list[str]:
    return tui.screen_text().splitlines()


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(
        f"等待超时：{what}\n当前屏幕：\n" + "\n".join(screen(tui))
    )


def sidebar_bounds(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def sidebar_row(tui: vt.RealCroftPty, needle: str) -> tuple[int, str]:
    """返回侧栏内含 needle 的屏幕行（0 起始 y）和整行文本。"""
    lines = screen(tui)
    left, right = sidebar_bounds(lines)
    for y, line in enumerate(lines):
        if needle in line[left : right + 1]:
            return y, line
    raise AssertionError(
        f"侧栏中找不到 {needle!r}：\n" + "\n".join(lines)
    )


def row_click_col(tui: vt.RealCroftPty, needle: str) -> tuple[int, str]:
    y, line = sidebar_row(tui, needle)
    idx = line.index(needle)
    return y, idx


def left_click(tui: vt.RealCroftPty, col1: int, row1: int) -> None:
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.3)


def right_click(tui: vt.RealCroftPty, col1: int, row1: int) -> None:
    tui.send(f"\x1b[<2;{col1};{row1}M\x1b[<2;{col1};{row1}m", settle=0.3)


def ctrl_click(tui: vt.RealCroftPty, col1: int, row1: int) -> None:
    # SGR：左键 button=0，Ctrl 修饰加 16。
    tui.send(f"\x1b[<16;{col1};{row1}M\x1b[<16;{col1};{row1}m", settle=0.3)


def click_commit(tui: vt.RealCroftPty, summary: str, ctrl: bool = False) -> None:
    y, idx = row_click_col(tui, summary)
    col1 = idx + 2
    row1 = y + 1
    if ctrl:
        ctrl_click(tui, col1, row1)
    else:
        left_click(tui, col1, row1)


def right_click_commit(tui: vt.RealCroftPty, summary: str) -> None:
    y, idx = row_click_col(tui, summary)
    right_click(tui, idx + 2, y + 1)


def click_menu_label(tui: vt.RealCroftPty, label: str) -> None:
    lines = screen(tui)
    for y, line in enumerate(lines):
        idx = line.find(label)
        if idx >= 0:
            left_click(tui, idx + 2, y + 1)
            return
    raise AssertionError(f"菜单项 {label!r} 不在屏幕上：\n" + "\n".join(lines))


def close_menu(tui: vt.RealCroftPty) -> None:
    tui.send(b"\x1b", settle=0.25)
    wait_for(tui, lambda s: "Compare with Working Tree" not in s, "关闭右键菜单")


def row_bg(tui: vt.RealCroftPty, summary: str) -> str:
    y, line = sidebar_row(tui, summary)
    idx = line.index(summary)
    return tui.cell_style(idx, y)[1]


def row_bar(tui: vt.RealCroftPty, summary: str) -> tuple[int, int, str, str] | None:
    """返回该行左侧色条 (屏幕列, 屏幕行, fg, bg)；没有色条时返回 None。"""
    y, line = sidebar_row(tui, summary)
    idx = line.find(BAR)
    if idx < 0:
        return None
    fg, bg = tui.cell_style(idx, y)
    return idx, y, fg, bg


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS 提交比较真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-compare-pty-") as ws_str:
        ws = Path(ws_str)
        notes, short = make_repo(ws)
        s1, s2, s3 = short["first"], short["second"], short["third"]
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for summary in ("first commit", "second commit", "third commit", "fourth commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.3)

            # 1. 无选中行时 Ctrl+点击第一行：等同普通点击，只打开补丁，
            #    不打开任何比较标签页。
            click_commit(tui, "first commit", ctrl=True)
            wait_for(
                tui,
                lambda s: f"Opened commit {s1}" in s,
                f"打开第一个 commit 的补丁（{s1}）",
            )
            scr = tui.screen_text()
            assert f"commit {s1}" in scr, f"应打开补丁标签 commit {s1}：\n{scr}"
            assert f"git diff {s1}" not in scr, (
                f"无选中行时 Ctrl+点击不应打开比较 diff：\n{scr}"
            )

            # 2. 右键菜单：无基准时只有 Compare with Working Tree 与
            #    Select for Compare，没有 Compare with Selected。
            right_click_commit(tui, "first commit")
            tui.wait_contains("Compare with Working Tree")
            tui.wait_contains("Select for Compare")
            scr = tui.screen_text()
            assert "Compare with Selected" not in scr, (
                f"没有比较基准时不应显示 Compare with Selected：\n{scr}"
            )

            # 3. Compare with Working Tree：打开 git diff <S1>，含暂存和未暂存
            #    的已跟踪修改，不含未跟踪文件。
            click_menu_label(tui, "Compare with Working Tree")
            label_wt = f"git diff {s1}"
            wait_for(
                tui,
                lambda s: label_wt in s and "BETA" in s and "staged-marker" in s,
                f"Compare with Working Tree 打开 {label_wt} 并显示暂存/未暂存修改",
            )
            scr = tui.screen_text()
            assert "UNTRACKED_MARKER" not in scr, (
                f"未跟踪文件不应包含在 git diff 中：\n{scr}"
            )
            assert "Showing git diff" in scr, f"状态栏应显示 Showing git diff：\n{scr}"

            # 4. Select for Compare（第二个 commit）：设置基准并高亮，不改选中行。
            click_commit(tui, "first commit")  # 先让第一行为主选中行
            wait_for(
                tui,
                lambda s: f"Opened commit {s1}" in s,
                "普通点击第一行打开补丁",
            )
            right_click_commit(tui, "second commit")
            tui.wait_contains("Select for Compare")
            assert "Compare with Selected" not in tui.screen_text()
            click_menu_label(tui, "Select for Compare")
            wait_for(
                tui,
                lambda s: f"Selected {s2} for compare" in s,
                "状态栏提示 Select for Compare",
            )
            assert row_bar(tui, "second commit") is not None, (
                "比较基准行应有左侧色条：\n" + tui.screen_text()
            )
            assert row_bar(tui, "third commit") is None, "普通行不应误加比较色条"

            # 右键基准 commit 本身：显示 Unselect for Compare（而非
            # Select for Compare），且不显示 Compare with Selected。
            right_click_commit(tui, "second commit")
            tui.wait_contains("Unselect for Compare")
            scr = tui.screen_text()
            assert "Select for Compare" not in scr, (
                f"已选为基准的 commit 不应再显示 Select for Compare：\n{scr}"
            )
            assert "Compare with Selected" not in scr, (
                f"右键基准 commit 本身时不应显示 Compare with Selected：\n{scr}"
            )

            # 点击 Unselect for Compare：清除基准高亮，右键恢复 Select for Compare。
            click_menu_label(tui, "Unselect for Compare")
            wait_for(
                tui,
                lambda s: f"Unselected {s2} for compare" in s,
                "状态栏提示 Unselect for Compare",
            )
            assert row_bar(tui, "second commit") is None, (
                "Unselect for Compare 应清除基准高亮：\n" + tui.screen_text()
            )
            right_click_commit(tui, "second commit")
            tui.wait_contains("Select for Compare")
            scr = tui.screen_text()
            assert "Unselect for Compare" not in scr, (
                f"取消选择后不应显示 Unselect for Compare：\n{scr}"
            )
            assert "Compare with Selected" not in scr, (
                f"取消选择后不应显示 Compare with Selected：\n{scr}"
            )
            close_menu(tui)

            # 重新 Select for Compare，供下面的 Compare with Selected 使用。
            right_click_commit(tui, "second commit")
            click_menu_label(tui, "Select for Compare")
            wait_for(
                tui,
                lambda s: f"Selected {s2} for compare" in s,
                "重新 Select for Compare",
            )
            assert row_bar(tui, "second commit") is not None, (
                "重新选择后基准行应恢复色条：\n" + tui.screen_text()
            )

            # 5. 右键第三个 commit：出现 Compare with Selected (S2)，执行后打开
            #    git diff <S2>..<S3>，两个 commit 都高亮，基准保留可继续比较。
            right_click_commit(tui, "third commit")
            label_cs = f"Compare with Selected ({s2})"
            tui.wait_contains(label_cs)
            click_menu_label(tui, label_cs)
            label_23 = f"git diff {s2}..{s3}"
            wait_for(
                tui,
                lambda s: label_23 in s and f"Showing {label_23}" in s and "third" in s,
                f"Compare with Selected 打开 {label_23} 并显示 third",
            )
            scr = tui.screen_text()
            anchor = row_bar(tui, "second commit")
            peer = row_bar(tui, "third commit")
            assert anchor is not None, f"基准行应保持高亮：\n{scr}"
            assert peer is not None, f"比较对象行应有左侧色条：\n{scr}"
            assert anchor[2] != peer[2], (
                f"基准与比较对象的色条颜色应可区分：anchor={anchor}, peer={peer}"
            )

            # 选中、比较（基准与对象共用的次级底色）与普通行底色互相区分。
            selected_bg = row_bg(tui, "first commit")
            anchor_bg = row_bg(tui, "second commit")
            peer_bg = row_bg(tui, "third commit")
            plain_bg = row_bg(tui, "fourth commit")
            assert anchor_bg == peer_bg, (
                "基准与比较对象应共用次级高亮底色："
                f"anchor={anchor_bg}, peer={peer_bg}\n{scr}"
            )
            assert selected_bg not in (anchor_bg, plain_bg), (
                "选中行底色应与比较行、普通行区分："
                f"selected={selected_bg}, anchor={anchor_bg}, plain={plain_bg}\n{scr}"
            )
            assert anchor_bg != plain_bg, (
                f"比较行底色应与普通行区分：anchor={anchor_bg}, plain={plain_bg}\n{scr}"
            )
            assert "+ third" in scr, f"git diff {s2}..{s3} 右侧应显示新增的 third：\n{scr}"

            # 比较完成后基准仍被选中：右键基准显示 Unselect for Compare，
            # 右键其他行仍显示 Compare with Selected (S2)。
            right_click_commit(tui, "second commit")
            tui.wait_contains("Unselect for Compare")
            scr = tui.screen_text()
            assert "Select for Compare" not in scr, (
                f"Compare with Selected 完成后基准仍应保持选中：\n{scr}"
            )
            assert "Compare with Selected" not in scr, (
                f"右键基准自身时不应显示 Compare with Selected：\n{scr}"
            )
            close_menu(tui)
            right_click_commit(tui, "third commit")
            tui.wait_contains(label_cs)
            close_menu(tui)

            # 6. 普通点击清掉 peer，保留基准；第一行仍为主选中行。
            click_commit(tui, "first commit")
            wait_for(
                tui,
                lambda s: f"Opened commit {s1}" in s,
                "普通点击第一行重新打开补丁",
            )
            assert row_bar(tui, "third commit") is None, (
                "普通点击应清掉比较对象的高亮：\n" + tui.screen_text()
            )
            assert row_bar(tui, "second commit") is not None, (
                "普通点击应保留比较基准的高亮：\n" + tui.screen_text()
            )

            # 7. Ctrl+点击第三行：以选中的第一行为左、第三行为右比较，选中不变，
            #    不打开第三行的补丁，第一行成为新的基准、第三行作次级高亮。
            click_commit(tui, "third commit", ctrl=True)
            label_13 = f"git diff {s1}..{s3}"
            wait_for(
                tui,
                lambda s: label_13 in s and f"Showing {label_13}" in s,
                f"Ctrl+点击打开 {label_13}",
            )
            scr = tui.screen_text()
            assert f"commit {s3}" not in scr, (
                f"Ctrl+点击不应打开第二个 commit 的补丁：\n{scr}"
            )
            anchor_bar = row_bar(tui, "first commit")
            peer_bar = row_bar(tui, "third commit")
            assert peer_bar is not None, "点击行应为次级高亮"
            assert anchor_bar is not None, "选中行作为新基准应有比较标记"
            assert row_bar(tui, "second commit") is None, "旧基准高亮应被替换"
            assert anchor_bar[2] != peer_bar[2], (
                f"基准与比较对象的色条颜色应可区分：anchor={anchor_bar}, peer={peer_bar}"
            )
            selected_bg = row_bg(tui, "first commit")
            peer_bg = row_bg(tui, "third commit")
            plain_bg = row_bg(tui, "second commit")
            assert peer_bg != plain_bg, (
                f"比较对象次级底色应与普通行区分：peer={peer_bg}, plain={plain_bg}\n{scr}"
            )
            assert selected_bg != peer_bg, (
                f"选中行应保持主高亮，点击行只作次级高亮：selected={selected_bg}, peer={peer_bg}\n{scr}"
            )

            # 8. Ctrl+点击当前已选中的同一行：不发比较，按普通点击处理，
            #    清掉比较对象（third）高亮，但保留作为基准的 first 高亮。
            click_commit(tui, "first commit", ctrl=True)
            wait_for(
                tui,
                lambda s: f"Opened commit {s1}" in s,
                "Ctrl+点击当前选中行按普通点击打开补丁",
            )
            scr = tui.screen_text()
            assert "Showing git diff" not in scr, (
                f"Ctrl+点击当前选中行不应发起比较：\n{scr}"
            )
            assert row_bar(tui, "third commit") is None, (
                "普通点击语义应清掉旧比较对象：\n" + scr
            )
            assert row_bar(tui, "first commit") is not None, (
                "作为基准的选中行应保留比较标记：\n" + scr
            )

            print("COMMITS 提交比较真实 PTY 测试通过！")
        finally:
            tui.quit_and_wait()


if __name__ == "__main__":
    run()
