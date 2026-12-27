#!/usr/bin/env python3
"""COMMITS 右键“只显示当前 commit 所在分支”的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘操作路径验证：

* 右键 COMMITS 中的提交行，菜单末尾追加 “Show Only This Commit's Branch”，
  括号里只列出当前图实际画出的相关分支：分支 tip 在当前图中且其第一父链
  经过该提交的分支，merge 提交还包含合入侧父提交所在线对应的源分支（如
  MERGE 行列出 `(side, main, o/main)`，历史中间提交只列它画在的那条线）；
  已处于过滤状态时，图上仍画着的合入侧线即使行上分支徽标被隐藏、或分支
  tip 已前进到图外（按引入侧线的 merge 标题识别），也按这条线列出；线不在
  当前图上的分支（未显示的远端、加载窗口外）不列出，没有相关分支（仅 tag
  可达）时不带括号；
* 所见即所得：点击后只显示当前图上列出的那些分支，一个分支时只显示该
  分支，多个相关分支时全部选中并一起过滤显示，其余不在当前图上的分支
  不会恢复，分支后再右键同一提交菜单只列图上仍可见的相关分支；
* Show Remote Branches 未选中时不列出、不显示远端跟踪分支，也不会自动打开
  远端显示；关闭后右键同一提交只列出并过滤图上画出的本地分支；
* 没有分支历史包含的提交（仅 tag 可达）点击该菜单项只提示、不改变过滤；
* 包含同一 tip 提交的分支列表太长时，菜单项自动折成多行（内容宽度上限
  48 列），分支名完整可见，点击首行或续行都能执行过滤；
* 点击后当前选中的提交继续保持选中，并在过滤刷新落地后居中显示在 COMMITS
  可见区；
* 已设置分支过滤后再用 Filter Branches 弹层修改过滤条件（加选分支、改回
  Show All）时，修改前选中的提交继续保持选中并居中；改选的分支不再包含该
  提交时，选中回到 COMMITS 图开头第一条提交；
* 过滤后的标题摘要与过滤激活状态同步更新；
* 在 Agent: Diff Lane Against Its Base 留下的 `main..agent/resolve` 范围
  视图中点击该项时，会退出范围视图并按当前图该提交所在分支线重新过滤显示；
* 在 40 行 x 120 列的小终端下，菜单里的新项（含分支括号后缀）仍完整可见
  且可点击过滤；
* 只显示 main 分支且加载窗口饱和（超过 400 条提交）时，选中仅经 merge 第二父
  可达的提交后在 COMMITS Settings 开启 “Only follow the first parent of
  commits”，该提交被 first-parent 历史排除，刷新后选中回到图开头第一条提交，
  且不会把加载窗口错误翻倍扩大（窗口外的更早提交仍无法被 Find 命中）。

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
      BASE    -- main 起点（所有分支历史都包含它）
      TAG1    -- tag v-tag1 指向、只从 BASE 分叉后删除分支（无分支包含）
      MAIN1   -- main 上一提交；release 分支指向它（main/o/main 历史也包含）
      SIDE    -- side 分支上的一提交，已 merge 进 main（历史中间提交，无 tip 指向）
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
    # 保留 MERGE 标记便于定位行，同时模拟真实 GitLab/git 默认 merge 标题中的
    # 合入分支名（过滤后 side 的 tip 已前进到 STIP，不在图里，需要靠它识别线）。
    git(ws, "merge", "--no-ff", "-m", "MERGE Merge branch 'side'", "side", env_extra=env)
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


def norm_ws(text: str) -> str:
    return " ".join(text.split())


def menu_item_span(screen: str, label: str) -> tuple[int, int, str] | None:
    """定位菜单项 `label`（允许在菜单里折成多行）的起始屏幕行与点击列。

    返回 `(起始行, 0 基点击列, 拼接后的菜单项文本)`；找不到返回 None。
    """
    lines = screen.splitlines()
    needle = MENU_LABEL
    target = norm_ws(label)
    for y, line in enumerate(lines):
        if needle not in line:
            continue
        start = line.find(needle)
        left = line.rfind("\u258f", 0, start)
        if left < 0:
            continue
        right = line.find("\u2595", start)
        if right < 0:
            right = len(line)
        pieces = [line[left + 1 : right]]
        click_y = y
        click_col: int | None = None
        yy = y
        while target not in norm_ws(" ".join(pieces)) and yy + 1 < len(lines):
            nxt = lines[yy + 1]
            if (
                len(nxt) <= right
                or nxt[left] != "\u258f"
                or nxt[right] != "\u2595"
            ):
                break
            yy += 1
            seg = nxt[left + 1 : right]
            pieces.append(seg)
            if click_col is None:
                offset = len(seg) - len(seg.lstrip(" "))
                click_col = left + 1 + offset
                click_y = yy
        joined = norm_ws(" ".join(pieces))
        if target in joined:
            if click_col is None:
                click_col = start if label not in line else line.find(label)
                click_y = y
            return click_y, click_col, joined
    return None


def assert_menu_label(tui: vt.RealCroftPty, label: str, what: str) -> None:
    screen = tui.screen_text()
    assert menu_item_span(screen, label) is not None, (
        f"{what}：菜单应显示 {label!r}\n" + "\n".join(screen.splitlines())
    )


def click_menu_item(tui: vt.RealCroftPty, label: str) -> None:
    span = menu_item_span(tui.screen_text(), label)
    assert span is not None, (
        f"屏幕上找不到菜单项 {label!r}：\n{tui.screen_text()}"
    )
    y, col, _joined = span
    click_cell(tui, col, y, settle=0.45)
    wait_for(
        tui,
        lambda s: menu_item_span(s, label) is None,
        "点击菜单项后菜单关闭",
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

            # 1. 仅 tag 可达的 TAG1 没有分支历史包含：菜单项不带分支括号，
            #    点击后只提示，不改变过滤。
            right_click_commit(tui, "TAG1")
            assert_menu_label(tui, MENU_LABEL, "TAG1 无分支包含")
            assert f"{MENU_LABEL} (" not in tui.screen_text(), (
                "没有分支包含 TAG1 时菜单项不应带分支括号：\n" + tui.screen_text()
            )
            click_menu_item(tui, MENU_LABEL)
            wait_for(
                tui,
                lambda s: f"No branch at {sha['TAG1'][:7]}" in s,
                "无分支包含 TAG1 时提示",
            )
            assert "$ All" in commit_header(tui), (
                f"无分支提交不应应用过滤：\n{tui.screen_text()}"
            )
            for marker in ("MAIN1", "MERGE", "STIP", "OTHER", "REM"):
                assert marker in commit_graph_text(tui), (
                    f"无分支提交点击后不应改变图：缺少 {marker}\n{tui.screen_text()}"
                )

            # 2. MAIN1 是 release 的 tip，同时位于 main/o/main 的第一父线上：
            #    菜单按当前图分支线列出 (main, o/main, release)，即使 UI 的
            #    MAIN1 行徽标只有 release；过滤后 main/o/main/release 三条
            #    分支的历史都显示（包括 MERGE 与合入的 SIDE），side 后来前进
            #    的 STIP 以及 other/o/remote 独有提交消失。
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
            main1_label = f"{MENU_LABEL} (main, o/main, release)"
            assert_menu_label(
                tui, main1_label, "MAIN1 列出当前图相关分支 main/o/main/release"
            )
            click_menu_item(tui, main1_label)
            for gone in ("STIP", "OTHER", "REM"):
                wait_graph_not(tui, gone, f"过滤 MAIN1 相关分支后 {gone} 消失")
            for marker in ("MERGE", "SIDE", "MAIN1", "BASE"):
                wait_graph_has(tui, marker, f"过滤 MAIN1 相关分支后 {marker} 仍显示")
            header = commit_header(tui)
            assert "$ All" not in header, (
                f"过滤 MAIN1 后标题不应是 All Branches：{header!r}"
            )
            assert "main" in header, (
                f"过滤 MAIN1 后标题摘要应显示 main：{header!r}"
            )
            status = tui.screen_text().splitlines()[-1]
            assert (
                "Showing only branches:" in status
                and "main" in status
                and "o/main" in status
                and "release" in status
            ), f"状态栏应列出 MAIN1 所在线的相关分支：{status!r}"

            # 2b. 已处于过滤状态（只剩 main/o/main/release）：图上仍画着
            #     MERGE 合入的 side 历史侧线（SIDE -> BASE），但 side 分支被
            #     过滤隐藏且 tip 已前进到图外的 STIP。共享祖先 BASE 虽然
            #     也在侧线第一父链上，但属于 merge base，不应因此恢复被过滤
            #     的 side 分支。
            right_click_commit(tui, "BASE")
            assert_menu_label(
                tui,
                main1_label,
                "过滤后共享祖先 BASE 不恢复 merge 标题提到的隐藏 side",
            )
            tui.send(ESC, settle=0.25)
            wait_for(tui, lambda s: MENU_LABEL not in s, "关闭 BASE 菜单")
            #     过滤后右键 MERGE 仍应补出被隐藏的合入侧分支 side（主线
            #     main/o/main + 合入侧 side），不会漏成只有主线。
            right_click_commit(tui, "MERGE")
            assert_menu_label(
                tui,
                f"{MENU_LABEL} (side, main, o/main)",
                "过滤后右键 MERGE 仍列出主线与合入侧 side",
            )
            tui.send(ESC, settle=0.25)
            wait_for(tui, lambda s: MENU_LABEL not in s, "关闭 MERGE 菜单")
            #     右键侧线上的 SIDE 则应识别出这条线对应的 side 分支（不能
            #     因为无分支徽标就没反应），点击后切换为只显示 side 分支。
            assert "SIDE" in commit_graph_text(tui), (
                "过滤后合入侧线 SIDE 仍应画在图里：\n" + tui.screen_text()
            )
            right_click_commit(tui, "SIDE")
            side_line_label = f"{MENU_LABEL} (side)"
            assert_menu_label(
                tui, side_line_label, "过滤后侧线 SIDE 仍列出所在线 side"
            )
            click_menu_item(tui, side_line_label)
            wait_for(
                tui,
                lambda s: "Showing only branch side" in s,
                "过滤状态下点击侧线 SIDE 切换到 side 分支",
            )
            for gone in ("MERGE", "MAIN1", "OTHER", "REM"):
                wait_graph_not(
                    tui, gone, f"切到 side 分支后 {gone} 消失"
                )
            for marker in ("STIP", "SIDE", "BASE"):
                wait_graph_has(
                    tui, marker, f"切到 side 分支后 {marker} 仍显示"
                )
            header = commit_header(tui)
            assert "$ All" not in header and "side" in header, (
                f"切到 side 分支后标题摘要应含 side：{header!r}"
            )

            # 恢复 Show All，继续单分支场景。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "MERGE", "恢复 Show All 后 MERGE 重新显示")
            assert "$ All" in commit_header(tui)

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
            assert "$ All" not in header, (
                f"过滤 other 后标题不应是 All Branches：{header!r}"
            )
            assert "other" in header, f"过滤 other 后标题摘要应显示 other：{header!r}"
            assert "Showing only branch other" in tui.screen_text(), (
                f"状态栏应提示只显示 other 分支：\n{tui.screen_text()[-1000:]}"
            )

            # 恢复 Show All，继续 MERGE 合并线场景。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "MAIN1", "恢复 Show All 后 MAIN1 重新显示")
            assert "$ All" in commit_header(tui)

            # 4. MERGE 所在行画着主线（main/o/main）与合入的 side 分支线：
            #    菜单按当前图中的分支线列出 (side, main, o/main)，只取图上
            #    画出的相关分支；过滤后三者历史都保留（含 side 分支新的
            #    STIP），other/o/remote 独有提交消失。
            right_click_commit(tui, "MERGE")
            merge_label = f"{MENU_LABEL} (side, main, o/main)"
            assert_menu_label(
                tui, merge_label, "MERGE 相关分支线列出 side、main、o/main"
            )
            click_menu_item(tui, merge_label)
            wait_graph_not(tui, "OTHER", "过滤 MERGE 后 other 独有的 OTHER 消失")
            wait_graph_not(tui, "REM", "过滤 MERGE 后 o/remote 独有的 REM 消失")
            for marker in ("MERGE", "MAIN1", "SIDE", "STIP", "BASE"):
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
            assert "$ All" not in header, (
                f"过滤 MERGE 后标题不应是 All Branches：{header!r}"
            )
            assert "main" in header, f"过滤 MERGE 后标题摘要应含 main：{header!r}"
            status = tui.screen_text().splitlines()[-1]
            assert (
                "Showing only branches:" in status
                and "side" in status
                and "main" in status
                and "o/main" in status
            ), f"状态栏应列出 MERGE 相关分支 side/main/o/main：{status!r}"

            # 恢复 Show All。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "STIP", "恢复 Show All 后 STIP 重新显示")
            assert "$ All" in commit_header(tui)

            # 5. 历史中间提交 SIDE：当前图中它画在 side 分支线上（side tip
            #    STIP 的第一父链经过 SIDE），主线的 main/o/main 第一父链不经过
            #    它；菜单只列图上这条线的 side，过滤后仅 side 历史
            #    STIP/SIDE/BASE 显示，MERGE/MAIN1/OTHER/REM 消失。
            right_click_commit(tui, "SIDE")
            side_label = f"{MENU_LABEL} (side)"
            assert_menu_label(tui, side_label, "历史中间提交 SIDE 只列所在线 side")
            click_menu_item(tui, side_label)
            wait_graph_not(tui, "OTHER", "过滤 SIDE 线分支后 OTHER 消失")
            wait_graph_not(tui, "REM", "过滤 SIDE 线分支后 REM 消失")
            wait_graph_not(tui, "MAIN1", "过滤 SIDE 线分支后 MAIN1 消失")
            wait_graph_not(tui, "MERGE", "过滤 SIDE 线分支后 MERGE 消失")
            for marker in ("SIDE", "STIP", "BASE"):
                wait_graph_has(tui, marker, f"过滤 SIDE 线分支后 {marker} 仍显示")
            header = commit_header(tui)
            assert "$ All" not in header, (
                f"过滤 SIDE 后标题不应是 All Branches：{header!r}"
            )
            assert "side" in header, f"过滤 SIDE 后标题摘要应含 side：{header!r}"
            assert "Showing only branch side" in tui.screen_text(), (
                f"状态栏应提示只显示 side 分支：\n{tui.screen_text()[-1000:]}"
            )

            # 恢复 Show All。
            click_filter_entry(tui)
            show_all_and_close(tui)
            wait_graph_has(tui, "OTHER", "恢复 Show All 后 OTHER 重新显示")
            assert "$ All" in commit_header(tui)

            # 6. 先关闭 Show Remote Branches（o/remote 独有 REM 与 o/main 徽标
            #    从图中消失）；再右键 MERGE：主线只剩 main（远端 o/main 未显示），
            #    合入侧线对应 side，菜单只列图上的 (side, main)，不自动打开远端
            #    显示也不过滤出 o/main。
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

            local_merge_label = f"{MENU_LABEL} (side, main)"
            right_click_commit(tui, "MERGE")
            assert_menu_label(
                tui, local_merge_label, "关闭远端显示时 MERGE 只列出 side、main"
            )
            click_menu_item(tui, local_merge_label)
            wait_graph_not(tui, "OTHER", "过滤 MERGE 后 other 独有的 OTHER 仍被排除")
            wait_graph_not(tui, "REM", "过滤 MERGE 后 o/remote 独有的 REM 仍被排除")
            wait_graph_not(
                tui, "o/main", "关闭远端显示时过滤后仍不显示 o/main 徽标"
            )
            for marker in ("MERGE", "MAIN1", "SIDE", "STIP", "BASE"):
                wait_graph_has(tui, marker, f"过滤 MERGE 后 {marker} 仍显示")
            header = commit_header(tui)
            assert "$ All" not in header, (
                f"过滤 MERGE 后标题不应是 All Branches：{header!r}"
            )
            assert "side" in header, f"过滤 MERGE 后标题摘要应含 side：{header!r}"
            assert "main" in header, f"过滤 MERGE 后标题摘要应含 main：{header!r}"
            status = tui.screen_text().splitlines()[-1]
            assert (
                "Showing only branches:" in status
                and "side" in status
                and "main" in status
                and "o/main" not in status
            ), f"状态栏只应列出本地相关分支 side/main：{status!r}"

            # 所见即所得：当前图只画了本地 side/main 两条线，release/other/
            # o/main 虽然历史包含这些提交，但不在当前图上，不应出现在菜单里。
            right_click_commit(tui, "MAIN1")
            assert_menu_label(
                tui, f"{MENU_LABEL} (main)", "过滤后 MAIN1 只列图上的 main"
            )
            tui.send(ESC, settle=0.25)
            wait_for(tui, lambda s: MENU_LABEL not in s, "关闭 MAIN1 菜单")
            right_click_commit(tui, "BASE")
            assert_menu_label(
                tui,
                f"{MENU_LABEL} (side, main)",
                "过滤后 BASE 只列图上的 side、main",
            )

            print("COMMITS 右键只显示当前 commit 所在分支真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass

    run_lane_revspec_phase(croft_bin)
    run_small_terminal_phase(croft_bin)
    run_wrapped_menu_phase(croft_bin)
    run_center_phase(croft_bin)
    run_filter_edit_phase(croft_bin)
    run_first_parent_phase(croft_bin)


def run_lane_revspec_phase(croft_bin: str) -> None:
    """在 lane 范围视图里验证动作会清除 graph_revspec 并按分支过滤。"""
    print("[2/7] lane 范围视图下只显示当前 commit 所在分支（真实 PTY）...")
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
            assert "$ All" not in header, (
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
    print("[3/7] 小终端下右键菜单新增项可见并过滤（真实 PTY）...")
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
            assert "$ All" not in header, (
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
    """包含同一 tip 提交的长分支列表在菜单里折成多行显示并可点击过滤。"""
    print("[4/7] 长分支列表多行折行显示与点击（真实 PTY）...")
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
                f"状态栏应提示显示多个包含 MAIN 的分支：{status!r}"
            )
            header = commit_header(tui)
            assert "$ All" not in header, (
                f"过滤后标题不应是 All Branches：{header!r}"
            )
            assert "feature" in header, f"过滤后标题摘要应含分支名：{header!r}"
            print("长分支列表多行折行真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def selected_graph_row(screen: str) -> str:
    """返回当前 COMMITS 选中行的侧栏文本（左侧边框被 `▎` 覆盖的行）。"""
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    for line in lines:
        if len(line) > left and line[left] == "\u258e":
            return line[left + 1 : right + 1]
    raise AssertionError("COMMITS 中找不到选中行（▎）：\n" + "\n".join(lines))


def selected_graph_y(screen: str) -> int:
    lines = screen.splitlines()
    left, _ = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if len(line) > left and line[left] == "\u258e":
            return y
    raise AssertionError("COMMITS 中找不到选中行（▎）：\n" + "\n".join(lines))


def make_center_repo(ws: Path) -> dict[str, str]:
    """构造足够长的分支历史，验证过滤刷新后选中提交继续选中并居中。

    main 有 C00..C29 30 条历史；feature 从 main tip 分叉（提交 F_ONLY，较新），
    side 从根 C00 分叉（提交 S_ONLY）。右键 main 历史的 C10 时包含它的分支是
    feature 与 main（side 不含 C10），过滤后 side 的 S_ONLY 消失；C10 上方仍有
    足够多提交，可以验证它被滚到 COMMITS 可见区垂直中央。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    sha: dict[str, str] = {}
    for idx in range(30):
        sha[f"C{idx:02d}"] = commit_at(ws, f"C{idx:02d}", 50 - idx, "main.txt")
    git(ws, "checkout", "-q", "-b", "feature")
    sha["F_ONLY"] = commit_at(ws, "F_ONLY", 5, "feature.txt")
    git(ws, "checkout", "-q", "main")
    git(ws, "checkout", "-q", "-b", "side", sha["C00"])
    sha["S_ONLY"] = commit_at(ws, "S_ONLY", 10, "side.txt")
    git(ws, "checkout", "-q", "main")
    return sha


