#!/usr/bin/env python3
"""Source Control 历史详情（单个 commit / 比较两个 commit）的真实 PTY 测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* 点击 COMMITS 中的单个 commit 不再打开 `commit <hash>` 查看标签，而是在
  Source Control 的 COMMIT 区域只读显示完整 message，在 CHANGES 区域显示
  该 commit 改动的文件；展开详情时 COMMIT 标题区域还显示提交人与详细北京
  时间（UTC+8，合并到标题行，或窄侧栏时提交人在标题行、详细时间紧邻下一
  行），折叠时保持原标题贴底布局并隐藏详细时间；
* 在 CHANGES 中点击文件（以及用 Tab 聚焦列表后按 Enter）打开该文件的只读
  side-by-side diffview，标题栏左右分别显示
  `<旧文件名?> @ <父提交真实短 hash> ↔ <文件名> @ <提交短 hash>`（根提交没有
  父版本，左侧显示 `/dev/null`；深层路径只显示文件名，commit 号不被截断）；
* COMMIT 只读区域不能输入文字或触发提交；重命名/删除/新增文件的 diff 正确；
* 详情态与工作区保持一致的折叠/高度动作：点击 COMMIT 标题或按 `B` 折叠只读
  message 框，点击 CHANGES 标题或按 `Left`/`Right` 折叠/展开文件列表（折叠
  标题贴底停在 COMMITS 上方），拖动消息框下方分隔条调整 COMMIT 高度（可超过
  旧的 6 行上限，直到为 CHANGES 留出空间）且不移动 COMMITS；
* 比较两个 commit（Ctrl+点击）后 CHANGES 显示两 commit 间改动的文件，COMMIT
  只读显示两条 message（带各自短 hash），不打开整对 `git diff A..B` 标签；
  点击文件打开 `<路径> @ <左短 hash> ↔ <路径> @ <右短 hash>` 的单文件 diffview；
* COMMIT 标题右侧的关闭按钮、`Esc`（先退出详情、再切回 Explorer）都能回到
  工作区 CHANGES 与可编辑提交区；键盘 Up/Down 在 COMMITS 中移动选中后立即像
  鼠标点击一样更新 CHANGES 与 COMMIT（无需 Enter）；
* 多仓库下点击 REPOSITORIES 切到另一仓库时退出旧仓库详情并恢复工作区视图，
  切回主仓库后可再次进入详情；
* 单文件 diff 加载中按 `Esc` 退出详情时旧回调因 `detail_request` 过期被丢弃，
  不打开旧 diff 标签、不抢焦点；正常加载仍可打开；
* Compare with Working Tree 的 `Loading git diff <短 hash>..working tree` 属于
  详情加载：加载中离开 Source Control 会退出详情上下文并把状态恢复为
  `Showing working changes`，过期回调不再打开详情或标签；
* Vim 开启且详情 Message 获得焦点时 `Ctrl+w` 进入窗口前缀（`Ctrl+w l` 切回
  编辑器），不改写只读 message 或工作区提交草稿。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/commit_detail_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
CTRL_SHIFT_E = b"\x1b[101;6u"
BAR = "\u258e"  # ▎ 比较色条 / 选中行条
CLOSE = "\u2715"  # ✕
BEIJING_TZ = timezone(timedelta(hours=8))


def beijing_detail_time(timestamp: int) -> str:
    """历史详情 COMMIT 标题使用的详细北京时间（UTC+8）。"""
    dt = datetime.fromtimestamp(timestamp, BEIJING_TZ)
    return dt.strftime("%Y-%m-%d %H:%M:%S") + " (+08:00)"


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


def make_repo(ws: Path) -> dict[str, str | int]:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    notes = ws / "notes.txt"
    plan = ws / "plan.txt"
    gone = ws / "gone.txt"
    old = ws / "old.txt"

    notes.write_text("alpha\nbeta\n")
    plan.write_text("keep\n")
    gone.write_text("gone soon\n")
    old.write_text("body\nline2\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "first commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\n")
    (ws / "new.txt").write_text("brand new\n")
    gone.unlink()
    git(ws, "mv", "old.txt", "renamed.txt")
    git(ws, "add", "-A")
    git(ws, "commit", "-m", "second subject", "-m", "second body line")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    notes.write_text("alpha\nbeta\nsecond\nthird\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "third commit")
    s3 = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区有未暂存修改、已暂存新增和未跟踪文件：详情态下这些都不能出现
    # 在 CHANGES 里，退出详情后要重新出现。
    plan.write_text("keep\nchanged\n")
    (ws / "extra.txt").write_text("extra staged\n")
    git(ws, "add", "extra.txt")
    (ws / "untracked.txt").write_text("UNTRACKED_MARKER\n")
    s1_meta = git(ws, "log", "-1", "--format=%an%x1f%ct", s1).strip().split("\x1f")
    s2_meta = git(ws, "log", "-1", "--format=%an%x1f%ct", s2).strip().split("\x1f")
    return {
        "notes": str(notes),
        "s1": s1,
        "s2": s2,
        "s3": s3,
        "s1_author": s1_meta[0],
        "s1_ts": int(s1_meta[1]),
        "s2_author": s2_meta[0],
        "s2_ts": int(s2_meta[1]),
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


def sidebar_geometry(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def inner_rows(lines: list[str]) -> tuple[int, int, list[str]]:
    left, right = sidebar_geometry(lines)
    return left, right, [line[left + 1 : right] for line in lines]


def sidebar_text(tui: vt.RealCroftPty) -> str:
    lines = tui.screen_text().splitlines()
    return "\n".join(inner_rows(lines)[2])


def click_sidebar_at(tui: vt.RealCroftPty, y: int, local_col: int) -> None:
    lines = tui.screen_text().splitlines()
    left, _ = sidebar_geometry(lines)
    col1 = left + local_col + 2
    row1 = y + 1
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.3)


def click_sidebar_needle(tui: vt.RealCroftPty, needle: str, after_text: str | None = None) -> None:
    lines = tui.screen_text().splitlines()
    _, _, rows = inner_rows(lines)
    start = 0
    if after_text is not None:
        start = next(
            (y + 1 for y, row in enumerate(rows) if after_text in row),
            len(rows),
        )
    for y in range(start, len(rows)):
        idx = rows[y].find(needle)
        if idx >= 0:
            click_sidebar_at(tui, y, idx)
            return
    raise AssertionError(
        f"侧栏中找不到 {needle!r}（after={after_text!r}）：\n" + "\n".join(rows)
    )


def click_graph_commit(tui: vt.RealCroftPty, summary: str, ctrl: bool = False) -> None:
    lines = tui.screen_text().splitlines()
    left, _, rows = inner_rows(lines)
    header = next((y for y, row in enumerate(rows) if "COMMITS" in row), None)
    assert header is not None, "找不到 COMMITS 标题：\n" + "\n".join(rows)
    for y in range(header + 1, len(rows)):
        idx = rows[y].find(summary)
        if idx < 0:
            continue
        col1 = left + idx + 2
        row1 = y + 1
        cb = 16 if ctrl else 0
        tui.send(f"\x1b[<{cb};{col1};{row1}M\x1b[<{cb};{col1};{row1}m", settle=0.35)
        return
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows))


def right_click_commit(tui: vt.RealCroftPty, summary: str) -> None:
    """在 COMMITS 中右键点击给定 commit 行，打开提交右键菜单。"""
    lines = tui.screen_text().splitlines()
    left, _, rows = inner_rows(lines)
    header = next((y for y, row in enumerate(rows) if "COMMITS" in row), None)
    assert header is not None, "找不到 COMMITS 标题：\n" + "\n".join(rows)
    for y in range(header + 1, len(rows)):
        idx = rows[y].find(summary)
        if idx < 0:
            continue
        col1 = left + idx + 2
        row1 = y + 1
        tui.send(f"\x1b[<2;{col1};{row1}M\x1b[<2;{col1};{row1}m", settle=0.3)
        return
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows))


def click_menu_label(tui: vt.RealCroftPty, label: str) -> None:
    """点击屏幕上右键/弹出菜单里的文本项。"""
    lines = tui.screen_text().splitlines()
    for y, line in enumerate(lines):
        idx = line.find(label)
        if idx < 0:
            continue
        col1 = idx + 2
        row1 = y + 1
        tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.3)
        return
    raise AssertionError(f"菜单项 {label!r} 不在屏幕上：\n" + "\n".join(lines))


def detail_parts(tui: vt.RealCroftPty) -> tuple[str, str, str]:
    """返回详情态的 (COMMIT 标题行, 只读消息区文本, CHANGES 区域文本)。"""
    lines = tui.screen_text().splitlines()
    _, _, rows = inner_rows(lines)
    commit_y = next(
        (
            y
            for y, row in enumerate(rows)
            if "COMMIT" in row and "COMMITS" not in row
        ),
        None,
    )
    assert commit_y is not None, "详情态找不到 COMMIT 标题：\n" + "\n".join(rows)
    changes_y = next(
        (
            y
            for y in range(commit_y + 1, len(rows))
            if "CHANGES" in rows[y] and "STAGED" not in rows[y]
        ),
        None,
    )
    assert changes_y is not None, "详情态找不到 CHANGES 标题：\n" + "\n".join(rows)
    commits_y = next(
        (y for y in range(changes_y + 1, len(rows)) if "COMMITS" in rows[y]),
        len(rows),
    )
    return (
        rows[commit_y],
        "\n".join(rows[commit_y + 1 : changes_y]),
        "\n".join(rows[changes_y:commits_y]),
    )


def click_detail_change(tui: vt.RealCroftPty, path: str) -> None:
    lines = tui.screen_text().splitlines()
    left, _, rows = inner_rows(lines)
    commit_y = next(
        (y for y, row in enumerate(rows) if "COMMIT" in row and "COMMITS" not in row),
        None,
    )
    assert commit_y is not None, "找不到详情 COMMIT 标题：\n" + "\n".join(rows)
    changes_y = next(
        (
            y
            for y in range(commit_y + 1, len(rows))
            if "CHANGES" in rows[y] and "STAGED" not in rows[y]
        ),
        None,
    )
    assert changes_y is not None, "找不到详情 CHANGES 标题：\n" + "\n".join(rows)
    commits_y = next(
        (y for y in range(changes_y + 1, len(rows)) if "COMMITS" in rows[y]),
        len(rows),
    )
    for y in range(changes_y + 1, commits_y):
        idx = rows[y].find(path)
        if idx >= 0:
            click_sidebar_at(tui, y, idx)
            return
    raise AssertionError(f"详情 CHANGES 中找不到 {path!r}：\n" + "\n".join(rows))


def tab_bar(tui: vt.RealCroftPty) -> str:
    return "\n".join(tui.screen_text().splitlines()[:2])


def detail_geometry(tui: vt.RealCroftPty) -> dict:
    """详情态的 COMMIT/分隔条/CHANGES/COMMITS 屏幕行与侧栏边界。"""
    lines = tui.screen_text().splitlines()
    left, right, rows = inner_rows(lines)
    commit_header = next(
        (y for y, row in enumerate(rows) if "COMMIT" in row and "COMMITS" not in row),
        None,
    )
    assert commit_header is not None, "详情态找不到 COMMIT 标题：\n" + "\n".join(rows)
    commits = next(
        (y for y in range(commit_header + 1, len(rows)) if "COMMITS" in rows[y]),
        None,
    )
    assert commits is not None, "找不到 COMMITS 标题：\n" + "\n".join(rows)
    changes = next(
        (
            y
            for y in range(commit_header + 1, commits)
            if "CHANGES" in rows[y] and "STAGED" not in rows[y]
        ),
        None,
    )
    splitter = None
    if changes is not None:
        for y in range(commit_header + 1, changes):
            stripped = rows[y].strip()
            if stripped and set(stripped) <= {"\u2581", "\u2500"}:
                splitter = y
    return {
        "left": left,
        "right": right,
        "rows": rows,
        "commit_header": commit_header,
        "changes": changes,
        "splitter": splitter,
        "commits": commits,
    }


def drag_rows(tui: vt.RealCroftPty, col1: int, row1: int, target_row1: int) -> None:
    """真实 SGR 左键竖直拖拽（row1/target_row1 与 col1 都是 1 起始）。"""
    tui.send(f"\x1b[<0;{col1};{row1}M", settle=0.15)
    step = 1 if target_row1 > row1 else -1
    for r in range(row1 + step, target_row1 + step, step):
        tui.send(f"\x1b[<32;{col1};{r}M", settle=0.07)
    tui.send(f"\x1b[<0;{col1};{target_row1}m", settle=0.25)


def graph_row_has_bar(tui: vt.RealCroftPty, summary: str) -> bool:
    lines = tui.screen_text().splitlines()
    left, right, rows = inner_rows(lines)
    header = next((y for y, row in enumerate(rows) if "COMMITS" in row), None)
    assert header is not None
    for y in range(header + 1, len(rows)):
        if summary in rows[y]:
            # 比较/选中色条画在侧栏左边界格（原 `▏` 的位置）上，故看整段
            # 侧栏（含左右边界）而不只是内部文本。
            return BAR in lines[y][left : right + 1]
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control 历史详情真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-detail-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        notes = Path(info["notes"])
        s1, s2, s3 = info["s1"], info["s2"], info["s3"]
        s1_author = str(info["s1_author"])
        s2_author = str(info["s2_author"])
        s1_time = beijing_detail_time(int(info["s1_ts"]))
        s2_time = beijing_detail_time(int(info["s2_ts"]))
        head_before = git(ws, "rev-parse", "HEAD").strip()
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
            for summary in ("first commit", "second subject", "third commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.4)

            # 工作区初始状态：未暂存、已暂存、未跟踪都可见，COMMIT 是可编辑框。
            work = sidebar_text(tui)
            assert "Message" in work, f"工作区应有可编辑提交框：\n{work}"
            assert "plan.txt" in work and "extra.txt" in work and "untracked.txt" in work, work

            # 1. 点击单个 commit（第二提交）：不打开 commit 查看窗口，COMMIT 只读
            #    显示完整 message，CHANGES 显示该 commit 改动的文件。
            click_graph_commit(tui, "second subject")
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                f"点击第二个 commit 进入详情（{s2}）",
            )
            screen = tui.screen_text()
            assert f"commit {s2}" not in tab_bar(tui), (
                f"点击单个 commit 不应打开 commit 查看标签：\n{tab_bar(tui)}"
            )
            header, msg_box, changes_box = detail_parts(tui)
            assert s2 in header and s2_author in header and CLOSE in header, (
                f"详情 COMMIT 标题应显示提交人、短 hash 与关闭按钮：\n{header}"
            )
            meta_lines = [line.strip() for line in msg_box.splitlines() if line.strip()]
            assert s2_time in header or (meta_lines and s2_time in meta_lines[0]), (
                f"详情 COMMIT 标题区域应显示详细北京时间 {s2_time!r}：\n"
                f"header={header!r}\nmsg_box={msg_box}"
            )
            assert "second subject" in msg_box and "second body line" in msg_box, (
                f"COMMIT 应只读显示完整 message：\n{msg_box}"
            )
            work = sidebar_text(tui)
            assert "Message" not in work, f"详情态不应显示可编辑 Message 占位：\n{work}"
            assert "✓ Commit" not in work, f"详情态不应显示 Commit 按钮：\n{work}"
            detail_changes = changes_box
            for name in ("gone.txt", "new.txt", "notes.txt", "renamed.txt"):
                assert name in detail_changes, (
                    f"单个 commit 的 CHANGES 缺少 {name}：\n{detail_changes}"
                )
            for name in ("plan.txt", "extra.txt", "untracked.txt"):
                assert name not in detail_changes, (
                    f"单个 commit 的 CHANGES 不应出现工作区文件 {name}：\n{detail_changes}"
                )
            assert any(
                "gone.txt" in line and line.rstrip().endswith("D")
                for line in detail_changes.splitlines()
            ), detail_changes
            assert any(
                "new.txt" in line and line.rstrip().endswith("A")
                for line in detail_changes.splitlines()
            ), detail_changes
            assert any(
                "renamed.txt" in line and line.rstrip().endswith("R")
                for line in detail_changes.splitlines()
            ), detail_changes

            # 1b. 折叠与调整高度：COMMIT 只读区支持点击标题/`B` 折叠，CHANGES
            #     支持点击标题/Left/Right 折叠并贴底停靠，消息框下方分隔条可
            #     像工作区提交框一样拖拽调整高度。
            def assert_files_shown(shown: bool) -> None:
                text = sidebar_text(tui)
                for name in ("gone.txt", "new.txt", "notes.txt", "renamed.txt"):
                    assert (name in text) == shown, (
                        f"CHANGES files shown={shown}, {name}:\n{text}"
                    )

            assert_files_shown(True)
            g0 = detail_geometry(tui)
            assert g0["splitter"] is not None and g0["changes"] is not None, g0["rows"]
            changes_top = g0["changes"]

            # 点击 COMMIT 标题折叠只读消息框，再点一次展开。
            click_sidebar_needle(tui, "COMMIT")
            tui.pump(0.3)
            gc = detail_geometry(tui)
            work = sidebar_text(tui)
            assert "second body line" not in work, (
                f"点击 COMMIT 标题应折叠只读消息框：\n{work}"
            )
            assert s2_time not in work, (
                f"折叠 COMMIT 后应隐藏详细北京时间行：\n{work}"
            )
            assert gc["splitter"] is None, gc["rows"]
            assert gc["changes"] == gc["commit_header"] + 1, (
                "折叠 COMMIT 后 CHANGES 紧接在 COMMIT 标题下：\n" + "\n".join(gc["rows"])
            )
            assert_files_shown(True)
            click_sidebar_needle(tui, "COMMIT")
            tui.pump(0.3)
            gu = detail_geometry(tui)
            assert gu["splitter"] is not None and "second body line" in sidebar_text(tui), (
                "再次点击 COMMIT 标题应展开只读消息框：\n" + "\n".join(gu["rows"])
            )
            assert s2_time in sidebar_text(tui), (
                "再次展开 COMMIT 后应恢复详细北京时间：\n" + "\n".join(gu["rows"])
            )
            assert gu["changes"] == changes_top, gu["rows"]

            # B 键与点击标题相同（在 COMMITS 焦点下）。
            click_graph_commit(tui, "second subject")
            wait_for(tui, lambda s: f"Showing commit {s2}" in s, "重新进入第二提交详情")
            tui.send(b"b", settle=0.3)
            assert "second body line" not in sidebar_text(tui), "B 应折叠 COMMIT 只读区"
            tui.send(b"b", settle=0.3)
            assert "second body line" in sidebar_text(tui), "再按 B 应展开 COMMIT 只读区"

            # 点击 CHANGES 标题折叠文件列表；标题贴底停在 COMMITS 上方，
            # 文件行隐藏但标题仍显示数量与增删统计。
            click_sidebar_needle(tui, "CHANGES")
            tui.pump(0.3)
            gc = detail_geometry(tui)
            work = sidebar_text(tui)
            for name in ("gone.txt", "new.txt", "notes.txt", "renamed.txt"):
                assert name not in work, f"折叠 CHANGES 应隐藏文件 {name}：\n{work}"
            assert "CHANGES" in gc["rows"][gc["changes"]], gc["rows"]
            assert "4" in gc["rows"][gc["changes"]], (
                f"折叠的 CHANGES 标题仍应显示文件数：{gc['rows'][gc['changes']]!r}"
            )
            assert gc["changes"] > changes_top, (
                "折叠的 CHANGES 标题应贴底停靠：\n" + "\n".join(gc["rows"])
            )
            assert not [
                y
                for y in range(gc["changes"] + 1, gc["commits"])
                if gc["rows"][y].strip()
                and set(gc["rows"][y].strip()) - {"\u2594", "\u2581", "\u2500"}
            ], "折叠 CHANGES 标题后到 COMMITS 之间不应再有内容：\n" + "\n".join(gc["rows"])
            click_sidebar_needle(tui, "CHANGES")
            tui.pump(0.3)
            gu = detail_geometry(tui)
            assert gu["changes"] == changes_top, (
                "再次点击 CHANGES 标题应恢复展开位置：\n" + "\n".join(gu["rows"])
            )
            assert_files_shown(True)

            # 键盘 Left 折叠、Right 展开 CHANGES（焦点在文件列表）。
            lines = tui.screen_text().splitlines()
            _, _, rows = inner_rows(lines)
            body_row = next(y for y, row in enumerate(rows) if "second body line" in row)
            click_sidebar_at(tui, body_row, rows[body_row].find("second body line"))
            tui.send(b"\t", settle=0.25)  # Message -> List
            tui.send(b"\x1b[D", settle=0.25)  # Left 折叠
            assert "gone.txt" not in sidebar_text(tui), (
                "Left 应折叠 CHANGES：\n" + sidebar_text(tui)
            )
            tui.send(b"\x1b[C", settle=0.25)  # Right 展开
            assert_files_shown(True)

            # 拖动只读消息框下方分隔条调整 COMMIT 高度（真实 SGR 鼠标拖拽）。
            click_graph_commit(tui, "second subject")
            wait_for(tui, lambda s: f"Showing commit {s2}" in s, "重置详情以测试高度拖拽")
            g0 = detail_geometry(tui)
            assert g0["splitter"] is not None, g0["rows"]
            col1 = g0["left"] + 6
            splitter0 = g0["splitter"]
            changes_before = g0["changes"]
            # 向下拖 10 行：3 行 -> 13 行内容，突破旧的 6 行上限，CHANGES 下移
            # 10 行（下方仍有空间）。
            drag_rows(tui, col1, splitter0 + 1, splitter0 + 11)
            tui.pump(0.2)
            g1 = detail_geometry(tui)
            assert g1["changes"] == changes_before + 10, (
                f"消息框应增长到 13 行（超过旧 6 行上限）并让 CHANGES 下移 10 行："
                f"{g1['changes']} vs {changes_before}\n" + "\n".join(g1["rows"])
            )
            # 向上拖到最小（1 行内容）：13 行 -> 1 行，CHANGES 上移 12 行。
            drag_rows(tui, col1, g1["splitter"] + 1, 1)
            tui.pump(0.2)
            g2 = detail_geometry(tui)
            assert g2["changes"] == g1["changes"] - 12, (
                f"消息框应缩到 1 行并让 CHANGES 上移 12 行：{g2['changes']} vs "
                f"{g1['changes']}\n" + "\n".join(g2["rows"])
            )
            # 从 1 行向下拖 2 行回到 3 行（与默认内容行数一致）。
            drag_rows(tui, col1, g2["splitter"] + 1, g2["splitter"] + 3)
            tui.pump(0.2)
            g3 = detail_geometry(tui)
            assert g3["changes"] == changes_before, (
                f"拖回 3 行后 CHANGES 应回到原位：{g3['changes']} vs "
                f"{changes_before}\n" + "\n".join(g3["rows"])
            )
            assert g3["commits"] == g0["commits"], (
                "调整 COMMIT 高度不应移动 COMMITS：\n" + "\n".join(g3["rows"])
            )
            assert "second body line" in sidebar_text(tui), (
                "恢复 3 行高度后完整 message 重新可见：\n" + sidebar_text(tui)
            )

            # 2. 从 CHANGES 点击文件打开单文件 diffview（普通修改、重命名、删除）。
            click_detail_change(tui, "notes.txt")
            wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s2}" in s,
                f"点击 notes.txt 打开单文件 diff（@ {s2}）",
            )
            assert f"notes.txt @ {s1} \u2194 notes.txt @ {s2}" in tab_bar(tui), tab_bar(tui)
            assert f"commit {s2}" not in tab_bar(tui), tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert f"notes.txt @ {s1}" in diff_header and f"notes.txt @ {s2}" in diff_header, (
                "单文件 diff 标题栏左右应分别显示父提交真实短 hash 与提交短 hash：\n"
                + diff_header
            )
            assert "+ second" in tui.screen_text(), (
                "第二提交的单文件 diff 应显示新增的 second 行：\n" + tui.screen_text()
            )

            click_detail_change(tui, "renamed.txt")
            wait_for(
                tui,
                lambda s: f"Showing renamed.txt @ {s2}" in s,
                f"点击 renamed.txt 打开重命名 diff（@ {s2}）",
            )
            assert "diff --git a/old.txt b/renamed.txt" in tui.screen_text(), (
                "重命名文件的 diff 应保留旧路径与新路径：\n" + tui.screen_text()
            )
            assert f"old.txt @ {s1} \u2194 renamed.txt @ {s2}" in tab_bar(tui), tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"old.txt @ {s1}" in diff_header
                and f"renamed.txt @ {s2}" in diff_header
            ), (
                "重名单文件 diff 标题栏左侧应显示旧文件名与父提交短 hash，"
                "右侧显示新文件名与提交短 hash：\n" + diff_header
            )

            click_detail_change(tui, "gone.txt")
            wait_for(
                tui,
                lambda s: f"Showing gone.txt @ {s2}" in s,
                f"点击 gone.txt 打开删除 diff（@ {s2}）",
            )
            assert "diff --git a/gone.txt b/gone.txt" in tui.screen_text(), tui.screen_text()

            # 3. 键盘路径：点击只读消息区聚焦，Tab 进入 CHANGES，Down+Enter 打开
            #    第二个文件；随后在只读消息区输入字符和回车不会改消息或提交。
            lines = tui.screen_text().splitlines()
            _, _, rows = inner_rows(lines)
            msg_row = next(
                (y for y, row in enumerate(rows) if "second body line" in row),
                None,
            )
            assert msg_row is not None, "找不到只读消息正文行：\n" + "\n".join(rows)
            click_sidebar_at(tui, msg_row, rows[msg_row].find("second body line"))
            # 3a. Vim 开启时，只读详情 Message 焦点下的 Ctrl+w 走窗口前缀（而非
            #     文本输入/删词）：Ctrl+w l 把焦点切回编辑器（只读 diff 对 `i`
            #     报 read-only），且详情只读 message 与状态不被改写。
            tui.send(b"\x17", settle=0.25)
            tui.send(b"l", settle=0.25)
            tui.send(b"i", settle=0.3)
            wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "详情 Message 下 Ctrl+w l 切回编辑器（只读 diff 拒绝 i）",
            )
            header, msg_box, _ = detail_parts(tui)
            assert s2 in header and "second body line" in msg_box, (
                f"Ctrl+w 不应改写只读详情或退出详情：\n{header}\n{msg_box}"
            )
            assert "✓ Commit" not in sidebar_text(tui), (
                "Ctrl+w 不应把详情切回工作区：\n" + sidebar_text(tui)
            )
            # 重新点击只读消息区回到 Message 焦点，继续键盘路径。
            click_sidebar_at(tui, msg_row, rows[msg_row].find("second body line"))
            tui.send(b"\t", settle=0.25)
            tui.send(b"\x1b[B", settle=0.2)
            tui.send(b"\r", settle=0.5)
            wait_for(
                tui,
                lambda s: f"Showing new.txt @ {s2}" in s,
                f"键盘 Tab+Down+Enter 打开 new.txt diff（@ {s2}）",
            )
            assert "+ brand new" in tui.screen_text(), tui.screen_text()

            click_sidebar_at(tui, msg_row, rows[msg_row].find("second body line"))
            tui.send(b"ZZZ", settle=0.2)
            tui.send(b"\r", settle=0.4)
            assert "ZZZ" not in tui.screen_text(), (
                "只读 COMMIT 区域不应接收键盘输入：\n" + tui.screen_text()
            )
            assert git(ws, "rev-parse", "HEAD").strip() == head_before, (
                "详情态回车不应触发提交"
            )

            # 4. COMMITS 键盘 Up/Down 移动选中后立即像鼠标点击一样更新
            #    CHANGES 与 COMMIT（无需 Enter）：回到第二个 commit 后按 Down
            #    立即显示第一提交，再按 Up 立即回到第二提交，再按 Down 回到
            #    第一提交继续后续检查。
            click_graph_commit(tui, "second subject")
            wait_for(tui, lambda s: f"Showing commit {s2}" in s, "重新进入第二提交详情")
            tui.send(b"\x1b[B", settle=0.5)
            wait_for(
                tui,
                lambda s: f"Showing commit {s1}" in s and "first commit" in s,
                f"Down 立即更新为第一提交详情（{s1}），无需 Enter",
            )
            tui.send(b"\x1b[A", settle=0.5)
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                f"Up 立即更新回第二提交详情（{s2}），无需 Enter",
            )
            tui.send(b"\x1b[B", settle=0.5)
            wait_for(
                tui,
                lambda s: f"Showing commit {s1}" in s,
                f"再次 Down 立即更新为第一提交详情（{s1}）",
            )
            header1, msg_box, changes_box = detail_parts(tui)
            assert s1 in header1 and s1_author in header1 and CLOSE in header1, (
                f"第一提交详情 COMMIT 标题应显示提交人、短 hash 与关闭按钮：\n{header1}"
            )
            meta_lines1 = [line.strip() for line in msg_box.splitlines() if line.strip()]
            assert s1_time in header1 or (meta_lines1 and s1_time in meta_lines1[0]), (
                f"第一提交详情 COMMIT 标题区域应显示详细北京时间 {s1_time!r}：\n"
                f"header={header1!r}\nmsg_box={msg_box}"
            )
            assert "first commit" in msg_box, msg_box
            for name in ("gone.txt", "notes.txt", "old.txt", "plan.txt"):
                assert name in changes_box, f"第一提交 CHANGES 缺少 {name}：\n{changes_box}"
            for name in ("new.txt", "renamed.txt", "extra.txt", "untracked.txt"):
                assert name not in changes_box, changes_box
            assert f"commit {s1}" not in tab_bar(tui), tab_bar(tui)

            # 根提交没有父版本：打开其文件 diff，左侧标题为 /dev/null，右侧为
            # 该提交的短 hash。
            click_detail_change(tui, "notes.txt")
            wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s1}" in s,
                f"打开根提交 notes.txt diff（@ {s1}）",
            )
            assert f"notes.txt @ /dev/null \u2194 notes.txt @ {s1}" in tab_bar(tui), tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                "notes.txt @ /dev/null" in diff_header
                and f"notes.txt @ {s1}" in diff_header
            ), (
                "根提交单文件 diff 左侧应显示 /dev/null，右侧显示提交短 hash：\n"
                + diff_header
            )

            # 5. 点击 COMMIT 标题右侧关闭按钮退出详情，恢复工作区 CHANGES 与输入框。
            lines = tui.screen_text().splitlines()
            _, _, rows = inner_rows(lines)
            close_row = next(
                (
                    y
                    for y, row in enumerate(rows)
                    if "COMMIT" in row and "COMMITS" not in row and CLOSE in row
                ),
                None,
            )
            assert close_row is not None, "找不到 COMMIT 关闭按钮：\n" + "\n".join(rows)
            click_sidebar_at(tui, close_row, rows[close_row].find(CLOSE))
            wait_for(
                tui,
                lambda s: "Showing working changes" in s,
                "点击关闭按钮退出历史详情",
            )
            work = sidebar_text(tui)
            assert "Message" in work and "✓ Commit" in work, (
                f"关闭详情后应恢复可编辑提交区：\n{work}"
            )
            assert (
                "plan.txt" in work and "extra.txt" in work and "untracked.txt" in work
            ), f"关闭详情后应恢复工作区 CHANGES：\n{work}"

            # 6. Esc：第一次退出详情回到工作区，第二次切回 Explorer；重新打开
            #    Source Control 是工作区视图。
            click_graph_commit(tui, "third commit")
            wait_for(tui, lambda s: f"Showing commit {s3}" in s, "点击第三提交进入详情")
            tui.send(b"\x1b", settle=0.4)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s and "SOURCE CONTROL" in s,
                "第一次 Esc 退出详情并留在 Source Control",
            )
            tui.send(b"\x1b", settle=0.4)
            wait_for(tui, lambda s: "SOURCE CONTROL" not in s, "第二次 Esc 切回 Explorer")
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            work = sidebar_text(tui)
            assert "Message" in work and "untracked.txt" in work, (
                f"重新进入 Source Control 应回到工作区视图：\n{work}"
            )

            # 6a. 详情态直接切 Explorer（Ctrl+Shift+E，不先按 Esc）：同样退出
            #     详情并把状态栏从 Showing commit 恢复为工作区提示；回到
            #     Source Control 时是工作区视图。
            click_graph_commit(tui, "third commit")
            wait_for(tui, lambda s: f"Showing commit {s3}" in s, "再次进入第三提交详情")
            tui.send(CTRL_SHIFT_E, settle=0.6)
            wait_for(
                tui,
                lambda s: "SOURCE CONTROL" not in s and "Showing working changes" in s,
                "详情态直接切 Explorer 并恢复工作区状态",
            )
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            work = sidebar_text(tui)
            assert (
                "Message" in work
                and "untracked.txt" in work
                and "second body line" not in work
            ), f"直接切视图后再回 Source Control 应是工作区视图：\n{work}"

            # 7. 比较两个 commit：Ctrl+点击第三行（当前选中第一行）后，CHANGES
            #    显示两 commit 间改动文件，COMMIT 只读显示两条 message，不再打开
            #    整对 git diff 标签；点击文件打开该文件的比较 diff。
            click_graph_commit(tui, "first commit")
            wait_for(tui, lambda s: f"Showing commit {s1}" in s, "选中第一提交")
            click_graph_commit(tui, "third commit", ctrl=True)
            wait_for(
                tui,
                lambda s: f"Showing changes {s1}..{s3}" in s,
                f"Ctrl+点击进入比较详情（{s1}..{s3}）",
            )
            assert f"git diff {s1}..{s3}" not in tab_bar(tui), (
                f"比较两个 commit 不应打开整对 diff 标签：\n{tab_bar(tui)}"
            )
            header, msg_box, changes_box = detail_parts(tui)
            assert s1 in header and s3 in header and CLOSE in header, header
            assert s1 in msg_box and "first commit" in msg_box, (
                f"COMMIT 缺少左侧 message：\n{msg_box}"
            )
            assert s3 in msg_box and "third commit" in msg_box, (
                f"COMMIT 缺少右侧 message：\n{msg_box}"
            )
            for name in ("gone.txt", "new.txt", "notes.txt", "renamed.txt"):
                assert name in changes_box, f"比较 CHANGES 缺少 {name}：\n{changes_box}"
            for name in ("plan.txt", "extra.txt", "untracked.txt"):
                assert name not in changes_box, (
                    f"比较 CHANGES 不应出现未改动/工作区文件 {name}：\n{changes_box}"
                )
            work = sidebar_text(tui)
            assert "Message" not in work and "✓ Commit" not in work, work
            assert graph_row_has_bar(tui, "first commit"), (
                "Ctrl+点击比较后选中行应保留比较色条：\n" + work
            )
            assert graph_row_has_bar(tui, "third commit"), (
                "Ctrl+点击比较后点击行应有比较色条：\n" + work
            )

            click_detail_change(tui, "notes.txt")
            wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s1}..{s3}" in s,
                f"点击比较文件打开 diff（@ {s1}..{s3}）",
            )
            assert f"notes.txt @ {s1} \u2194 notes.txt @ {s3}" in tab_bar(tui), tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert f"notes.txt @ {s1}" in diff_header and f"notes.txt @ {s3}" in diff_header, (
                "比较单文件 diff 标题栏左右应显示各自的 commit 短 hash：\n" + diff_header
            )
            assert f"git diff {s1}..{s3}" not in tab_bar(tui), tab_bar(tui)
            editor_screen = tui.screen_text()
            assert "+ second" in editor_screen and "+ third" in editor_screen, (
                f"比较单文件 diff 应显示两提交的新增内容：\n{editor_screen}"
            )

            click_detail_change(tui, "renamed.txt")
            wait_for(
                tui,
                lambda s: f"Showing renamed.txt @ {s1}..{s3}" in s,
                f"点击比较中的重命名文件打开 diff（@ {s1}..{s3}）",
            )
            assert "diff --git a/old.txt b/renamed.txt" in tui.screen_text(), (
                tui.screen_text()
            )
            assert f"old.txt @ {s1} \u2194 renamed.txt @ {s3}" in tab_bar(tui), tab_bar(tui)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"old.txt @ {s1}" in diff_header
                and f"renamed.txt @ {s3}" in diff_header
            ), (
                "比较中的重名单文件 diff 标题栏左侧应显示旧文件名与左提交短 hash，"
                "右侧显示新文件名与右提交短 hash：\n" + diff_header
            )

            # 退出比较详情，验证工作区恢复。
            lines = tui.screen_text().splitlines()
            _, _, rows = inner_rows(lines)
            msg_row = next(
                (y for y, row in enumerate(rows) if "first commit" in row and "▾" not in row),
                None,
            )
            assert msg_row is not None, "找不到比较详情消息行：\n" + "\n".join(rows)
            click_sidebar_at(tui, msg_row, rows[msg_row].find("first commit"))
            tui.send(b"\x1b", settle=0.4)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s,
                "Esc 退出比较详情",
            )
            work = sidebar_text(tui)
            assert "Message" in work and "untracked.txt" in work, work
        finally:
            tui.quit_and_wait()

        # 8. 多仓库（REPOSITORIES 行切换）退出旧仓库详情；9. 文件 diff 加载中
        #    按 Esc 使旧回调过期；Compare with Working Tree 加载同样属于详情加载，
        #    离开视图会使其过期。
        run_repo_switch_scenario(croft_bin, ws, notes, s2)
        run_stale_file_diff_scenario(croft_bin, ws, notes, s1, s2)
        print("Source Control 历史详情真实 PTY 测试通过！")


def run_repo_switch_scenario(
    croft_bin: str, ws: Path, notes: Path, s2: str
) -> None:
    """多仓库下从主仓库详情点击 REPOSITORIES 另一个仓库：退出旧详情并恢复
    新仓库工作区；切回主仓库后仍可重新进入详情（覆盖 seed_active_scm 清详情）。"""
    other_parent = Path(tempfile.mkdtemp(prefix="croft-other-repo-"))
    other = other_parent / "other-repo"
    cfg = Path(tempfile.mkdtemp(prefix="croft-detail-pty-cfg-"))
    try:
        other.mkdir()
        git(other, "init", "-b", "main")
        (other / "other.txt").write_text("other one\n")
        git(other, "add", ".")
        git(other, "commit", "-m", "other commit")

        croft_cfg = cfg / "croft"
        croft_cfg.mkdir()
        (croft_cfg / "config.json").write_text(
            json.dumps(
                {
                    "vim_mode": True,
                    "suppress_terminal_warning": True,
                    "vim": {"use_system_clipboard": False},
                },
                indent=2,
            )
        )
        (croft_cfg / "workspace_folders.json").write_text(
            json.dumps({str(ws.resolve()): [str(other.resolve())]})
        )
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
            env_overrides={"XDG_CONFIG_HOME": str(cfg)},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("REPOSITORIES", timeout=10.0)
            tui.wait_contains("other-repo", timeout=8.0)
            for summary in ("first commit", "second subject", "third commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.4)

            # 主仓库进入历史详情。
            click_graph_commit(tui, "second subject")
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "多仓库：主仓库进入历史详情",
            )
            assert "second body line" in sidebar_text(tui), sidebar_text(tui)

            # 点击 REPOSITORIES 的第二仓库行：退出旧仓库详情，显示新仓库工作区。
            click_sidebar_needle(tui, "other-repo", after_text="REPOSITORIES")
            wait_for(
                tui,
                lambda s: "other commit" in s and "✓ Commit" in s and "second body line" not in s,
                "切到第二仓库退出旧详情并恢复工作区视图",
            )
            work = sidebar_text(tui)
            assert "second body line" not in work, f"旧仓库详情仍残留：\n{work}"
            assert "Message" in work and "✓ Commit" in work, (
                f"切换仓库后应恢复可编辑提交区：\n{work}"
            )
            assert "Showing commit" not in tui.screen_text(), tui.screen_text()

            # 切回主仓库，确认可以再次进入历史详情。
            click_sidebar_needle(tui, ws.name[:12], after_text="REPOSITORIES")
            wait_for(
                tui,
                lambda s: "second subject" in s and "untracked.txt" in s and "✓ Commit" in s,
                "切回主仓库恢复工作区视图",
            )
            click_graph_commit(tui, "second subject")
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "切回主仓库后重新进入历史详情",
            )
            header, msg_box, _ = detail_parts(tui)
            assert s2 in header and "second body line" in msg_box, (header, msg_box)
        finally:
            tui.quit_and_wait()
    finally:
        shutil.rmtree(other_parent, ignore_errors=True)
        shutil.rmtree(cfg, ignore_errors=True)


def run_stale_file_diff_scenario(
    croft_bin: str, ws: Path, notes: Path, s1: str, s2: str
) -> None:
    """点击详情文件后、单文件 diff 尚未返回时按 Esc 退出详情：旧回调必须因
    `detail_request` 过期被丢弃，不打开 diff 标签/不抢焦点；正常加载仍可用。
    另外验证 Compare with Working Tree 的详情加载在离开 Source Control 时过期，
    不进入详情或打开旧式标签。"""
    real_git = shutil.which("git")
    assert real_git, "找不到 git"
    wrapper_dir = Path(tempfile.mkdtemp(prefix="croft-git-wrapper-"))
    wrapper = wrapper_dir / "git"
    wrapper.write_text(
        "#!/bin/sh\n"
        'case "$*" in\n'
        "  *--literal-pathspecs*--no-color*) sleep 1.2 ;;\n"
        '  *" diff "*"--no-color"*"--no-ext-diff"*) sleep 1.2 ;;\n'
        "esac\n"
        f'exec "{real_git}" "$@"\n'
    )
    wrapper.chmod(0o755)
    path = f"{wrapper_dir}:{os.environ.get('PATH', '')}"
    try:
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
            env_overrides={"PATH": path},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for summary in ("first commit", "second subject", "third commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.4)

            click_graph_commit(tui, "second subject")
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "慢 git 下进入第二提交详情",
                timeout=10.0,
            )
            click_detail_change(tui, "notes.txt")
            wait_for(
                tui,
                lambda s: f"Loading notes.txt @ {s2}" in s,
                "单文件 diff 正在加载（延迟的 git）",
                timeout=5.0,
            )
            # 加载中按 Esc 退出详情：旧结果到达后应被丢弃。
            tui.send(b"\x1b", settle=0.35)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "加载中 Esc 退出详情回工作区",
            )
            tui.pump(1.9)
            assert f"notes.txt @ {s2}" not in tab_bar(tui), (
                f"过期文件 diff 不应打开标签：\n{tab_bar(tui)}"
            )
            assert "Showing working changes" in tui.screen_text(), (
                "过期文件 diff 不应改写状态栏：\n" + tui.screen_text()
            )
            work = sidebar_text(tui)
            assert "✓ Commit" in work and "plan.txt" in work, (
                f"过期文件 diff 不应改动面板：\n{work}"
            )

            # 再次进入详情并点击同一文件：延迟结束后应正常打开单文件 diff。
            click_graph_commit(tui, "second subject")
            wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                "重新进入详情",
                timeout=10.0,
            )
            click_detail_change(tui, "notes.txt")
            wait_for(
                tui,
                lambda s: f"Showing notes.txt @ {s2}" in s,
                "正常单文件 diff 加载完成",
                timeout=10.0,
            )
            assert f"notes.txt @ {s2}" in tab_bar(tui), tab_bar(tui)

            # 关闭详情回到工作区，从 COMMITS 右键发起 Compare with Working Tree。
            # 它的 `Loading git diff <s1>..working tree…` 属于详情加载：加载中
            # 离开 Source Control 会退出详情上下文并把状态恢复为
            # Showing working changes，过期回调不再进入详情或打开标签。
            click_sidebar_needle(tui, CLOSE)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s and "✓ Commit" in s,
                "关闭详情回到工作区以发起工作区比较",
            )
            right_click_commit(tui, "first commit")
            tui.wait_contains("Compare with Working Tree", timeout=5.0)
            click_menu_label(tui, "Compare with Working Tree")
            wait_for(
                tui,
                lambda s: f"Loading git diff {s1}..working tree" in s,
                "工作区比较详情正在加载（延迟的 git）",
                timeout=5.0,
            )
            tui.send(CTRL_SHIFT_E, settle=0.3)
            wait_for(
                tui,
                lambda s: "SOURCE CONTROL" not in s,
                "离开 Source Control 到 Explorer",
            )
            wait_for(
                tui,
                lambda s: f"Loading git diff {s1}..working tree" not in s
                and f"Showing changes {s1}" not in s,
                "离开 Source Control 后旧详情加载过期，不再改写状态",
                timeout=10.0,
            )
            tui.send(CTRL_SHIFT_S, settle=0.6)
            wait_for(
                tui,
                lambda s: "SOURCE CONTROL" in s and "✓ Commit" in s,
                "重新回到 Source Control 工作区视图",
                timeout=10.0,
            )
            scr = tui.screen_text()
            assert f"Showing changes {s1}..working tree" not in scr, (
                f"过期的 Compare with Working Tree 回调不应进入详情：\n{scr}"
            )
            assert f"git diff {s1}" not in "\n".join(scr.splitlines()[:2]), (
                f"过期的 Compare with Working Tree 回调不应打开旧式 git diff 标签：\n"
                + "\n".join(scr.splitlines()[:2])
            )
        finally:
            tui.quit_and_wait()
    finally:
        shutil.rmtree(wrapper_dir, ignore_errors=True)


if __name__ == "__main__":
    run()
