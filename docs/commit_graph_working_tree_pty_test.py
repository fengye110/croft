#!/usr/bin/env python3
"""COMMITS 顶部 working tree 行的真实 PTY 端到端测试。

用最新构建的 croft 二进制在真实伪终端里验证：

* COMMITS 第一行永远显示 `working tree`（位于 COMMITS 标题下方、所有 commit
  之前），空工作区/刷新后和最旧的提交之后也保持；
* 点击 `working tree` 行回到工作区视图：COMMIT 是可编辑提交框（带 Commit
  按钮），CHANGES 显示当前 working tree 相对 HEAD 的改动；可以输入提交信息并
  提交，提交后新 commit 出现在 COMMITS 里且 `working tree` 仍是第一行；
* 先点击某个 commit、再 Ctrl+点击 `working tree`：进入 commit ↔ working tree
  的比较详情（`Showing changes <commit>..working tree`），CHANGES 显示两者
  差异，点击文件打开左为 commit 版本、右为 working tree 文件的 diffview；
* 先点击 `working tree`、再 Ctrl+点击某个 commit：结果方向忽略点击顺序，
  commit 仍在左、working tree 仍在右（状态、标签与 diff 左右标题一致）；
* 键盘路径：选中 commit 后按 Up 移到 working tree 行、Enter 退出详情回到
  可编辑工作区；选中 working tree 后按 Down 进入最新 commit。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/commit_graph_working_tree_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_detail_pty_test as cd  # noqa: E402
import source_control_resize_pty_test as sr  # noqa: E402

BAR = "\u258e"  # ▎ 选中/比较色条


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
    git(ws, "config", "user.name", "Test")
    git(ws, "config", "user.email", "test@example.com")
    notes = ws / "notes.txt"
    base = ws / "base.txt"
    notes.write_text("alpha\nbeta\n")
    base.write_text("base\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "base commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    base.write_text("base\nsecond\n")
    git(ws, "commit", "-qam", "second commit")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区只有未暂存的已跟踪修改与未跟踪文件：普通 Commit 走 `git commit -am`
    # 提交全部已跟踪修改，未跟踪文件保留、不参与提交。
    notes.write_text("alpha\nBETA\n")
    (ws / "untracked.txt").write_text("UNTRACKED_MARKER\n")
    return {
        "notes": notes,
        "base": base,
        "s1": s1,
        "s2": s2,
    }


def graph_lines(tui: vt.RealCroftPty) -> tuple[int, list[str]]:
    """返回 (COMMITS 标题所在行下标, 侧栏内部各行文本)。"""
    lines = tui.screen_text().splitlines()
    _, _, rows = cd.inner_rows(lines)
    header = next(
        (y for y, row in enumerate(rows) if "COMMITS" in row),
        None,
    )
    assert header is not None, "找不到 COMMITS 标题：\n" + "\n".join(rows)
    return header, rows


def graph_row_bar(tui: vt.RealCroftPty, needle: str) -> tuple[int, int, str, str] | None:
    """返回 COMMITS 图内含 needle 的行左侧色条 (列, 行, fg, bg)。"""
    lines = tui.screen_text().splitlines()
    left, right, rows = cd.inner_rows(lines)
    header, _ = graph_lines(tui)
    for y in range(header + 1, len(rows)):
        if needle not in rows[y]:
            continue
        seg = lines[y][left : right + 1]
        pos = seg.find(BAR)
        if pos < 0:
            return None
        idx = left + pos
        fg, bg = tui.cell_style(idx, y)
        return idx, y, fg, bg
    raise AssertionError(f"COMMITS 中找不到 {needle!r}：\n" + "\n".join(rows))


def click_message_box(tui: vt.RealCroftPty) -> None:
    lines = tui.screen_text().splitlines()
    _, _, rows = cd.inner_rows(lines)
    for y, row in enumerate(rows):
        idx = row.find("Message")
        if idx >= 0:
            cd.click_sidebar_at(tui, y, idx)
            return
    raise AssertionError("工作区找不到可编辑的 Message 输入框：\n" + "\n".join(rows))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS working tree 行真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-graph-working-tree-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        notes = info["notes"]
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
            for summary in ("base commit", "second commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.4)

            # 1. COMMITS 第一行固定在标题下，显示 working tree；下一行才是最新
            #    的 commit（second commit）。
            header, rows = graph_lines(tui)
            first_row = next((y for y in range(header + 1, len(rows)) if rows[y].strip()), None)
            assert first_row is not None, "COMMITS 下没有内容行：\n" + "\n".join(rows)
            assert "working tree" in rows[first_row], (
                f"COMMITS 第一行应为 working tree：{rows[first_row]!r}\n" + "\n".join(rows)
            )
            assert "second commit" not in rows[first_row], rows[first_row]
            # 字符回退下每项占两行（节点行 + 连线行）：working tree 之后先是
            # 连线行，再下一行才是最新 commit 节点行。
            assert "second commit" in rows[first_row + 2], (
                f"working tree 下一项应是最新 commit：{rows[first_row + 2]!r}\n"
                + "\n".join(rows)
            )

            # 2. 进入某 commit 详情后点击 working tree 行：回到工作区视图，COMMIT
            #    变为可编辑输入框 + Commit 按钮，CHANGES 显示工作区相对 HEAD 的改动。
            cd.click_graph_commit(tui, "second commit")
            cd.wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "点击第二提交进入详情",
            )
            assert "✓ Commit" not in cd.sidebar_text(tui), (
                "commit 详情的 COMMIT 应为只读：\n" + cd.sidebar_text(tui)
            )
            cd.click_graph_commit(tui, "working tree")
            cd.wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "点击 working tree 行回到工作区提交视图",
            )
            work = cd.sidebar_text(tui)
            assert "Message" in work, f"工作区应显示可编辑 Message 输入框：\n{work}"
            for needle in ("notes.txt", "untracked.txt"):
                assert needle in work, f"工作区 CHANGES 缺少 {needle!r}：\n{work}"

            # 3. 在工作区提交框设置 message 并点击 ✓ Commit 按钮提交（Enter 只
            #    换行，不再提交）：提交全部已跟踪改动，未跟踪文件保留；新 commit
            #    出现在 COMMITS 顶部，working tree 仍固定第一行。
            click_message_box(tui)
            tui.send("worktree commit", settle=0.3)
            tui.pump(0.2)
            assert "worktree commit" in cd.sidebar_text(tui), (
                "工作区 COMMIT 输入框应可设置提交信息：\n" + cd.sidebar_text(tui)
            )
            g = sr.geometry(tui)
            commit_row = sr.need(g, "commit")
            sr.left_click(tui, g["left"] + 6, commit_row + 1)
            cd.wait_for(
                tui,
                lambda s: "Committed:" in s,
                "工作区输入 message 后点击 Commit 按钮提交",
            )
            # 默认 32 列侧栏下新提交行摘要会被右侧的提交人/short hash 列截断
            # 为 `worktree commi`：先取 s3，再等新提交（短 hash 或截断摘要）
            # 进入 COMMITS 图，避免依赖其他区域仍出现完整 message 文本。
            s3 = git(ws, "rev-parse", "--short", "HEAD").strip()
            cd.wait_for(
                tui,
                lambda s: "COMMITS" in s and (s3 in s or "worktree commi" in s),
                f"提交后新 commit {s3} 出现在 COMMITS",
            )
            assert git(ws, "log", "-1", "--format=%s").strip() == "worktree commit"
            assert "base\nsecond\n" == info["base"].read_text()
            assert notes.read_text() == "alpha\nBETA\n", "已跟踪修改应随提交写入"
            porcelain = git(ws, "status", "--porcelain")
            assert "?? untracked.txt" in porcelain, porcelain
            assert "notes.txt" not in porcelain and "base.txt" not in porcelain, porcelain
            header, rows = graph_lines(tui)
            first_row = next((y for y in range(header + 1, len(rows)) if rows[y].strip()), None)
            assert first_row is not None and "working tree" in rows[first_row], (
                "提交后 working tree 仍应是 COMMITS 第一行：\n" + "\n".join(rows)
            )
            assert s3 in rows[first_row + 2] and "working tree" not in rows[first_row + 2], (
                "提交后最新 commit 应紧接在 working tree 下方（双行几何的节点行，"
                "摘要可被右侧短 hash 列截断）：\n"
                + "\n".join(rows)
            )

            # 再次修改工作区，供下面的 commit ↔ working tree 比较使用。
            notes.write_text("alpha\nGAMMA\n")
            # 等文件监视器完成外部改动重载，避免它随后覆盖详情状态栏。
            cd.wait_for(
                tui,
                lambda s: "Reloaded notes.txt" in s or "GAMMA" in s,
                "文件改动后工作区刷新",
            )
            tui.pump(0.4)

            # 4. 选中某 commit 后 Ctrl+点击 working tree：进入比较详情（commit 左、
            #    working tree 右），COMMIT 只读、CHANGES 列差异，文件 diff 左右标题
            #    分别是 commit 版本与 working tree 文件。
            cd.click_graph_commit(tui, "second commit")
            cd.wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "再次选中第二提交",
            )
            cd.click_graph_commit(tui, "working tree", ctrl=True)
            cd.wait_for(
                tui,
                lambda s: f"Showing changes {s2}..working tree" in s,
                f"Ctrl+点击 working tree 进入 {s2}..working tree 比较",
            )
            assert f"working tree..{s2}" not in tui.screen_text(), (
                "比较方向应固定 commit 在左、working tree 在右：\n" + tui.screen_text()
            )
            assert "✓ Commit" not in cd.sidebar_text(tui), (
                "working tree 比较详情的 COMMIT 应为只读：\n" + cd.sidebar_text(tui)
            )
            _, msg_box, changes_box = cd.detail_parts(tui)
            assert "second commit" in msg_box, msg_box
            assert "notes.txt" in changes_box, changes_box
            assert "untracked.txt" not in changes_box, changes_box
            commit_bar = graph_row_bar(tui, "second commit")
            working_bar = graph_row_bar(tui, "working tree")
            assert commit_bar is not None, "作为基准的 commit 行应有色条"
            assert working_bar is not None, "作为比较对象的 working tree 行应有色条"
            assert commit_bar[2] != working_bar[2], (
                f"commit 与 working tree 的比较色条颜色应可区分："
                f"{commit_bar} vs {working_bar}"
            )
            cd.click_detail_change(tui, "notes.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s2}..working tree" in s,
                "点击比较详情文件打开单文件 diff",
            )
            assert (
                f"notes.txt @ {s2} \u2194 notes.txt @ working tree" in cd.tab_bar(tui)
            ), cd.tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"notes.txt @ {s2}" in diff_header
                and "notes.txt @ working tree" in diff_header
            ), "diff 标题栏左侧应为 commit 版本、右侧应为 working tree：\n" + diff_header
            editor = tui.screen_text()
            assert "beta" in editor and "GAMMA" in editor, (
                f"单文件 diff 应同时显示 commit 版本（beta）与 working 内容（GAMMA）：\n{editor}"
            )
            assert f"git diff {s2}" not in cd.tab_bar(tui), cd.tab_bar(tui)

            # 5. 反序：点击 working tree 行回到工作区（选中 working tree），再
            #    Ctrl+点击某 commit。结果仍是 commit 左、working tree 右。
            cd.click_graph_commit(tui, "working tree")
            cd.wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "点击 working tree 退出比较详情回到工作区",
            )
            assert graph_row_bar(tui, "working tree") is not None, (
                "点击 working tree 后该行应保持选中高亮"
            )
            cd.click_graph_commit(tui, "base commit", ctrl=True)
            cd.wait_for(
                tui,
                lambda s: f"Showing changes {s1}..working tree" in s,
                f"反序 Ctrl+点击 base commit 仍进入 {s1}..working tree 比较",
            )
            assert f"working tree..{s1}" not in tui.screen_text(), (
                "反序比较也不得把 working tree 放到左侧：\n" + tui.screen_text()
            )
            _, msg_box, changes_box = cd.detail_parts(tui)
            assert "base commit" in msg_box, msg_box
            assert "notes.txt" in changes_box and "base.txt" in changes_box, changes_box
            assert graph_row_bar(tui, "working tree") is not None, (
                "反序比较时 working tree 行应作为比较对象高亮"
            )
            assert graph_row_bar(tui, "base commit") is not None, (
                "反序比较时 commit 行应作为基准高亮"
            )
            cd.click_detail_change(tui, "notes.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s1}..working tree" in s,
                "反序比较点击文件打开单文件 diff",
            )
            assert (
                f"notes.txt @ {s1} \u2194 notes.txt @ working tree" in cd.tab_bar(tui)
            ), cd.tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"notes.txt @ {s1}" in diff_header
                and "notes.txt @ working tree" in diff_header
            ), "反序比较的 diff 标题仍应左侧 commit、右侧 working tree：\n" + diff_header
            assert "GAMMA" in tui.screen_text(), tui.screen_text()

            # 6. 键盘路径：working tree 行的选中态可回到工作区；COMMITS 焦点下
            #    Down 从 working tree 进入最新 commit，Enter 打开详情；Up 回到
            #    working tree 后 Enter 退出详情回工作区。
            cd.click_graph_commit(tui, "working tree")
            cd.wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "点击 working tree 回到工作区准备键盘导航",
            )
            tui.send(b"\x1b[B", settle=0.3)  # Down：working tree -> 最新 commit
            tui.send(b"\r", settle=0.6)
            cd.wait_for(
                tui,
                lambda s: f"Showing commit {s3}" in s,
                "Down + Enter 从 working tree 进入最新 commit 详情",
            )
            tui.send(b"\x1b[A", settle=0.3)  # Up：最新 commit -> working tree 行
            tui.send(b"\r", settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "Up 到 working tree 行后 Enter 退出详情回工作区",
            )
            assert "Message" in cd.sidebar_text(tui), (
                "Enter working tree 行后应恢复可编辑提交区：\n" + cd.sidebar_text(tui)
            )

            # 7. 清理工作区（丢弃修改、删除未跟踪文件）后 working tree 行仍永远
            #    显示在第一行；点击它显示 No changes 且仍可输入提交信息。
            git(ws, "checkout", "--", "notes.txt")
            (ws / "untracked.txt").unlink()
            cd.wait_for(
                tui,
                lambda s: "No changes" in cd.sidebar_text(tui),
                "工作区清理后显示 No changes",
            )
            header, rows = graph_lines(tui)
            first_row = next((y for y in range(header + 1, len(rows)) if rows[y].strip()), None)
            assert first_row is not None and "working tree" in rows[first_row], (
                "工作区干净时 working tree 仍应是 COMMITS 第一行：\n" + "\n".join(rows)
            )
            cd.click_graph_commit(tui, "working tree")
            cd.wait_for(
                tui,
                lambda s: "No changes" in cd.sidebar_text(tui)
                and "Message" in cd.sidebar_text(tui),
                "干净工作区点击 working tree 行显示 No changes 与可编辑 COMMIT",
            )

            print("COMMITS working tree 行真实 PTY 测试通过！")
        finally:
            tui.quit_and_wait()


if __name__ == "__main__":
    run()
