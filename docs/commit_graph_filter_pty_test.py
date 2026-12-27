#!/usr/bin/env python3
"""COMMITS 分支过滤与显示设置的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* COMMITS 标题行在 `▾ COMMITS` 后紧贴显示过滤入口 `¥` 与摘要：未过滤
  （显示所有分支）时摘要显示 `$ All Branches`；过滤生效时图标蓝底高亮，
  摘要显示已选分支名并按标题行可用宽度截断（以 `…` 结尾，不显示数量）；
  最右是齿轮设置按钮；
* 过滤生效时鼠标悬浮在摘要上，tooltip 显示完整已选分支名（不截断）；
* 点击图标（或 COMMITS 有焦点时按 `F`）打开 Filter Branches 弹层：顶部已选
  摘要、Filter Branches 输入框（含空输入光标）、Show All 开关行、多选分支
  列表按最近提交从新到旧排序（本地与远端统一排序）、Show Remote Branches
  开关；
* Ctrl+J / Ctrl+K 与 ↑↓ 在 Show All 行和分支行之间移动，支持首尾 loopback；
* Show All 表示“逻辑全选”模式：界面只勾选 Show All 行，其他分支行全部不
  打勾，顶部摘要显示 `Show All`，标题行显示 `¥ $ All Branches` 且提交图包含
  全部分支；
* Show All 模式下点击/空格任意分支会解除 Show All，界面上只勾选并逻辑上只
  选中该分支；之后点击/空格其他分支继续多选或取消勾选；
* 未选中分支的独有提交和分支徽标从 COMMITS 图中消失，标题摘要同步更新；
  全部取消选择时弹层摘要显示 `(no branches selected)`、标题行显示 `(none)`；
* 输入文字过滤分支列表；Ctrl+R 与点击切换 Show Remote Branches，远端分支
  进出列表与提交图；
* 过滤入口热区覆盖 `COMMITS` 过滤图标到齿轮左侧整段：未过滤时摘要显示
  `$ All Branches`，点击图标、摘要或右侧空白任意位置都能打开 Filter Branches
  弹层而不误触 COMMITS 折叠；点击 `▾ COMMITS` 标题文字仍可折叠，折叠状态下
  点击过滤热区会打开弹层并展开 COMMITS 显示提交图；
* 点击齿轮（或 COMMITS 有焦点时按 `S`）打开 COMMITS Settings 弹层：图 2 的
  四个选项、(i) 说明行、Ctrl+J/K 循环导航与 Space/Enter 切换；Show Stashes、
  Show Tags、Include commits only mentioned by reflogs、Only follow the first
  parent of commits 都真实改变 COMMITS 图；
* `Only follow the first parent of commits` 的 `(i)` 说明按图 3 原文完整
  显示（长句按弹层宽度折行不截断）；未勾选时 merge 画第二父侧线（图 1），
  勾选后只沿第一父、不再画侧线（图 2），取消勾选后恢复侧线；
* 点击弹层外关闭；切换设置后关闭再打开仍保留当前会话内的选项值。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_filter_pty_test.py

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
CTRL_J = b"\x0a"
CTRL_K = b"\x0b"
CTRL_R = b"\x12"
ESC = b"\x1b"
SPACE = b" "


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


def commit_at(ws: Path, message: str, days_ago: int) -> str:
    """Create a commit whose commit date sorts deterministically by day."""
    ts = int(time.time()) - days_ago * 86400
    env = {
        "GIT_AUTHOR_DATE": f"{ts} +0000",
        "GIT_COMMITTER_DATE": f"{ts} +0000",
    }
    (ws / "f.txt").write_text(message + "\n")
    git(ws, "add", "f.txt", env_extra=env)
    git(ws, "commit", "-m", message, env_extra=env)
    return git(ws, "rev-parse", "HEAD").strip()


def make_repo(ws: Path) -> None:
    git(ws, "init", "-b", "main")
    base = commit_at(ws, "BASE_COMMIT", 10)

    # 只被 reflog 引用的提交：在 main 上提交后 reset 掉。
    commit_at(ws, "REFLOG_ONLY", 8)
    git(ws, "reset", "--hard", base)

    # main：先有 MAIN_ONLY，再合并一条侧分支（SIDE_ONLY 只作为第二父存在）。
    main1 = commit_at(ws, "MAIN_ONLY", 6)
    git(ws, "checkout", "-q", "-b", "side-tmp", main1)
    commit_at(ws, "SIDE_ONLY", 7)
    git(ws, "checkout", "-q", "main")
    ts = int(time.time()) - 5 * 86400
    env = {"GIT_AUTHOR_DATE": f"{ts} +0000", "GIT_COMMITTER_DATE": f"{ts} +0000"}
    git(ws, "merge", "--no-ff", "-m", "MERGE_SIDE", "side-tmp", env_extra=env)
    git(ws, "branch", "-D", "side-tmp")

    # 分支 tip 时间：yaoj(1d) > develop(2d) > s30/develop(3d) >
    # origin/remote-only(4d) > main(5d)。
    git(ws, "checkout", "-q", "-b", "develop", base)
    commit_at(ws, "DEVELOP_ONLY", 2)
    git(ws, "checkout", "-q", "-b", "s30/develop", base)
    commit_at(ws, "S30_ONLY", 3)
    git(ws, "checkout", "-q", "-b", "yaoj/40g-otp", base)
    commit_at(ws, "YAOJ_ONLY", 1)

    # 仅远端分支可达的提交（refs/remotes/origin/remote-only）。
    git(ws, "checkout", "-q", "-b", "remote-tmp", base)
    remote_sha = commit_at(ws, "REMOTE_ONLY", 4)
    git(ws, "update-ref", "refs/remotes/origin/remote-only", remote_sha)
    git(ws, "checkout", "-q", "main")
    git(ws, "branch", "-D", "remote-tmp")

    # 仅标签可达的提交。
    git(ws, "checkout", "-q", "-b", "tag-tmp", base)
    tag_sha = commit_at(ws, "TAG_ONLY", 9)
    git(ws, "tag", "v1.0", tag_sha)
    git(ws, "checkout", "-q", "main")
    git(ws, "branch", "-D", "tag-tmp")

    # 一个 stash，供 Show Stashes 开关验证。
    (ws / "stash.txt").write_text("stashed\n")
    git(ws, "add", "stash.txt")
    git(ws, "stash", "push", "-m", "STASH_MARKER")


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 6.0) -> str:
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


def inner_rows(lines: list[str]) -> list[str]:
    left, right = sidebar_geometry(lines)
    return [line[left + 1 : right] for line in lines]


def sidebar_rows(lines: list[str]) -> list[str]:
    """侧栏内容行：保留最右一格（COMMITS 行会画到原边框那一列）。"""
    left, right = sidebar_geometry(lines)
    return [line[left + 1 : right + 1] for line in lines]


def sidebar_text(tui: vt.RealCroftPty) -> str:
    return "\n".join(sidebar_rows(tui.screen_text().splitlines()))


def popup_text(lines: list[str]) -> str:
    """弹层位于侧栏右侧：取侧栏右边界之后的文本。"""
    _, right = sidebar_geometry(lines)
    return "\n".join(line[right + 1 :] if len(line) > right else "" for line in lines)


def header_info(tui: vt.RealCroftPty) -> tuple[int, int, int, str]:
    """返回 COMMITS 标题行的 (屏幕行, 过滤图标列, 齿轮列, 行文本)，0 基坐标。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    rows = inner_rows(lines)
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    if header is None:
        raise AssertionError("找不到 COMMITS 标题行：\n" + "\n".join(rows))
    local = rows[header]
    idx = local.index("COMMITS")
    # `▾ COMMITS` 后空一格就是过滤图标。
    icon_local = idx + len("COMMITS") + 1
    icon_x = left + 1 + icon_local
    # 行内最后一个非空白字符是贴右的齿轮按钮。
    stripped = local.rstrip()
    gear_local = len(stripped) - 1
    gear_x = left + 1 + gear_local
    return header, icon_x, gear_x, local


