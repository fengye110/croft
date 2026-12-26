#!/usr/bin/env python3
"""COMMITS 右键“只显示当前 commit 所在分支”的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘操作路径验证：

* 右键 COMMITS 中的提交行，菜单末尾追加 “Show Only This Commit's Branch”，
  并在括号里列出当前指向该提交的本地/远端分支（如 `(develop, main)`），
  与 COMMITS 图上该提交行显示的分支徽标一致；没有分支指向该提交时不带括号；
* 点击后只显示指向该提交的所有分支：一个分支指向它时只显示该分支；多个
  分支指向同一提交时这些分支全部选中并一起过滤显示，其余分支的独有提交
  消失；
* 指向它的分支里有远端跟踪分支时，即使 Show Remote Branches 原本关闭也会
  自动打开并一起过滤显示；
* 没有分支指向的提交（仅 tag 可达或历史中间提交）点击该菜单项只提示、
  不改变过滤；
* 指向同一提交的分支列表太长时，菜单项自动折成多行（内容宽度上限 48 列），
  分支名完整可见，点击首行或续行都能执行过滤；
* 过滤后的标题摘要与过滤激活状态同步更新；
* 在 Agent: Diff Lane Against Its Base 留下的 `main..agent/resolve` 范围
  视图中点击该项时，会退出范围视图并按当前 commit 所在分支重新过滤显示；
* 在 40 行 x 120 列的小终端下，菜单里的新项（含分支括号后缀）仍完整可见
  且可点击过滤。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_only_branch_pty_test.py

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
CTRL_SHIFT_P = b"\x1b[112;6u"
CTRL_R = b"\x12"
ESC = b"\x1b"
MENU_LABEL = "Show Only This Commit's Branch"
ROWS = 60
COLS = 160


def git(ws: Path, *args: str, env_extra: dict[str, str] | None = None) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    env.update(env_extra or {})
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


def commit_at(
    ws: Path, message: str, days_ago: int, path: str = "f.txt"
) -> str:
    ts = int(time.time()) - days_ago * 86400
    env = {
        "GIT_AUTHOR_DATE": f"{ts} +0000",
        "GIT_COMMITTER_DATE": f"{ts} +0000",
    }
    (ws / path).write_text(message + "\n")
    git(ws, "add", path, env_extra=env)
    git(ws, "commit", "-m", message, env_extra=env)
    return git(ws, "rev-parse", "HEAD").strip()


def make_repo(ws: Path) -> dict[str, str]:
    """构造包含单分支、多分支共享、远端与仅 tag 提交的仓库。

    提交：
      BASE    -- main 起点
      TAG1    -- tag v-tag1 指向、只从 BASE 分叉后删除分支（无分支指向）
      MAIN1   -- main 上一提交；release 分支指向它
      SIDE    -- side 分支上的一提交，已 merge 进 main
      MERGE   -- main 上 --no-ff 合并 side（父 MAIN1 + SIDE）
      STIP    -- merge 之后 side 分支追加的提交（只在 side）
      OTHER   -- other 分支独有提交
      REM     -- 只在远端 o/remote 可达的提交

    远端跟踪分支：o/main -> MERGE，o/remote -> REM。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    sha: dict[str, str] = {}
    sha["BASE"] = commit_at(ws, "BASE", 12)

    # 只被 tag 可达的提交：临时分支提交后打 tag 再删除分支。
    git(ws, "checkout", "-q", "-b", "tagtmp", sha["BASE"])
    sha["TAG1"] = commit_at(ws, "TAG1", 11, "tag.txt")
    git(ws, "tag", "v-tag1", sha["TAG1"])
    git(ws, "checkout", "-q", "main")
    git(ws, "branch", "-D", "tagtmp")

    sha["MAIN1"] = commit_at(ws, "MAIN1", 6, "main.txt")
    git(ws, "branch", "release", sha["MAIN1"])

    git(ws, "checkout", "-q", "-b", "side", sha["BASE"])
    sha["SIDE"] = commit_at(ws, "SIDE", 5, "side.txt")
    git(ws, "checkout", "-q", "main")
    ts = int(time.time()) - 4 * 86400
    env = {"GIT_AUTHOR_DATE": f"{ts} +0000", "GIT_COMMITTER_DATE": f"{ts} +0000"}
    git(ws, "merge", "--no-ff", "-m", "MERGE", "side", env_extra=env)
    sha["MERGE"] = git(ws, "rev-parse", "HEAD").strip()
    git(ws, "checkout", "-q", "side")
    sha["STIP"] = commit_at(ws, "STIP", 2, "side_tip.txt")

    git(ws, "checkout", "-q", "-b", "other", sha["BASE"])
    sha["OTHER"] = commit_at(ws, "OTHER", 8, "other.txt")

    git(ws, "checkout", "-q", "-b", "remtmp", sha["BASE"])
    sha["REM"] = commit_at(ws, "REM", 7, "remote.txt")
    git(ws, "update-ref", "refs/remotes/o/main", sha["MERGE"])
    git(ws, "update-ref", "refs/remotes/o/remote", sha["REM"])
    git(ws, "checkout", "-q", "main")
    git(ws, "branch", "-D", "remtmp")
    return sha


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