def run_center_phase(croft_bin: str) -> None:
    """点击 Show Only 后当前选中的提交继续选中，并在刷新落地后居中。"""
    print("[5/7] 过滤后当前选中提交继续选中并居中（真实 PTY）...")
    with tempfile.TemporaryDirectory(prefix="croft-only-branch-center-pty-") as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        sha = make_center_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.txt",
            config={"suppress_terminal_warning": True},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("main.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            wait_graph_has(tui, "F_ONLY", "初始图包含 feature 提交 F_ONLY")
            wait_graph_has(tui, "C29", "初始图包含 main tip C29")

            # 点击可见提交行让侧栏 COMMITS 接过按键，再用 Find Commit 定位 C10。
            row_y, row_col = commit_row_position(tui, "F_ONLY")
            click_cell(tui, row_col, row_y, settle=0.5)
            wait_for(
                tui,
                lambda s: "Showing commit" in s,
                "点击提交打开详情以聚焦 COMMITS",
            )
            tui.send("/", settle=0.5)
            wait_for(
                tui,
                lambda s: "Find Commit" in s,
                "打开 Find Commit 弹层",
            )
            # 用完整短 hash 搜索，避免 "C10" 子串偶然命中其他提交的短 hash。
            c10_short = git(ws, "rev-parse", "--short", sha["C10"]).strip()
            tui.send(c10_short, settle=0.6)
            wait_for(
                tui,
                lambda s: "1 / 1 match" in s,
                "Find 定位 C10 唯一匹配",
            )
            tui.send(ESC, settle=0.45)
            wait_for(
                tui,
                lambda s: "C10" in selected_graph_row(s),
                "Find 关闭后选中 C10",
            )

            right_click_commit(tui, "C10")
            label = f"{MENU_LABEL} (feature, main)"
            assert_menu_label(tui, label, "C10 列出包含它的 feature、main")
            click_menu_item(tui, label)
            wait_for(
                tui,
                lambda s: "Showing only branches: feature, main" in s,
                "状态栏显示只显示 feature 与 main",
            )
            wait_graph_not(tui, "S_ONLY", "未包含 C10 的 side 独有提交 S_ONLY 消失")
            wait_for(
                tui,
                lambda s: "C10" in selected_graph_row(s),
                "过滤刷新后当前选中的 C10 继续被选中",
            )
            header = commit_header(tui)
            assert "$ All" not in header, (
                f"过滤后标题不应是 All Branches：{header!r}"
            )
            assert "feature" in header, f"过滤后标题摘要应含 feature：{header!r}"

            screen = tui.screen_text()
            lines = screen.splitlines()
            rows = sidebar_rows(lines)
            header_idx = next(
                i for i, row in enumerate(rows) if "COMMITS" in row
            )
            body_top = header_idx + 1
            body_bottom = ROWS - 2
            center = (body_top + body_bottom) / 2
            y = selected_graph_y(screen)
            assert abs(y - center) <= 2, (
                f"过滤后选中提交应居中：y={y}，可见区 {body_top}..{body_bottom}，"
                f"中心 {center}\n{screen}"
            )
            print("过滤后选中提交保持选中并居中真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def open_filter_query(tui: vt.RealCroftPty, query: str) -> None:
    """点击过滤入口打开弹层并在查询框输入分支过滤词。"""
    click_filter_entry(tui)
    tui.send(query, settle=0.45)
    wait_for(
        tui,
        lambda s: "Filter Branches" in s and "Show All" in s and query in s,
        f"输入分支过滤词 {query!r}",
    )


def close_filter(tui: vt.RealCroftPty) -> None:
    """关闭 Filter Branches 弹层并等它从屏幕消失。"""
    tui.send(ESC, settle=0.3)
    wait_for(
        tui,
        lambda s: "Filter Branches" not in s and "Show Remote Branches" not in s,
        "关闭 Filter Branches 弹层",
    )


def selected_center_y(tui: vt.RealCroftPty) -> tuple[int, int]:
    """当前选中行屏幕 y 与 COMMITS 可见区垂直中心（含体区）。"""
    screen = tui.screen_text()
    lines = screen.splitlines()
    rows = sidebar_rows(lines)
    header_idx = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    body_top = header_idx + 1
    body_bottom = ROWS - 2
    center = (body_top + body_bottom) / 2
    return selected_graph_y(screen), int(center)


def run_filter_edit_phase(croft_bin: str) -> None:
    """已设置分支过滤后再修改过滤条件：保持选中居中，目标不再含有时回开头。"""
    print("[6/7] 修改分支过滤条件保持选中居中 / 排除时回开头（真实 PTY）...")
    with tempfile.TemporaryDirectory(
        prefix="croft-filter-edit-center-pty-"
    ) as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        sha = make_center_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.txt",
            config={"suppress_terminal_warning": True},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("main.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            wait_graph_has(tui, "F_ONLY", "初始图包含 F_ONLY")
            wait_graph_has(tui, "C29", "初始图包含 C29")

            # 1. 在 Filter Branches 弹层里把分支过滤设置为只显示 main。
            open_filter_query(tui, "main")
            tui.send(b" ", settle=0.5)
            close_filter(tui)
            wait_graph_not(tui, "F_ONLY", "只显示 main 后 F_ONLY 消失")
            wait_graph_not(tui, "S_ONLY", "只显示 main 后 S_ONLY 消失")
            wait_graph_has(tui, "C29", "只显示 main 后 C29 仍在")
            header = commit_header(tui)
            assert "$ All" not in header and "main" in header, (
                f"只显示 main 后标题摘要应含 main：{header!r}"
            )

            # 2. 用 Find Commit 选中 C10，确认选中并居中。
            row_y, row_col = commit_row_position(tui, "C29")
            click_cell(tui, row_col, row_y, settle=0.5)
            wait_for(
                tui,
                lambda s: "Showing commit" in s,
                "点击提交聚焦 COMMITS",
            )
            tui.send("/", settle=0.5)
            wait_for(tui, lambda s: "Find Commit" in s, "打开 Find Commit")
            c10_short = git(ws, "rev-parse", "--short", sha["C10"]).strip()
            tui.send(c10_short, settle=0.6)
            wait_for(tui, lambda s: "1 / 1 match" in s, "Find 定位 C10")
            tui.send(ESC, settle=0.45)
            wait_for(
                tui,
                lambda s: "C10" in selected_graph_row(s),
                "Find 后选中 C10",
            )
            y, center = selected_center_y(tui)
            assert abs(y - center) <= 2, (
                f"C10 应居中：y={y} center={center}\n{tui.screen_text()}"
            )

            # 3. 加选 feature（main + feature）：新图顶部多了 feature 独有提交，
            #    C10 行位置变化，但仍继续选中并居中。
            open_filter_query(tui, "feature")
            tui.send(b" ", settle=0.5)
            close_filter(tui)
            wait_for(
                tui,
                lambda s: "feature" in commit_header(tui),
                "标题摘要应出现 feature",
            )
            wait_for(
                tui,
                lambda s: "C10" in selected_graph_row(s),
                "修改过滤条件后 C10 继续选中",
            )
            y, center = selected_center_y(tui)
            assert abs(y - center) <= 2, (
                f"修改过滤条件后 C10 应居中：y={y} center={center}\n"
                + tui.screen_text()
            )

            # 4. 改回 Show All：C10 仍存在，继续选中并居中。
            open_filter_query(tui, "side")
            tui.send(b"\x1b[A", settle=0.2)
            tui.send(b" ", settle=0.5)
            close_filter(tui)
            wait_for(
                tui,
                lambda s: "$ All" in commit_header(tui),
                "Show All 后标题应是 All Branches",
            )
            wait_for(
                tui,
                lambda s: "C10" in selected_graph_row(s),
                "Show All 后 C10 继续选中",
            )
            y, center = selected_center_y(tui)
            assert abs(y - center) <= 2, (
                f"Show All 后 C10 应居中：y={y} center={center}\n"
                + tui.screen_text()
            )

            # 5. 改为只显示 side（历史不包含 C10）：选中跳到图开头第一条提交。
            open_filter_query(tui, "side")
            tui.send(b"\x1b[A", settle=0.2)
            tui.send(b" ", settle=0.5)
            tui.send(b"\x1b[B", settle=0.2)
            tui.send(b" ", settle=0.5)
            close_filter(tui)
            wait_graph_not(tui, "C10", "只显示 side 后 C10 消失")
            wait_graph_has(tui, "S_ONLY", "只显示 side 后 S_ONLY 仍在")
            wait_graph_has(tui, "C00", "只显示 side 后祖先 C00 仍在")
            header = commit_header(tui)
            assert "$ All" not in header and "side" in header, (
                f"只显示 side 后标题摘要应含 side：{header!r}"
            )
            wait_for(
                tui,
                lambda s: "S_ONLY" in selected_graph_row(s),
                "选中跳回图开头第一条提交 S_ONLY",
            )
            screen = tui.screen_text()
            lines = screen.splitlines()
            rows = sidebar_rows(lines)
            header_idx = next(i for i, row in enumerate(rows) if "COMMITS" in row)
            first_commit_y = next(
                y
                for y in range(header_idx + 1, len(lines))
                if "\u25cf" in rows[y] and "working tree" not in rows[y]
            )
            y = selected_graph_y(screen)
            assert y == first_commit_y, (
                f"回开头时选中行应是图的第一条提交行：y={y}，"
                f"第一条提交 {first_commit_y}\n{screen}"
            )
            print("修改分支过滤条件保持选中居中 / 排除时回开头真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def make_first_parent_repo(ws: Path) -> dict[str, str]:
    """构造 first-parent 窗口饱和的仓库：main 第一父链 421 条，S01 仅第二父可达。

    C000..C410（411 条）-> 从 C410 分叉 side 的 S01 -> main 合并 side 的
    MERGE -> main 继续 C411..C419（9 条）。默认 first_parent=false 的 main
    历史共 422 条且默认 400 条窗口包含 S01；first_parent=true 的 main 第一父
    链共 421 条，不含 S01，窗口仍饱和（421 > 400）。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-q", "-b", "main")
    base_ts = 1_700_000_000
    buf = bytearray()
    buf += b"blob\nmark :1\ndata 2\nx\n"

    def add_commit(
        mark: int,
        parent: int | None,
        ts: int,
        message: str,
        ref: str,
        merge: int | None = None,
    ) -> None:
        data = message.encode()
        buf.extend(
            f"commit {ref}\nmark :{mark}\n"
            f"committer Test <test@example.com> {ts} +0000\n"
            f"data {len(data)}\n".encode()
        )
        buf.extend(data)
        buf.extend(b"\n")
        if parent is not None:
            buf.extend(f"from :{parent}\n".encode())
        if merge is not None:
            buf.extend(f"merge :{merge}\n".encode())
        buf.extend(b"M 100644 :1 f.txt\n\n")

    mark = 2
    add_commit(mark, None, base_ts, "C000", "refs/heads/main")
    prev = mark
    for idx in range(1, 411):
        mark += 1
        add_commit(mark, prev, base_ts + idx * 60, f"C{idx:03}", "refs/heads/main")
        prev = mark
    c410 = prev
    mark += 1
    s01 = mark
    add_commit(s01, c410, base_ts + 411 * 60, "S01", "refs/heads/side")
    mark += 1
    merge = mark
    add_commit(
        merge, c410, base_ts + 412 * 60, "MERGE", "refs/heads/main", merge=s01
    )
    prev = merge
    for idx in range(411, 420):
        mark += 1
        add_commit(
            mark, prev, base_ts + (idx + 2) * 60, f"C{idx:03}", "refs/heads/main"
        )
        prev = mark

    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    subprocess.run(
        ["git", "fast-import", "--quiet"],
        cwd=ws,
        env=env,
        input=bytes(buf),
        check=True,
    )
    c000 = git(ws, "rev-parse", "main~420").strip()
    s01_hash = git(ws, "rev-parse", "side").strip()
    return {
        "C000": git(ws, "rev-parse", "--short", c000).strip(),
        "S01": git(ws, "rev-parse", "--short", s01_hash).strip(),
    }


def run_first_parent_phase(croft_bin: str) -> None:
    """first-parent 设置排除原选中提交时不误扩图，直接回到图开头。"""
    print("[7/7] first-parent 排除选中提交回开头且不误扩图（真实 PTY）...")
    with tempfile.TemporaryDirectory(
        prefix="croft-first-parent-pty-"
    ) as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        shas = make_first_parent_repo(ws)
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
            wait_graph_has(tui, "C419", "初始图包含 main tip C419")

            # 只显示 main（默认 first_parent=false：merge 第二父 S01 仍在图）。
            click_filter_entry(tui)
            tui.send("main", settle=0.45)
            wait_for(
                tui,
                lambda s: "Filter Branches" in s and "Show All" in s and "main" in s,
                "输入分支过滤词 main",
            )
            tui.send(b" ", settle=0.5)
            close_filter(tui)
            wait_for(
                tui,
                lambda s: "main" in commit_header(tui),
                "标题摘要应含 main",
            )
            wait_graph_has(tui, "S01", "默认 first_parent 关闭时 main 历史包含 S01")

            # 点击可见提交行聚焦 COMMITS，再 Find 选中 S01。
            row_y, row_col = commit_row_position(tui, "C419")
            click_cell(tui, row_col, row_y, settle=0.5)
            wait_for(tui, lambda s: "Showing commit" in s, "点击 C419 打开详情")
            tui.send(b"/", settle=0.5)
            wait_for(tui, lambda s: "Find Commit" in s, "打开 Find Commit")
            tui.send(shas["S01"], settle=0.6)
            wait_for(tui, lambda s: "1 / 1 match" in s, "Find 定位 S01")
            tui.send(ESC, settle=0.45)
            wait_for(
                tui,
                lambda s: "S01" in selected_graph_row(s),
                "Find 关闭后选中 S01",
            )

            # 打开 Settings，移动到最后一项 Only follow the first parent 并启用。
            tui.send(b"s", settle=0.5)
            wait_for(tui, lambda s: "COMMITS Settings" in s, "打开 COMMITS Settings")
            for _ in range(3):
                tui.send(b"\x1b[B", settle=0.15)
            assert "Only follow the first parent" in tui.screen_text(), (
                "Settings 应显示 first parent 选项：\n" + tui.screen_text()
            )
            tui.send(b" ", settle=0.05)
            wait_for(
                tui,
                lambda s: "S01" not in commit_graph_text_of(s)
                and "C419" in selected_graph_row(s),
                "开启 first-parent 后 S01 消失并回到图开头 C419",
                timeout=10.0,
            )
            tui.send(ESC, settle=0.3)
            wait_for(
                tui,
                lambda s: "COMMITS Settings" not in s,
                "关闭 COMMITS Settings",
            )

            # 窗口若被错误扩到 800，first-parent 的 421 行会全部加载，C000 可
            # 被 Find 命中；修复后 limit 仍为 400，C000（第 421 行）未加载。
            row_y, row_col = commit_row_position(tui, "C419")
            click_cell(tui, row_col, row_y, settle=0.5)
            tui.send(b"/", settle=0.5)
            wait_for(tui, lambda s: "Find Commit" in s, "打开 Find Commit 查 C000")
            tui.send(shas["C000"], settle=0.6)
            wait_for(
                tui,
                lambda s: "No matching commits" in s,
                "first-parent 排除提交后未扩图：C000 仍在窗口外",
                timeout=5.0,
            )
            print("first-parent 排除选中提交回开头且不误扩图真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
