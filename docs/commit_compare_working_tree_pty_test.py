#!/usr/bin/env python3
"""Compare with Working Tree 的真实 PTY 端到端测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* 右键 COMMITS 中的 commit 选择 Compare with Working Tree 后，进入 Source
  Control 的历史详情态（不打开 `git diff <短 hash>` 整份标签）：COMMIT 只读
  显示该 commit 的 message，CHANGES 列出该 commit 与 working tree 的差异文件
  （包含暂存与未暂存的已跟踪修改，不包含未跟踪文件），状态栏显示
  `Showing changes <短 hash>..working tree`；
* 详情消息区只读：点击后输入字符不改变 message、不触发提交；
* 点击 CHANGES 中的文件打开 side-by-side diffview：左栏是该 commit 的版本
  （`<文件名> @ <短 hash>`），右栏是 working 目录中的同路径文件
  （`<文件名> @ working tree`）；
* 右侧 working 文件可编辑：在 diff 右栏点击行按 `Enter` 打开 working 文件，
  编辑并保存后 diff 自动刷新为新内容；
* 左侧有、右侧缺失的文件：点击 CHANGES 文件打开右侧为空（0 字节）的 diff，
  点击 diff 主体缝隙的 `→`（Revert hunk）会在 working tree 中递归创建缺失
  的父目录与文件，并写回左侧内容；
* `Esc` 退出详情回到工作区 CHANGES 与可编辑提交区。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/commit_compare_working_tree_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_detail_pty_test as cd  # noqa: E402

ALT_J = b"\x1bj"
ALT_K = b"\x1bk"
LEFT_ICON = "\u25e7"  # ◧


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


def make_repo(ws: Path) -> dict:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    notes = ws / "notes.txt"
    gone = ws / "gone/deep/removed.txt"
    gone.parent.mkdir(parents=True)
    notes.write_text("alpha\nbeta\n")
    gone.write_text("removed line\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "first commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\n")
    (ws / "extra.txt").write_text("keep\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "second commit")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区状态：
    # * extra.txt 暂存修改；
    # * notes.txt 未暂存修改；
    # * gone/deep/removed.txt 连同整个 gone 目录在 working tree 中删除；
    # * untracked.txt 未跟踪，不应出现在 Compare with Working Tree 的 CHANGES。
    (ws / "extra.txt").write_text("keep\nstaged-marker\n")
    git(ws, "add", "extra.txt")
    notes.write_text("alpha\nBETA\nsecond\n")
    gone.unlink()
    gone.parent.rmdir()
    gone.parent.parent.rmdir()
    (ws / "untracked.txt").write_text("UNTRACKED_MARKER\n")
    return {
        "notes": notes,
        "gone": gone,
        "extra": ws / "extra.txt",
        "s1": s1,
        "s2": s2,
    }


def editor_text(tui: vt.RealCroftPty) -> str:
    """编辑器区域（侧栏右侧）的屏幕文本。"""
    lines = tui.screen_text().splitlines()
    _, right = cd.sidebar_geometry(lines)
    return "\n".join(line[right + 1 :] for line in lines)


def click_cell(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.4) -> None:
    tui.send(
        f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m",
        settle=settle,
    )


def click_editor_needle(tui: vt.RealCroftPty, needle: str, settle: float = 0.4) -> None:
    """点击编辑器区域（侧栏右侧）中第一次出现 needle 的单元格。"""
    lines = tui.screen_text().splitlines()
    _, right = cd.sidebar_geometry(lines)
    for y, line in enumerate(lines):
        idx = line.find(needle, right + 1)
        if idx >= 0:
            click_cell(tui, idx + 1, y + 1, settle=settle)
            return
    raise AssertionError(f"编辑器区域找不到 {needle!r}：\n" + "\n".join(lines))


def click_first_seam_revert(tui: vt.RealCroftPty) -> None:
    """点击 diff 主体第一处缝隙 `→`（左 hunk 写回右侧 working 文件）。"""
    lines = tui.screen_text().splitlines()
    _, right = cd.sidebar_geometry(lines)
    icon_row = next((y for y, line in enumerate(lines) if LEFT_ICON in line), None)
    assert icon_row is not None, "找不到 diff 标题栏：\n" + "\n".join(lines)
    for y in range(icon_row + 1, len(lines)):
        i = lines[y].find("\u2192", right + 1)
        if i >= 0:
            click_cell(tui, i + 1, y + 1, settle=0.6)
            return
    raise AssertionError("找不到 diff 主体的 → 按钮：\n" + "\n".join(lines))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Compare with Working Tree 真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-compare-wt-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        notes = info["notes"]
        gone = info["gone"]
        s1, s2 = info["s1"], info["s2"]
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
            tui.send(cd.CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for summary in ("first commit", "second commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.4)

            # 1. 右键第二提交 -> Compare with Working Tree：进入详情，不打开
            #    整份 `git diff <短 hash>` 标签。
            cd.right_click_commit(tui, "second commit")
            tui.wait_contains("Compare with Working Tree")
            cd.click_menu_label(tui, "Compare with Working Tree")
            cd.wait_for(
                tui,
                lambda s: f"Showing changes {s2}..working tree" in s,
                f"Compare with Working Tree 进入详情 {s2}..working tree",
            )
            assert f"git diff {s2}" not in cd.tab_bar(tui), (
                f"Compare with Working Tree 不应再打开整份 git diff 标签：\n{cd.tab_bar(tui)}"
            )
            assert "Showing git diff" not in tui.screen_text(), (
                "不应显示旧版 Showing git diff 状态：\n" + tui.screen_text()
            )
            _, msg_box, changes_box = cd.detail_parts(tui)
            assert "second commit" in msg_box, (
                f"COMMIT 应只读显示第二提交 message：\n{msg_box}"
            )
            for needle in ("notes.txt", "extra.txt", "removed.txt"):
                assert needle in changes_box, (
                    f"CHANGES 应列出与 working tree 的差异文件 {needle!r}：\n{changes_box}"
                )
            assert "untracked.txt" not in changes_box, (
                f"未跟踪文件不应出现在 CHANGES：\n{changes_box}"
            )

            # 2. 只读 message：点击消息区后输入字符不改变 message、不触发提交。
            lines = tui.screen_text().splitlines()
            _, _, rows = cd.inner_rows(lines)
            msg_row = next(
                (y for y, row in enumerate(rows) if "second commit" in row and "▾" not in row),
                None,
            )
            assert msg_row is not None, "找不到详情消息行：\n" + "\n".join(rows)
            cd.click_sidebar_at(tui, msg_row, rows[msg_row].find("second commit"))
            tui.send("XYZ", settle=0.3)
            tui.pump(0.2)
            header2, msg_box2, _ = cd.detail_parts(tui)
            assert "second commit" in msg_box2 and "XYZ" not in msg_box2, (
                f"详情 COMMIT 只读，不得被输入改写：\n{msg_box2}"
            )
            assert f"Showing changes {s2}..working tree" in tui.screen_text(), (
                "只读消息区输入不应触发提交或改写状态：\n" + tui.screen_text()
            )

            # 3. 点击 CHANGES 的 notes.txt 打开 diffview：左 = 提交版本，
            #    右 = working tree 文件。
            cd.click_detail_change(tui, "notes.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s2}..working tree" in s,
                "点击 notes.txt 打开 commit ↔ working diffview",
            )
            tui.pump(0.3)
            assert f"notes.txt @ {s2} \u2194 notes.txt @ working tree" in cd.tab_bar(tui), (
                f"标签栏应显示左右标题：\n{cd.tab_bar(tui)}"
            )
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"notes.txt @ {s2}" in diff_header
                and "notes.txt @ working tree" in diff_header
            ), "diff 标题栏左右应分别显示提交短 hash 与 working tree：\n" + diff_header
            editor = editor_text(tui)
            assert "alpha" in editor and "BETA" in editor and "second" in editor, (
                f"diff 应显示提交版本与 working 文件内容：\n{editor}"
            )
            assert f"git diff {s2}" not in cd.tab_bar(tui), cd.tab_bar(tui)

            # 4. 右侧 working 文件可编辑：点击右栏 BETA 行按 Enter 打开 working
            #    文件，进入 Insert 修改并保存；回到 diff 后右侧自动刷新为新内容。
            click_editor_needle(tui, "BETA")
            tui.send(b"\r", settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "notes.txt:" in s,
                "在 diff 右栏按 Enter 打开可编辑的 working 文件",
            )
            tui.send("i", settle=0.25)
            cd.wait_for(tui, lambda s: "INSERT" in s, "working 文件进入 Insert")
            tui.send("EDIT-", settle=0.2)
            tui.send(b"\x1b", settle=0.25)
            tui.ex("w", wait=0.6)
            tui.pump(0.3)
            saved = notes.read_text()
            assert "EDIT-BETA" in saved, (
                f"右侧打开的 working 文件应可编辑并保存：\n{saved}"
            )
            # 回到 diff 标签，右侧应自动刷新为保存后的内容。
            tui.send(ALT_J, settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "EDIT-BETA" in s
                and f"notes.txt @ {s2}" in s
                and "notes.txt @ working tree" in s,
                "保存 working 文件后 diff 自动刷新",
            )

            # 5. 左侧有、右侧没有（working 删除整个 gone 目录）：点击 CHANGES
            #    文件打开右侧为空的 diff，点击缝隙 →（Revert hunk）递归创建
            #    缺失目录与文件并写回左侧内容。
            assert not gone.exists() and not (ws / "gone").exists(), (
                "测试前置：gone 目录应在 working tree 中不存在"
            )
            cd.click_detail_change(tui, "removed.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing gone/deep/removed.txt @ {s2}..working tree" in s,
                "点击 removed.txt 打开 commit ↔ working 空文件 diff",
            )
            tui.pump(0.3)
            assert (
                f"removed.txt @ {s2} \u2194 removed.txt @ working tree"
                in cd.tab_bar(tui)
            ), f"缺失右侧文件的 diff 标签应显示左右标题：\n{cd.tab_bar(tui)}"
            editor = editor_text(tui)
            assert "removed line" in editor, (
                f"左侧应显示提交中的 removed line：\n{editor}"
            )
            assert "\u2192" in editor, (
                f"左侧有、右侧没有时应绘制 → Revert hunk 按钮：\n{editor}"
            )
            click_first_seam_revert(tui)
            cd.wait_for(
                tui,
                lambda s: "Reverted hunk in removed.txt" in s,
                "点击 → 写回缺失的 working 文件",
            )
            deadline = Path(gone)
            assert deadline.exists(), (
                "Revert hunk 应在 working tree 中创建缺失文件：\n" + tui.screen_text()
            )
            assert deadline.read_text() == "removed line\n", (
                f"新创建的 working 文件内容应等于左侧 hunk：\n{deadline.read_text()!r}"
            )

            # 6. 点击侧栏聚焦 Source Control 后按 Esc 退出详情，回到工作区
            #    CHANGES 与可编辑提交区。
            cd.click_sidebar_needle(tui, "second commit")
            tui.send(b"\x1b", settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "Esc 退出 Compare with Working Tree 详情",
            )
            work = cd.sidebar_text(tui)
            assert "Message" in work and "untracked.txt" in work, (
                f"退出详情后应恢复工作区提交框与 CHANGES：\n{work}"
            )

            print("Compare with Working Tree 真实 PTY 测试通过！")
        finally:
            tui.quit_and_wait()


if __name__ == "__main__":
    run()