def sidebar_rows(lines: list[str]) -> list[str]:
    left, right = sidebar_geometry(lines)
    return [line[left + 1 : right + 1] for line in lines]


def commit_header(tui: vt.RealCroftPty) -> str:
    lines = tui.screen_text().splitlines()
    for row in sidebar_rows(lines):
        if "COMMITS" in row:
            return row
    raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(lines))


def commit_graph_text_of(screen: str) -> str:
    rows = sidebar_rows(screen.splitlines())
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    if header is None:
        raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(screen.splitlines()))
    return "\n".join(rows[header + 1 :])


def commit_graph_text(tui: vt.RealCroftPty) -> str:
    return commit_graph_text_of(tui.screen_text())


def wait_graph_has(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle in commit_graph_text_of(s), what)


def wait_graph_not(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle not in commit_graph_text_of(s), what)


def commit_row_position(
    tui: vt.RealCroftPty, summary: str
) -> tuple[int, int]:
    """COMMITS 图中摘要为 summary 的 (屏幕行, 该摘要起始屏幕列)。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    if header is None:
        raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(lines))
    for y in range(header + 1, len(lines)):
        seg = lines[y][left + 1 : right + 1]
        idx = seg.find(summary)
        if idx >= 0:
            return y, left + 1 + idx
    raise AssertionError(
        f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows)
    )


def click_cell(
    tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35
) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def right_click_commit(tui: vt.RealCroftPty, summary: str) -> None:
    y, col = commit_row_position(tui, summary)
    col1, row1 = col + 2, y + 1
    tui.send(f"\x1b[<2;{col1};{row1}M\x1b[<2;{col1};{row1}m", settle=0.35)
    wait_for(tui, lambda s: MENU_LABEL in s, f"右键 {summary!r} 的菜单")


def right_click_commit_line(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    """右键 COMMITS 中包含 needle 的那一行（摘要被分支徽标挤掉时用）。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    if header is None:
        raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(lines))
    for y in range(header + 1, len(lines)):
        seg = lines[y][left + 1 : right + 1]
        idx = seg.find(needle)
        if idx >= 0:
            col = left + 1 + idx
            col1, row1 = col + 2, y + 1
            tui.send(
                f"\x1b[<2;{col1};{row1}M\x1b[<2;{col1};{row1}m", settle=0.35
            )
            wait_for(tui, lambda s: MENU_LABEL in s, what)
            return
    raise AssertionError(f"COMMITS 中找不到包含 {needle!r} 的行：\n" + "\n".join(rows))


def assert_menu_label(tui: vt.RealCroftPty, label: str, what: str) -> None:
    lines = tui.screen_text().splitlines()
    assert any(label in line for line in lines), (
        f"{what}：菜单应显示 {label!r}\n" + "\n".join(lines)
    )


def click_menu_item(tui: vt.RealCroftPty, label: str) -> None:
    for y, line in enumerate(tui.screen_text().splitlines()):
        idx = line.find(label)
        if idx >= 0:
            col1, row1 = idx + 2, y + 1
            tui.send(
                f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.45
            )
            wait_for(tui, lambda s: label not in s, "点击菜单项后菜单关闭")
            return
    raise AssertionError(
        f"屏幕上找不到菜单项 {label!r}：\n{tui.screen_text()}"
    )