def click_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.3) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def hover_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.12) -> None:
    tui.send(f"\x1b[<35;{col0 + 1};{row0 + 1}M", settle=settle)


def widen_sidebar(tui: vt.RealCroftPty, target_width: int) -> None:
    """真实 SGR 拖动侧栏右边界，把侧栏加宽到 `target_width` 列。

    字符回退模式 + 默认 32 列侧栏会把分支徽章后的提交摘要截断；加宽侧栏
    后全部摘要与短 hash 可读，不必改测试要验证的过滤行为。
    """
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    start_col0 = right  # 命中边界的左一格
    target_col0 = left + target_width
    row0 = 5
    if target_col0 <= start_col0:
        return
    tui.send(
        f"\x1b[<0;{start_col0 + 1};{row0 + 1}M"
        f"\x1b[<32;{target_col0 + 1};{row0 + 1}M"
        f"\x1b[<0;{target_col0 + 1};{row0 + 1}m",
        settle=0.35,
    )
    lines = tui.screen_text().splitlines()
    _, new_right = sidebar_geometry(lines)
    assert new_right - left + 1 == target_width, (
        f"侧栏宽度应拖到 {target_width} 列，实际 {new_right - left + 1}:\n"
        + "\n".join(lines[:4])
    )


def click_commit_row(tui: vt.RealCroftPty, summary: str) -> None:
    lines = tui.screen_text().splitlines()
    left, _ = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    for y in range(header + 1, len(rows)):
        idx = rows[y].find(summary)
        if idx >= 0:
            click_cell(tui, left + 1 + idx, y, settle=0.45)
            return
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows))


BRANCH_NAMES = (
    "yaoj/40g-otp",
    "develop",
    "s30/develop",
    "origin/remote-only",
    "main",
)


def popup_branch_order(lines: list[str]) -> list[tuple[int, str]]:
    """弹层中的分支行，按屏幕顺序返回 (y, 该行文本)。"""
    _, right = sidebar_geometry(lines)
    out: list[tuple[int, str]] = []
    for y, line in enumerate(lines):
        suffix = line[right + 1 :] if len(line) > right else ""
        if "ago" in suffix and any(name in suffix for name in BRANCH_NAMES):
            out.append((y, suffix))
    return out


def popup_selected_row(lines: list[str]) -> str:
    _, right = sidebar_geometry(lines)
    for line in lines:
        suffix = line[right + 1 :] if len(line) > right else ""
        if "\u258c" in suffix:
            return suffix
    return ""


def click_popup_text(
    tui: vt.RealCroftPty, needle: str, *, branch_row: bool = False
) -> None:
    lines = tui.screen_text().splitlines()
    _, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if len(line) <= right:
            continue
        suffix = line[right + 1 :]
        if branch_row and "ago" not in suffix:
            continue
        idx = suffix.find(needle)
        if idx >= 0:
            click_cell(tui, right + 1 + idx, y, settle=0.35)
            return
    raise AssertionError(f"弹层中找不到 {needle!r}：\n{popup_text(lines)}")


def commit_graph_text(text: str) -> str:
    """COMMITS 标题行下方的图区文本（不含上方提交详情/输入框）。"""
    rows = sidebar_rows(text.splitlines())
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    return "\n".join(rows[header + 1 :])


def wait_sidebar_gone(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle not in "\n".join(sidebar_rows(s.splitlines())), what)


def wait_commit_graph_gone(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle not in commit_graph_text(s), what)


def wait_commit_graph_has(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle in commit_graph_text(s), what)


def wait_sidebar_has(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle in "\n".join(sidebar_rows(s.splitlines())), what)


def popup_branch_checks(lines: list[str]) -> dict[str, bool]:
    """按分支名返回弹层当前显示的分支行是否带勾。"""
    out: dict[str, bool] = {}
    # 长名字优先：`s30/develop` 含子串 `develop`。
    by_len = sorted(BRANCH_NAMES, key=len, reverse=True)
    for _, row in popup_branch_order(lines):
        for name in by_len:
            if name in row:
                out[name] = "\u2713" in row
                break
    return out


def popup_show_all_checked(lines: list[str]) -> bool:
    return "\u2713 Show All" in popup_text(lines)


def popup_summary(lines: list[str]) -> str:
    """弹层顶部的已选摘要行（输入框上边框的上一行，限定在弹层左右边界内）。"""
    _, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if len(line) <= right or y == 0:
            continue
        suffix = line[right + 1 :]
        box_left = suffix.find("\u250c")
        if box_left < 2:
            continue
        box_right = suffix.find("\u2510", box_left + 1)
        # 输入框相对弹层外框左缩进 2 列（外框 1 + 内边距 1）；弹层宽度
        # 比输入框边框宽 4 列。截出弹层区域，避免居中后左侧编辑器文本混入。
        popup_left = right + 1 + box_left - 2
        popup_w = box_right - box_left + 1 + 4 if box_right > box_left else 58
        return lines[y - 1][popup_left : popup_left + popup_w]
    return ""


def popup_plain_text(lines: list[str]) -> str:
    """弹层内部文本（去掉左右边框并把折行合并为空白），用于匹配折行的说明。"""
    _, right = sidebar_geometry(lines)
    chunks: list[str] = []
    for line in lines:
        if len(line) <= right:
            continue
        suffix = line[right + 1 :]
        left_edge = suffix.find("\u258f")
        right_edge = suffix.rfind("\u2595")
        if left_edge >= 0 and right_edge > left_edge:
            chunks.append(suffix[left_edge + 1 : right_edge])
    return " ".join(" ".join(chunks).split())


def commit_graph_line(screen: str, needle: str) -> str:
    """COMMITS 图区中包含 needle 的第一行文本。"""
    for line in commit_graph_text(screen).splitlines():
        if needle in line:
            return line
    return ""