def click_filter_entry(tui: vt.RealCroftPty) -> None:
    """点击 COMMITS 标题行的过滤入口 `¥` 打开 Filter Branches 弹层。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    for y in range(len(lines)):
        seg = lines[y][left : right + 1]
        if "COMMITS" in seg:
            x = lines[y].find("\u00a5", left)
            assert x >= 0, f"COMMITS 标题没有过滤入口：{lines[y]!r}"
            click_cell(tui, x, y, settle=0.45)
            wait_for(
                tui,
                lambda s: "Filter Branches..." in s and "Show All" in s,
                "打开 Filter Branches 弹层",
            )
            return
    raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(lines))


def show_all_and_close(tui: vt.RealCroftPty) -> None:
    """在已打开的过滤弹层里高亮 Show All、清空过滤并关闭弹层。"""
    tui.send(b"\x1b[A", settle=0.2)  # 初始高亮第一个分支 -> Show All 行
    tui.send(b" ", settle=0.35)
    tui.send(ESC, settle=0.3)
    wait_for(
        tui,
        lambda s: "Filter Branches..." not in s,
        "关闭 Filter Branches 弹层",
    )


def open_palette_command(tui: vt.RealCroftPty, query: str, title: str) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.5)
    tui.wait_contains("Type a command", timeout=5.0)
    tui.send(query, settle=0.5)
    wait_for(tui, lambda s: title in s, f"命令面板显示 {title!r}")
    tui.send(b"\r", settle=0.7)


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS 右键只显示当前 commit 所在分支真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-only-branch-pty-") as ws_str:
        ws = Path(ws_str)
        sha = make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for marker in (
                "BASE",
                "TAG1",
                "MAIN1",
                "SIDE",
                "MERGE",
                "STIP",
                "OTHER",
                "REM",
            ):
                wait_graph_has(tui, marker, f"初始 COMMITS 图包含 {marker}")

            # 1. 仅 tag 可达的 TAG1 没有分支指向：菜单项不带分支括号，
            #    点击后只提示，不改变过滤。
            right_click_commit(tui, "TAG1")
            assert_menu_label(tui, MENU_LABEL, "TAG1 无分支指向")
            assert f"{MENU_LABEL} (" not in tui.screen_text(), (
                "没有分支指向 TAG1 时菜单项不应带分支括号：\n" + tui.screen_text()
            )
            click_menu_item(tui, MENU_LABEL)
            wait_for(
                tui,
                lambda s: f"No branch at {sha['TAG1'][:7]}" in s,
                "无分支指向 TAG1 时提示",
            )
            assert "$ All Branches" in commit_header(tui), (
                f"无分支提交不应应用过滤：\n{tui.screen_text()}"
            )
            for marker in ("MAIN1", "MERGE", "STIP", "OTHER", "REM"):
                assert marker in commit_graph_text(tui), (
                    f"无分支提交点击后不应改变图：缺少 {marker}\n{tui.screen_text()}"
                )

            # 2. MAIN1 的历史被 main/o/main 包含，但只有 release 指向它：
            #    UI 的 MAIN1 行徽标只显示 release，菜单也只列出 release。
            #    先看 UI（右键菜单会遮住被点击的行），再打开菜单。
            main1_row = next(
                (
                    line
                    for line in commit_graph_text(tui).splitlines()
                    if "MAIN1" in line
                ),
                None,
            )
            assert main1_row is not None, (
                "COMMITS 图里应能看到 MAIN1 行：\n" + tui.screen_text()
            )
            assert "release" in main1_row, (
                f"UI 上 MAIN1 行应显示 release 徽标：{main1_row!r}"
            )
            assert "main" not in main1_row, (
                f"UI 上 MAIN1 行不应显示 main 徽标：{main1_row!r}"
            )
            right_click_commit(tui, "MAIN1")
            main1_label = f"{MENU_LABEL} (release)"
            assert_menu_label(
                tui, main1_label, "MAIN1 所在分支只有 release，与 UI 徽标一致"
            )
            click_menu_item(tui, main1_label)
            for gone in ("MERGE", "SIDE", "STIP", "OTHER", "REM"):
                wait_graph_not(tui, gone, f"过滤 release 后 {gone} 消失")
            wait_graph_has(tui, "MAIN1", "过滤 release 后 MAIN1 仍显示")
            wait_graph_has(tui, "BASE", "过滤 release 后祖先 BASE 仍显示")
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤 release 后标题不应是 All Branches：{header!r}"
            )
            assert "release" in header, f"过滤 release 后标题摘要应显示 release：{header!r}"
            assert "Showing only branch release" in tui.screen_text(), (
                f"状态栏应提示只显示 release 分支：\n{tui.screen_text()[-1000:]}"
            )

            # 恢复 Show All，继续单分支场景。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "MERGE", "恢复 Show All 后 MERGE 重新显示")
            assert "$ All Branches" in commit_header(tui)

            # 3. 单分支独占提交 OTHER：只显示 other 分支（OTHER 与祖先 BASE），
            #    其他分支的提交消失，标题摘要显示 other 且过滤激活。
            right_click_commit(tui, "OTHER")
            other_label = f"{MENU_LABEL} (other)"
            assert_menu_label(tui, other_label, "OTHER 所在分支只有 other")
            click_menu_item(tui, other_label)
            wait_graph_not(tui, "MAIN1", "过滤 other 后 MAIN1 消失")
            wait_graph_not(tui, "MERGE", "过滤 other 后 MERGE 消失")
            wait_graph_not(tui, "STIP", "过滤 other 后 STIP 消失")
            wait_graph_not(tui, "REM", "过滤 other 后 REM 消失")
            wait_graph_has(tui, "OTHER", "过滤 other 后 OTHER 仍显示")
            wait_graph_has(tui, "BASE", "过滤 other 后祖先 BASE 仍显示")
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤 other 后标题不应是 All Branches：{header!r}"
            )
            assert "other" in header, f"过滤 other 后标题摘要应显示 other：{header!r}"
            assert "Showing only branch other" in tui.screen_text(), (
                f"状态栏应提示只显示 other 分支：\n{tui.screen_text()[-1000:]}"
            )

            # 恢复 Show All，继续多分支指向同一提交场景。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "MAIN1", "恢复 Show All 后 MAIN1 重新显示")
            assert "$ All Branches" in commit_header(tui)

            # 4. 多个分支指向同一提交 MERGE：main 与 o/main 都指向它，菜单
            #    列出两者，过滤后两条分支都保留并一起过滤显示；side 分支
            #    后来前进的 STIP 以及 other/o/remote 的独有提交消失。
            right_click_commit(tui, "MERGE")
            merge_label = f"{MENU_LABEL} (main, o/main)"
            assert_menu_label(tui, merge_label, "MERGE 所在分支 main、o/main")
            click_menu_item(tui, merge_label)
            wait_graph_not(tui, "STIP", "过滤 MERGE 后 side 独有的 STIP 消失")
            wait_graph_not(tui, "OTHER", "过滤 MERGE 后 other 独有的 OTHER 消失")
            wait_graph_not(tui, "REM", "过滤 MERGE 后 o/remote 独有的 REM 消失")
            for marker in ("MERGE", "MAIN1", "SIDE", "BASE"):
                wait_graph_has(tui, marker, f"过滤 MERGE 后 {marker} 仍显示")
            wait_graph_has(tui, "o/main", "过滤 MERGE 后 o/main 徽标显示")
            wait_for(
                tui,
                lambda s: any(
                    "MERGE" in line and "main" in line
                    for line in commit_graph_text_of(s).splitlines()
                ),
                "过滤 MERGE 后 main 徽标显示",
            )
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤 MERGE 后标题不应是 All Branches：{header!r}"
            )
            assert "main" in header, f"过滤 MERGE 后标题摘要应含 main：{header!r}"
            status = tui.screen_text().splitlines()[-1]
            assert (
                "Showing only branches:" in status
                and "main" in status
                and "o/main" in status
            ), f"状态栏应列出指向 MERGE 的多个分支：{status!r}"

            # 恢复 Show All。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "STIP", "恢复 Show All 后 STIP 重新显示")
            assert "$ All Branches" in commit_header(tui)

            # 5. 先关闭 Show Remote Branches（o/remote 独有 REM 与 o/main 徽标
            #    从图中消失）；再右键 MERGE：指向它的分支含远端 o/main，动作
            #    应自动打开远端显示并一起过滤。
            click_filter_entry(tui)
            tui.send(CTRL_R, settle=0.45)
            wait_for(
                tui,
                lambda s: "Show Remote Branches" in s and "[ ] Show Remote" in s,
                "Ctrl+R 关闭 Show Remote Branches",
            )
            tui.send(ESC, settle=0.3)
            wait_for(
                tui,
                lambda s: "Filter Branches..." not in s,
                "关闭过滤弹层",
            )
            wait_graph_not(tui, "REM", "关闭远端显示后 o/remote 独有 REM 消失")
            wait_graph_not(tui, "o/main", "关闭远端显示后 o/main 徽标消失")

            right_click_commit(tui, "MERGE")
            assert_menu_label(
                tui, merge_label, "关闭远端显示时 MERGE 仍列出 main、o/main"
            )
            click_menu_item(tui, merge_label)
            wait_graph_not(tui, "OTHER", "过滤 MERGE 后 other 独有的 OTHER 仍被排除")
            wait_graph_not(tui, "REM", "过滤 MERGE 后 o/remote 独有的 REM 仍被排除")
            wait_graph_not(tui, "STIP", "过滤 MERGE 后 side 独有的 STIP 不显示")
            for marker in ("MERGE", "MAIN1", "SIDE", "BASE"):
                wait_graph_has(tui, marker, f"过滤 MERGE 后 {marker} 仍显示")
            wait_graph_has(
                tui, "o/main", "指向 MERGE 的远端 o/main 被自动开启并显示徽标"
            )
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤 MERGE 后标题不应是 All Branches：{header!r}"
            )
            assert "main" in header, f"过滤 MERGE 后标题摘要应含 main/o/main：{header!r}"

            print("COMMITS 右键只显示当前 commit 所在分支真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass

    run_lane_revspec_phase(croft_bin)
    run_small_terminal_phase(croft_bin)
    run_wrapped_menu_phase(croft_bin)


def run_lane_revspec_phase(croft_bin: str) -> None:
    """在 lane 范围视图里验证动作会清除 graph_revspec 并按分支过滤。"""
    print("[2/4] lane 范围视图下只显示当前 commit 所在分支（真实 PTY）...")
    with tempfile.TemporaryDirectory(
        prefix="croft-only-branch-lane-pty-"
    ) as tmp:
        root = Path(tmp)
        ws = root / "repo"
        ws.mkdir()
        git(ws, "init", "-b", "main")
        (ws / "f.txt").write_text("BASE\n")
        git(ws, "add", "f.txt")
        git(ws, "commit", "-q", "-m", "BASE_COMMIT")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=50,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            wait_graph_has(tui, "BASE_COMMIT", "初始图包含 BASE_COMMIT")

            # 真实命令面板创建 worktree lane，并把 Source Control 切到 lane。
            open_palette_command(tui, "new worktree lane", "Agent: New Worktree Lane")
            wait_for(
                tui,
                lambda s: "what the agent will work on" in s,
                "New worktree lane 名称输入框",
            )
            tui.send("resolve", settle=0.3)
            tui.send(b"\r", settle=1.5)
            wait_for(
                tui,
                lambda s: "repo-resolve" in s and "agent/resolve" in s,
                "REPOSITORIES 出现新 lane",
                timeout=12.0,
            )
            lines = tui.screen_text().splitlines()
            row_y = next(i for i, line in enumerate(lines) if "repo-resolve" in line)
            col_x = lines[row_y].index("repo-resolve")
            click_cell(tui, col_x, row_y, settle=0.8)
            wait_for(
                tui,
                lambda s: "Y agent/resolve" in s,
                "状态栏切到 lane 分支 agent/resolve",
                timeout=12.0,
            )
            lane = root / "repo-resolve"
            assert lane.exists(), f"lane 工作树不存在：{lane}"
            assert git(lane, "branch", "--show-current").strip() == "agent/resolve"
            (lane / "lane_only.txt").write_text("LANE_ONLY\n")
            git(lane, "add", "lane_only.txt")
            git(lane, "commit", "-q", "-m", "LANE_ONLY")

            # 进入 main..agent/resolve 的 graph_revspec 范围视图。
            open_palette_command(tui, "diff lane", "Diff Lane Against Its Base")
            wait_for(
                tui,
                lambda s: "COMMITS: agent/resolve against main" in s,
                "状态栏显示 lane diff 范围",
                timeout=12.0,
            )
            wait_graph_has(tui, "LANE_ONLY", "lane diff 图显示 LANE_ONLY")
            assert "BASE_COMMIT" not in commit_graph_text(tui), (
                "lane 范围视图 main..agent/resolve 不应包含 BASE_COMMIT：\n"
                + tui.screen_text()
            )

            right_click_commit(tui, "LANE_ONLY")
            lane_label = f"{MENU_LABEL} (agent/resolve)"
            assert_menu_label(tui, lane_label, "LANE_ONLY 所在分支 agent/resolve")
            click_menu_item(tui, lane_label)
            wait_graph_has(
                tui,
                "BASE_COMMIT",
                "清除范围视图后 agent/resolve 分支历史包含 BASE_COMMIT",
            )
            wait_for(
                tui,
                lambda s: "Showing only branch agent/resolve" in s,
                "状态栏提示只显示 agent/resolve 分支",
            )
            assert "COMMITS: agent/resolve against main" not in tui.screen_text(), (
                "过滤后不应仍停留在 lane diff 范围视图：\n" + tui.screen_text()
            )
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤后标题不应是 All Branches：{header!r}"
            )
            print("lane 范围视图过滤真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run_small_terminal_phase(croft_bin: str) -> None:
    """40x120 小终端下右键菜单新增项完整可见且点击后过滤生效。"""
    print("[3/4] 小终端下右键菜单新增项可见并过滤（真实 PTY）...")
    with tempfile.TemporaryDirectory(prefix="croft-only-branch-small-pty-") as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        (ws / ".home").mkdir()
        git(ws, "init", "-b", "main")
        (ws / "f.txt").write_text("BASE\n")
        git(ws, "add", "f.txt")
        git(ws, "commit", "-q", "-m", "BASE")
        git(ws, "checkout", "-q", "-b", "other")
        (ws / "other.txt").write_text("OTHER\n")
        git(ws, "add", "other.txt")
        git(ws, "commit", "-q", "-m", "OTHER")
        git(ws, "checkout", "-q", "main")
        (ws / "main.txt").write_text("MAIN\n")
        git(ws, "add", "main.txt")
        git(ws, "commit", "-q", "-m", "MAIN")

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for marker in ("BASE", "MAIN", "OTHER"):
                wait_graph_has(tui, marker, f"小终端初始图包含 {marker}")

            right_click_commit(tui, "OTHER")
            label = f"{MENU_LABEL} (other)"
            assert_menu_label(tui, label, "小终端下 OTHER 的菜单项")
            # 完整菜单标签必须落在 40x120 屏幕范围内（能按标签找到并点击）。
            y, line = next(
                (y, line)
                for y, line in enumerate(tui.screen_text().splitlines())
                if label in line
            )
            assert y < 40 and line.index(label) + len(label) <= 120, (
                f"小终端下菜单项应完整可见：行 {y}，{line!r}"
            )
            click_menu_item(tui, label)
            wait_graph_not(tui, "MAIN", "小终端过滤 other 后 MAIN 消失")
            wait_graph_has(tui, "OTHER", "小终端过滤 other 后 OTHER 仍显示")
            wait_graph_has(tui, "BASE", "小终端过滤 other 后 BASE 仍显示")
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"小终端过滤后标题不应是 All Branches：{header!r}"
            )
            assert "other" in header, (
                f"小终端过滤后标题摘要应显示 other：{header!r}"
            )
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run_wrapped_menu_phase(croft_bin: str) -> None:
    """指向同一提交的长分支列表在菜单里折成多行显示并可点击过滤。"""
    print("[4/4] 长分支列表多行折行显示与点击（真实 PTY）...")
    with tempfile.TemporaryDirectory(prefix="croft-only-branch-wrap-pty-") as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        (ws / ".home").mkdir()
        git(ws, "init", "-b", "main")
        (ws / "f.txt").write_text("BASE\n")
        git(ws, "add", "f.txt")
        git(ws, "commit", "-q", "-m", "BASE")
        git(ws, "checkout", "-q", "-b", "other")
        (ws / "other.txt").write_text("OTHER\n")
        git(ws, "add", "other.txt")
        git(ws, "commit", "-q", "-m", "OTHER")
        git(ws, "checkout", "-q", "main")
        (ws / "main.txt").write_text("MAIN\n")
        git(ws, "add", "main.txt")
        git(ws, "commit", "-q", "-m", "MAIN")
        branches = [
            "feature/alpha-super-long-branch-name",
            "feature/beta-another-long-branch-name",
            "release/2026-q4-hotfix-branch-name",
            "topic/long-review-branch-name",
        ]
        for name in branches:
            git(ws, "branch", name, "main")
        main_tip = git(ws, "rev-parse", "main").strip()
        git(ws, "update-ref", "refs/remotes/upstream/main", main_tip)

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for marker in ("BASE", "OTHER", "upstream/main"):
                wait_graph_has(tui, marker, f"初始图包含 {marker}")

            # MAIN 行挂着多个分支徽标，摘要被挤掉；按行内可见的远端徽标
            # 定位并右键该提交。
            right_click_commit_line(tui, "upstream/main", "右键 MAIN 提交行")
            lines = tui.screen_text().splitlines()
            title_line = next(
                (y for y, line in enumerate(lines) if MENU_LABEL in line),
                None,
            )
            assert title_line is not None, (
                "菜单应显示带分支列表的标题：\n" + "\n".join(lines)
            )
            # 长分支列表必须折行显示：最后一个远端分支（带右括号）不在
            # 标题行内，且整行不再是完整的长标签。
            assert "upstream/main)" not in lines[title_line], (
                "分支列表不应全挤在标题同一行：\n" + "\n".join(lines)
            )
            tail_line = next(
                (
                    (y, line)
                    for y, line in enumerate(lines)
                    if "upstream/main)" in line
                ),
                None,
            )
            assert tail_line is not None, (
                "折行后最后的分支和右括号应完整可见：\n" + "\n".join(lines)
            )
            tail_y, tail_text = tail_line
            assert tail_y > title_line, "分支列表应折到标题下方的新行"
            assert tail_text.index("upstream/main)") + len("upstream/main)") <= 120, (
                f"折行后的分支应落在屏幕内：{tail_text!r}"
            )
            # 所有分支名都完整可见，没有因为单行超宽被截断。
            screen = "\n".join(lines)
            for name in branches:
                assert name in screen, f"折行后分支 {name} 应完整可见：\n{screen}"

            # 点击续行（最后一行分支文本）也应触发同一菜单项。
            col = lines[tail_y].index("upstream/main)")
            click_cell(tui, col, tail_y, settle=0.45)
            wait_for(
                tui,
                lambda s: "Compare with Selected" not in s,
                "点击多行菜单项续行后菜单关闭",
            )
            wait_graph_not(tui, "OTHER", "过滤后 other 独有 OTHER 消失")
            wait_graph_has(tui, "upstream/main", "过滤后 MAIN 行的远端徽标仍显示")
            wait_graph_has(tui, "BASE", "过滤后 BASE 仍显示")
            status = tui.screen_text().splitlines()[-1]
            assert "Showing only branches:" in status, (
                f"状态栏应提示显示多个指向 MAIN 的分支：{status!r}"
            )
            header = commit_header(tui)
            assert "$ All Branches" not in header, (
                f"过滤后标题不应是 All Branches：{header!r}"
            )
            assert "feature" in header, f"过滤后标题摘要应含分支名：{header!r}"
            print("长分支列表多行折行真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