def click_popup_show_all(tui: vt.RealCroftPty) -> None:
    """点击弹层里的 Show All 选项行（顶部摘要行也含相同文字，取靠下的那行）。"""
    lines = tui.screen_text().splitlines()
    _, right = sidebar_geometry(lines)
    candidates: list[tuple[int, str]] = []
    for y, line in enumerate(lines):
        if len(line) <= right:
            continue
        suffix = line[right + 1 :]
        if "Show All" in suffix:
            candidates.append((y, suffix))
    assert candidates, f"弹层中找不到 Show All 选项行：\n{popup_text(lines)}"
    y, suffix = candidates[-1]
    idx = suffix.find("Show All")
    click_cell(tui, right + 1 + idx, y, settle=0.45)


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS branch filter & settings Real PTY test...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-filter-pty-") as ws_str:
        ws = Path(ws_str)
        (ws / ".home").mkdir()
        make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=80,
            # 过滤弹层水平居中于整个终端；cols=200 时弹层左缘（约 x=70）
            # 位于加宽后的侧栏（约 57）右侧，不会遮住侧栏右框而破坏
            # sidebar_geometry 解析。
            cols=200,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            widen_sidebar(tui, 52)
            # 初始全量图（逻辑全选）包含所有分支/tag/stash/远端提交。
            for marker in (
                "stash@{0}",
                "YAOJ_ONLY",
                "DEVELOP_ONLY",
                "S30_ONLY",
                "origin/remote-only",
                "TAG_ONLY",
                "SIDE_ONLY",
            ):
                wait_commit_graph_has(tui, marker, f"初始图包含 {marker}")

            time.sleep(0.4)
            tui.pump(0.2)
            header_y, icon_x, gear_x, initial_header = header_info(tui)
            assert "¥" in initial_header, (
                f"COMMITS 过滤入口应显示 ¥ 而不是私有区图标：{initial_header!r}"
            )
            assert "$ All Branches" in initial_header, (
                f"Show All 模式标题行应显示 $ All Branches：{initial_header!r}"
            )
            assert "yaoj/40g-otp," not in initial_header, (
                f"Show All 模式不应显示已选分支名摘要：{initial_header!r}"
            )
            assert "3/5" not in initial_header
            inactive_style = tui.cell_style(icon_x, header_y)

            # 点击一个 commit 行让 COMMITS 获得焦点，再按 F 打开过滤弹层。
            click_commit_row(tui, "YAOJ_ONLY")
            tui.send(b"f", settle=0.5)
            wait_for(
                tui,
                lambda s: "Filter Branches" in s
                and "Show Remote Branches" in s
                and "\u2713 Show All" in s,
                "Filter Branches 弹层打开且 Show All 已勾选",
            )
            lines = tui.screen_text().splitlines()
            pop = popup_text(lines)
            for label in ("Show All", "Show Remote Branches", "Filter Branches...", "Ctrl+J/K"):
                assert label in pop, f"过滤弹层缺少 {label!r}：\n{pop}"
            for banned in ("Select All", "Deselect All", "All branches"):
                assert banned not in pop, f"不应出现旧文案 {banned!r}：\n{pop}"
            assert popup_show_all_checked(lines), f"Show All 应带勾：\n{pop}"
            assert "Show All" in popup_summary(lines), f"顶部摘要应为 Show All：\n{pop}"
            checks = popup_branch_checks(lines)
            assert len(checks) == 5, f"默认应列出 5 个分支：{checks}"
            assert not any(checks.values()), f"Show All 模式下分支行不应打勾：{checks}"

            # 分支列表按最近提交从新到旧排序：yaoj(1d) > develop(2d) >
            # s30/develop(3d) > origin/remote-only(4d) > main(5d)。
            order = popup_branch_order(lines)
            names = [row for _, row in order]
            expected = ["yaoj/40g-otp", "develop", "s30/develop", "origin/remote-only", "main"]
            for i, name in enumerate(expected):
                assert name in names[i], f"第 {i} 行应为 {name!r}，实际 {names[i]!r}"
            assert "yaoj/40g-otp" in popup_selected_row(lines), (
                f"初始高亮应为第一个分支：{popup_selected_row(lines)!r}"
            )

            # 空输入的 Filter Branches 输入框也要有光标：定位输入框内容行，
            # 看 `│` 后的第一格使用反色光标背景。
            input_line_y = next(y for y, line in enumerate(lines) if "Filter Branches..." in line)
            _, right = sidebar_geometry(lines)
            li = lines[input_line_y]
            bar_x = li.find("\u2502", right + 1)
            assert bar_x >= 0
            caret_fg, caret_bg = tui.cell_style(bar_x + 1, input_line_y)
            assert caret_bg not in ("default", ""), f"空输入时应有可见光标：{caret_fg}/{caret_bg}"

            # Ctrl+K / Ctrl+J 循环导航（loopback），首行是 Show All。
            tui.send(CTRL_K, settle=0.25)
            assert "Show All" in popup_selected_row(tui.screen_text().splitlines()), (
                "Ctrl+K 从第一个分支应到 Show All"
            )
            tui.send(CTRL_K, settle=0.25)
            sel = popup_selected_row(tui.screen_text().splitlines())
            assert "main" in sel and "ago" in sel, (
                f"Ctrl+K 在 Show All 应回绕到最后一个分支：{sel!r}"
            )
            tui.send(CTRL_J, settle=0.25)
            assert "Show All" in popup_selected_row(tui.screen_text().splitlines()), (
                "Ctrl+J 在最后分支应回绕到 Show All"
            )
            tui.send(CTRL_J, settle=0.2)
            tui.send(CTRL_J, settle=0.2)
            sel = popup_selected_row(tui.screen_text().splitlines())
            assert "develop" in sel and "ago" in sel, f"Ctrl+J x2 应到 develop：{sel!r}"

            # Show All 模式下在 develop 行按 Space：解除 Show All，只选中 develop；
            # 其他分支行与 Show All 行都无勾，摘要只显示 develop，图只保留它。
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "develop" in popup_summary(s.splitlines())
                and "yaoj/40g-otp" not in popup_summary(s.splitlines())
                and "s30/develop" not in popup_summary(s.splitlines())
                and not popup_show_all_checked(s.splitlines()),
                "Show All 下 Space 选择 develop 后解除 Show All",
            )
            lines = tui.screen_text().splitlines()
            pop = popup_text(lines)
            checks = popup_branch_checks(lines)
            assert checks.get("develop") is True, f"develop 行应勾选：{checks}\n{pop}"
            assert all(not v for k, v in checks.items() if k != "develop"), (
                f"只应勾选 develop：{checks}\n{pop}"
            )
            assert not popup_show_all_checked(lines), "Show All 应解除勾选"
            wait_commit_graph_has(tui, "DEVELOP_ONLY", "只选 develop 后其提交在图中")
            for marker in ("YAOJ_ONLY", "S30_ONLY", "origin/remote-only"):
                wait_commit_graph_gone(tui, marker, f"只选 develop 后 {marker} 从图中消失")
            header_y, icon_x, gear_x, header_row = header_info(tui)
            assert "develop" in header_row, f"标题行应显示 develop 摘要：{header_row!r}"
            assert "¥" in header_row, f"过滤生效时过滤入口仍应显示 ¥：{header_row!r}"
            assert "$ All Branches" not in header_row, (
                f"过滤生效后不应再显示 $ All Branches：{header_row!r}"
            )
            assert "yaoj/40g-otp" not in header_row
            active_style = tui.cell_style(icon_x, header_y)
            assert active_style[1] != inactive_style[1], (
                f"过滤生效时图标应高亮（蓝/强调底色）：inactive={inactive_style} active={active_style}"
            )

            # 输入过滤词：只匹配当前未选的 s30/develop；Show All 仍未勾；
            # 高亮回到首个匹配分支。
            tui.send("s3", settle=0.35)
            wait_for(
                tui,
                lambda s: len(popup_branch_order(s.splitlines())) == 1
                and "s30/develop" in popup_branch_order(s.splitlines())[0][1]
                and not popup_show_all_checked(s.splitlines()),
                "输入 s3 后列表只剩 s30/develop",
            )
            lines = tui.screen_text().splitlines()
            assert "s30/develop" in popup_selected_row(lines)
            assert popup_branch_checks(lines).get("s30/develop") is False
            assert "develop" in popup_summary(lines)
            assert "s30/develop" not in popup_summary(lines)
            # 显式模式下 Space 勾选 s30/develop（多选）：摘要按时间顺序变为
            # develop & s30/develop，S30_ONLY 回到图中。
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "develop & s30/develop" in popup_summary(s.splitlines())
                and popup_branch_checks(s.splitlines()).get("s30/develop") is True,
                "显式模式下 Space 多选 s30/develop",
            )
            wait_commit_graph_has(tui, "S30_ONLY", "选中 s30/develop 后其提交回到图中")
            # 再按 Space 取消 s30/develop：回到只选 develop。
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("s30/develop") is False
                and "develop" in popup_summary(s.splitlines())
                and "s30/develop" not in popup_summary(s.splitlines()),
                "再次 Space 取消 s30/develop",
            )
            wait_commit_graph_gone(tui, "S30_ONLY", "取消 s30/develop 后其提交消失")
            # 无匹配搜索：显示 No branches，Show All 仍未勾，摘要保持 develop。
            tui.send("z", settle=0.35)
            wait_for(
                tui,
                lambda s: "No branches" in popup_text(s.splitlines())
                and len(popup_branch_order(s.splitlines())) == 0
                and not popup_show_all_checked(s.splitlines()),
                "无匹配时显示 No branches",
            )
            assert "develop" in popup_summary(tui.screen_text().splitlines())
            tui.send(b"\x7f\x7f\x7f", settle=0.35)
            wait_for(
                tui,
                lambda s: len(popup_branch_order(s.splitlines())) == 5
                and popup_branch_checks(s.splitlines()).get("develop") is True,
                "清空过滤词后恢复 5 个分支且仍只选 develop",
            )
            assert "yaoj/40g-otp" in popup_selected_row(tui.screen_text().splitlines()), (
                "清空过滤词后高亮回到第一个分支"
            )

            # 显式模式下鼠标点击 yaoj/40g-otp 行多选；再点击 develop 取消它。
            click_popup_text(tui, "yaoj/40g-otp", branch_row=True)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("yaoj/40g-otp") is True
                and popup_branch_checks(s.splitlines()).get("develop") is True
                and "yaoj/40g-otp & develop" in popup_summary(s.splitlines()),
                "鼠标点击 yaoj/40g-otp 多选",
            )
            wait_commit_graph_has(tui, "YAOJ_ONLY", "选中 yaoj/40g-otp 后其提交回到图中")
            click_popup_text(tui, "develop", branch_row=True)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("develop") is False
                and popup_branch_checks(s.splitlines()).get("yaoj/40g-otp") is True
                and "develop" not in popup_summary(s.splitlines()),
                "鼠标点击 develop 取消勾选",
            )
            wait_commit_graph_gone(tui, "DEVELOP_ONLY", "取消 develop 后其提交消失")

            # 鼠标点击 Show All 选项行：重新进入逻辑全选；只勾 Show All，分支
            # 行全部不勾，摘要回到 Show All，标题行显示 `¥ $ All Branches`，
            # 图恢复全部分支。
            click_popup_show_all(tui)
            wait_for(
                tui,
                lambda s: popup_show_all_checked(s.splitlines())
                and all(not v for v in popup_branch_checks(s.splitlines()).values())
                and "Show All" in popup_summary(s.splitlines()),
                "点击 Show All 恢复 Show All 模式",
            )
            wait_commit_graph_has(tui, "DEVELOP_ONLY", "Show All 恢复后 DEVELOP_ONLY 回到图中")
            wait_commit_graph_has(tui, "S30_ONLY", "Show All 恢复后 S30_ONLY 回到图中")
            wait_commit_graph_has(tui, "origin/remote-only", "Show All 恢复后远端分支回到图中")
            header_y, icon_x, gear_x, header_row = header_info(tui)
            assert "$ All Branches" in header_row and "¥" in header_row, (
                f"Show All 模式下标题行应显示 ¥ $ All Branches：{header_row!r}"
            )
            assert "yaoj/40g-otp" not in header_row and "develop" not in header_row, (
                f"Show All 模式下标题不应显示已选分支名：{header_row!r}"
            )
            assert tui.cell_style(icon_x, header_y)[1] == inactive_style[1], (
                "Show All 模式下图标应恢复未激活样式"
            )
            # Show All 模式下再按 Space（高亮仍在 Show All 行）：保持全选无变化。
            tui.send(SPACE, settle=0.3)
            lines = tui.screen_text().splitlines()
            assert popup_show_all_checked(lines)
            assert all(not v for v in popup_branch_checks(lines).values())

            # Show All 模式下 Ctrl+J 到第一个分支并 Space：只选 yaoj/40g-otp；
            # 再按 Space 取消它，进入全不选状态。
            tui.send(CTRL_J, settle=0.2)
            assert "yaoj/40g-otp" in popup_selected_row(tui.screen_text().splitlines())
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("yaoj/40g-otp") is True
                and not popup_show_all_checked(s.splitlines())
                and "yaoj/40g-otp" in popup_summary(s.splitlines()),
                "Show All 下选择 yaoj/40g-otp 只保留该分支",
            )
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "(no branches selected)" in popup_summary(s.splitlines())
                and not popup_show_all_checked(s.splitlines())
                and all(not v for v in popup_branch_checks(s.splitlines()).values()),
                "取消最后一个分支后显示 (no branches selected)",
            )
            wait_for(
                tui,
                lambda s: "(none)" in header_info(tui)[3],
                "全不选后标题行摘要显示 (none)",
            )
            for marker in ("YAOJ_ONLY", "DEVELOP_ONLY", "S30_ONLY", "origin/remote-only"):
                wait_commit_graph_gone(tui, marker, f"全不选后 {marker} 从图中消失")
            # 鼠标点击 Show All 选项行：恢复逻辑全选。
            click_popup_show_all(tui)
            wait_for(
                tui,
                lambda s: popup_show_all_checked(s.splitlines())
                and all(not v for v in popup_branch_checks(s.splitlines()).values())
                and "Show All" in popup_summary(s.splitlines()),
                "全不选后点击 Show All 恢复全选",
            )
            wait_commit_graph_has(tui, "YAOJ_ONLY", "恢复 Show All 后 YAOJ_ONLY 回到图中")
            wait_commit_graph_has(tui, "DEVELOP_ONLY", "恢复 Show All 后 DEVELOP_ONLY 回到图中")
            wait_commit_graph_has(tui, "origin/remote-only", "恢复 Show All 后远端分支回到图中")
            header_y, _, _, header_row = header_info(tui)
            assert "$ All Branches" in header_row, (
                f"恢复 Show All 后标题行应显示 $ All Branches：{header_row!r}"
            )
            assert "(none)" not in header_row and "yaoj/40g-otp" not in header_row, (
                f"恢复 Show All 后标题不应残留 (none)/分支名：{header_row!r}"
            )

            # Show All 状态下 Ctrl+R 关闭 Show Remote Branches：远端分支从列表和
            # 提交图消失；可见分支仍全选（Show All 保持勾选、本地分支不勾）。
            tui.send(CTRL_R, settle=0.6)
            wait_for(
                tui,
                lambda s: "[ ] Show Remote Branches" in popup_text(s.splitlines())
                and "origin/remote-only" not in popup_text(s.splitlines())
                and popup_show_all_checked(s.splitlines())
                and all(not v for v in popup_branch_checks(s.splitlines()).values()),
                "关闭 Show Remote Branches 后仍为 Show All 且远端行消失",
            )
            wait_commit_graph_gone(tui, "origin/remote-only", "关闭远端后远端分支提交从图中消失")
            # 重新打开远端开关：远端分支回到列表与提交图，Show All 保持勾选。
            tui.send(CTRL_R, settle=0.6)
            wait_for(
                tui,
                lambda s: "[\u2713] Show Remote Branches" in popup_text(s.splitlines())
                and "origin/remote-only" in popup_text(s.splitlines())
                and popup_show_all_checked(s.splitlines()),
                "重新打开 Show Remote Branches 后远端行回到列表",
            )
            wait_commit_graph_has(tui, "origin/remote-only", "重新打开远端后远端分支回到图中")

            # Esc 关闭；鼠标悬浮过滤图标/齿轮给出入口与快捷键提示。
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "Esc 关闭过滤弹层")
            header_y, icon_x, gear_x, header_row = header_info(tui)
            hover_cell(tui, icon_x, header_y, settle=0.25)
            wait_for(tui, lambda s: "Filter Branches (F)" in s, "过滤图标悬浮提示")
            hover_cell(tui, gear_x, header_y, settle=0.25)
            wait_for(tui, lambda s: "COMMITS Settings (S)" in s, "齿轮悬浮提示")

            # 鼠标点击过滤图标打开弹层；用键盘多选 yaoj、develop、
            # origin/remote-only（过程中先选 s30/develop 再取消）。
            click_cell(tui, icon_x, header_y, settle=0.45)
            wait_for(
                tui,
                lambda s: "Filter Branches..." in s and popup_show_all_checked(s.splitlines()),
                "点击图标打开过滤弹层（Show All）",
            )
            assert "yaoj/40g-otp" in popup_selected_row(tui.screen_text().splitlines())
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("yaoj/40g-otp") is True
                and not popup_show_all_checked(s.splitlines()),
                "Show All 下按 Space 只选 yaoj/40g-otp",
            )
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "yaoj/40g-otp & develop" in popup_summary(s.splitlines())
                and popup_branch_checks(s.splitlines()).get("develop") is True,
                "多选 develop",
            )
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("s30/develop") is True,
                "多选 s30/develop",
            )
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: popup_branch_checks(s.splitlines()).get("origin/remote-only") is True
                and "s30/develop & origin/remote-o" in popup_summary(s.splitlines()),
                "多选 origin/remote-only",
            )
            tui.send(CTRL_K, settle=0.2)
            tui.send(SPACE, settle=0.6)
            want_summary = "yaoj/40g-otp, develop & origin/remote-only"
            wait_for(
                tui,
                lambda s: want_summary in popup_summary(s.splitlines())
                and popup_branch_checks(s.splitlines()).get("s30/develop") is False,
                f"取消 s30/develop 后摘要为 {want_summary!r}",
            )
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "关闭过滤弹层")

            # 过滤生效时标题摘要截断并高亮，悬浮摘要 tooltip 显示完整分支名。
            header_y, icon_x, gear_x, header_row = header_info(tui)
            assert "yaoj/40g-otp," in header_row and "\u2026" in header_row, (
                f"标题摘要应处于截断状态：{header_row!r}"
            )
            assert tui.cell_style(icon_x, header_y)[1] != inactive_style[1], (
                "过滤生效时图标应高亮"
            )
            hover_cell(tui, icon_x + 3, header_y, settle=0.25)
            wait_for(tui, lambda s: want_summary in s, f"悬浮显示完整分支名 {want_summary!r}")

            # 恢复 Show All：打开弹层点击 Show All，再 Esc 关闭，图回到全量。
            click_cell(tui, icon_x, header_y, settle=0.45)
            wait_for(tui, lambda s: "Filter Branches..." in s, "打开过滤弹层以恢复 Show All")
            click_popup_show_all(tui)
            wait_for(
                tui,
                lambda s: popup_show_all_checked(s.splitlines())
                and all(not v for v in popup_branch_checks(s.splitlines()).values()),
                "点击 Show All 恢复逻辑全选",
            )
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "关闭过滤弹层")
            wait_commit_graph_has(tui, "SIDE_ONLY", "恢复 Show All 后 merge 第二父 SIDE_ONLY 回到图中")
            wait_commit_graph_has(tui, "stash@{0}", "恢复 Show All 后 stash 行仍在图中")
            wait_commit_graph_has(tui, "TAG_ONLY", "恢复 Show All 后 TAG_ONLY 仍在图中")

            # 未勾选 first-parent 时（图 1）：merge 提交应显示第二父侧线。
            wait_for(
                tui,
                lambda s: "MERGE_SIDE" in commit_graph_line(s, "MERGE_SIDE")
                and "\u256e" in commit_graph_line(s, "MERGE_SIDE"),
                "未勾选 first-parent 时显示 merge 第二父侧线（图 1）",
            )

            # 鼠标点击齿轮打开 COMMITS Settings。
            header_y, icon_x, gear_x, _ = header_info(tui)
            click_cell(tui, gear_x, header_y, settle=0.45)
            wait_for(tui, lambda s: "COMMITS Settings" in s, "点击齿轮打开设置弹层")
            lines = tui.screen_text().splitlines()
            pop = popup_text(lines)
            for label in (
                "Show Stashes",
                "Show Tags",
                "Include commits only mentioned by reflogs",
                "Only follow the first parent of commits",
                "(i)",
            ):
                assert label in pop, f"设置弹层缺少 {label!r}：\n{pop}"
            sel = popup_selected_row(lines)
            assert "[\u2713] Show Stashes" in sel, f"初始高亮 Show Stashes：{sel!r}"
            assert "[\u2713] Show Tags" in pop and "[ ] Include commits only mentioned by reflogs" in pop
            assert "[ ] Only follow the first parent of commits" in pop

            # Ctrl+J 移到第 3 项：显示对应 (i) 说明行。
            tui.send(CTRL_J, settle=0.2)
            tui.send(CTRL_J, settle=0.2)
            wait_for(
                tui,
                lambda s: "Include commits that only reflog entries mention."
                in popup_text(s.splitlines()),
                "reflogs 选项的 (i) 说明",
            )
            assert "reflogs" in popup_selected_row(tui.screen_text().splitlines())

            # Ctrl+J 到第 4 项：完整显示图 3 的 first-parent 详细说明（折行后
            # 去掉边框合并空白应与原文一致）；再按 Ctrl+J 回绕第 1 项。
            first_parent_info = (
                "Instead of following all parents of commits, only follow the first "
                "parent when discovering the commits to load."
            )
            tui.send(CTRL_J, settle=0.2)
            wait_for(
                tui,
                lambda s: first_parent_info in popup_plain_text(s.splitlines()),
                "first-parent 选项的图 3 详细说明（完整不截断）",
            )
            tui.send(CTRL_J, settle=0.2)
            assert "Show Stashes" in popup_selected_row(tui.screen_text().splitlines()), (
                "设置列表 Ctrl+J 也应首尾循环"
            )

            # Show Stashes 关：stash 行消失。
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[ ] Show Stashes" in popup_text(s.splitlines()),
                "Show Stashes 取消勾选",
            )
            wait_commit_graph_gone(tui, "stash@{0}", "关闭 Show Stashes 后 stash 行消失")

            # Show Tags 关：仅标签可达的提交消失。
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[ ] Show Tags" in popup_text(s.splitlines()),
                "Show Tags 取消勾选",
            )
            wait_commit_graph_gone(tui, "TAG_ONLY", "关闭 Show Tags 后仅标签可达提交消失")

            # Include commits only mentioned by reflogs 开：reflog-only 提交出现。
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[\u2713] Include commits only mentioned by reflogs"
                in popup_text(s.splitlines()),
                "Include commits only mentioned by reflogs 勾选",
            )
            wait_commit_graph_has(tui, "REFLOG_ONLY", "开启 reflogs 后 reflog-only 提交出现")

            # 关掉 reflogs，再开 Only follow the first parent：SIDE_ONLY（merge
            # 的第二父）消失；再关掉后 SIDE_ONLY 回来。
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[ ] Include commits only mentioned by reflogs"
                in popup_text(s.splitlines()),
                "reflogs 取消勾选",
            )
            wait_commit_graph_gone(tui, "REFLOG_ONLY", "关闭 reflogs 后 reflog-only 提交消失")
            tui.send(CTRL_J, settle=0.2)
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[\u2713] Only follow the first parent of commits"
                in popup_text(s.splitlines()),
                "Only follow the first parent of commits 勾选",
            )
            wait_commit_graph_gone(tui, "SIDE_ONLY", "开启 first-parent 后第二父提交消失")
            # 图 2：勾选后 merge 只沿第一父，不应再画第二父侧线。
            wait_for(
                tui,
                lambda s: "MERGE_SIDE" in commit_graph_line(s, "MERGE_SIDE")
                and "\u256e" not in commit_graph_line(s, "MERGE_SIDE"),
                "勾选 first-parent 后 merge 只沿第一父、无第二父侧线（图 2）",
            )
            tui.send(SPACE, settle=0.6)
            wait_for(
                tui,
                lambda s: "[ ] Only follow the first parent of commits"
                in popup_text(s.splitlines()),
                "first-parent 取消勾选",
            )
            wait_commit_graph_has(tui, "SIDE_ONLY", "关闭 first-parent 后第二父提交恢复")
            wait_for(
                tui,
                lambda s: "MERGE_SIDE" in commit_graph_line(s, "MERGE_SIDE")
                and "\u256e" in commit_graph_line(s, "MERGE_SIDE"),
                "取消 first-parent 后恢复 merge 第二父侧线（图 1）",
            )

            # Esc 关闭，再按 S 打开：当前会话内的选项值保留。
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "COMMITS Settings" not in s, "Esc 关闭设置弹层")
            tui.send(b"s", settle=0.45)
            wait_for(tui, lambda s: "COMMITS Settings" in s, "按 S 重新打开设置弹层")
            pop = popup_text(tui.screen_text().splitlines())
            assert "[ ] Show Stashes" in pop and "[ ] Show Tags" in pop
            assert "[ ] Include commits only mentioned by reflogs" in pop
            assert "[ ] Only follow the first parent of commits" in pop

            # 点击弹层外关闭。
            lines = tui.screen_text().splitlines()
            click_cell(tui, 140, 5, settle=0.35)
            wait_for(tui, lambda s: "COMMITS Settings" not in s, "点击弹层外关闭设置弹层")

            # 过滤热区：未过滤（Show All）时标题行显示 `¥ $ All Branches`，点击
            # 图标、摘要或到齿轮之间任意空白都应打开过滤弹层，而不是误触 COMMITS 折叠。
            wait_commit_graph_has(tui, "MERGE_SIDE", "过滤热区验证前图仍可见")
            header_y, icon_x, gear_x, header_row = header_info(tui)
            assert "$ All Branches" in header_row, (
                f"未过滤时标题行应显示 $ All Branches：{header_row!r}"
            )
            assert "yaoj/40g-otp" not in header_row and "develop" not in header_row, (
                f"未过滤时标题不应显示分支名摘要：{header_row!r}"
            )
            blank_x = (icon_x + gear_x) // 2
            assert icon_x < blank_x < gear_x, f"过滤热区空白坐标异常：{blank_x}"
            click_cell(tui, blank_x, header_y, settle=0.45)
            wait_for(
                tui,
                lambda s: "Filter Branches..." in s and "Show Remote Branches" in s,
                "点击过滤热区空白打开 Filter Branches 弹层",
            )
            wait_commit_graph_has(tui, "MERGE_SIDE", "点击过滤热区空白后 COMMITS 未被折叠")
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "Esc 关闭过滤弹层")

            # 点击 ▾ COMMITS 标题文字折叠 COMMITS：图行消失。
            header_y, icon_x, gear_x, _ = header_info(tui)
            click_cell(tui, icon_x - 4, header_y, settle=0.45)
            wait_commit_graph_gone(tui, "MERGE_SIDE", "点击 ▾ COMMITS 标题折叠后图行消失")

            # 折叠状态下点击过滤热区空白：打开过滤弹层并自动展开 COMMITS
            # 显示提交图。
            header_y, icon_x, gear_x, _ = header_info(tui)
            blank_x = (icon_x + gear_x) // 2
            click_cell(tui, blank_x, header_y, settle=0.45)
            wait_for(
                tui,
                lambda s: "Filter Branches..." in s and "Show Remote Branches" in s,
                "折叠时点击过滤热区空白打开 Filter Branches 弹层",
            )
            wait_commit_graph_has(tui, "MERGE_SIDE", "点击过滤热区后自动展开 COMMITS 显示提交")
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "Esc 关闭过滤弹层")
            print("COMMITS branch filter & settings Real PTY test passed.")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
