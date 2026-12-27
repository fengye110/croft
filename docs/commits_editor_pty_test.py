#!/usr/bin/env python3
"""COMMITS 在编辑器区打开的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘路径验证：

* SOURCE CONTROL 标题行只保留 `⋯` / `↻`；“在编辑区打开 COMMITS”的 `↗`
  位于侧栏 COMMITS 标题行右侧、`?` 左侧，悬浮显示
  `Open COMMITS in Editor (Ctrl+Alt+G)` tooltip；在仓库中点击后把 COMMITS
  作为编辑器标签页打开（像打开文件一样），焦点交给编辑区，状态栏显示
  `Opened COMMITS in Editor`；
* 键盘也能打开：`Ctrl+Alt+G`（Linux kitty CSI-u、传统 Meta+Ctrl、xterm
  modifyOtherKeys=2 以及分块到达的 `CSI 27;7;103~`）和命令面板
  `Git: Open COMMITS in Editor`（hint 显示 `Ctrl + Alt + G`）；打开后编辑区
  完整显示 `▾ COMMITS ¥ $ All Branches ... ? *` 标题行、查找/设置入口，以及
  摘要、短 hash、作者、日期列；侧栏不再重复绘制 COMMITS；编辑器里的 COMMITS
  标题行不重复画 `↗`；
* 编辑器 COMMITS 标题行的过滤/查找/设置在悬浮时显示 tooltip，点击或键盘
  `/`、`f`、`s`、`Ctrl+F` 都能打开对应弹层；`r` 刷新；Tab/BackTab 不把
  键盘交给侧栏，仍是图在响应；
* Filter Branches 弹层点击分支行实际改变图（只显示所选分支），点击 Show
  All 恢复；COMMITS Settings 弹层点击 `Only follow the first parent of
  commits` 实际改变图（合并第二父的可达提交消失），再次点击恢复；
* Find Commit 按 commit message 查找、跳转并居中，关闭弹层后 Enter 打开
  详情；`Ctrl+F` 在 COMMITS 视图下打开查找而不是编辑器查找；
* 鼠标点击 commit / working tree 行、键盘 ↑/↓ 移动选中都会更新侧栏
  CHANGES/COMMIT 详情；右键提交行会弹出提交菜单（包含 Cherry-Pick /
  Revert / Copy Commit Hash 等）；
* merge 提交上按 `j` 打开分支选择弹窗，Esc 取消不改变选中，向下选择第二
  个分支并 Enter 跳转；单候选提交按 `j` 直接跳转；
* 编辑器内滚轮滚动图并保持当前选中；拖动滚动条跳到底部；
* Alt+J/K 切换编辑器标签会恢复/隐藏侧栏 COMMITS；切到其他标签后点击侧栏
  标题行的 `↗` 复用已有 COMMITS 标签；Vim 模式用 `Alt+W`（窗口前缀语义下的
  `Ctrl+W` 留给分栏导航）、非 Vim 模式用 `Ctrl+W`，以及点击标签的 `✕` 关闭
  后侧栏恢复 COMMITS；
* 编辑器分栏后，Vim 模式的 `Ctrl+W` `l` / `h` 在 COMMITS 与 notes.txt 分栏
  之间导航；非活动组里的 COMMITS 标签页仍只读绘制；焦点在另一个 notes.txt
  分栏时按 `f` 不会打开 Filter Branches；点击非活动分栏的 COMMITS 行会切换
  焦点并在随后点击时正常交互；
* 文本标签打开内联查找栏（非 Vim 模式用 `Ctrl+F`，Vim 模式用 `Cmd+F` 的
  kitty CSI-u 转发字节）后，通过 `Ctrl+Alt+G` 新建或复用 COMMITS 标签、或
  鼠标点击已有 COMMITS 标签，都会关闭查找栏，COMMITS 可直接响应 `f` /
  `Ctrl+F` 等键；切回文本标签时查找栏不残留；文本标签在 Vim Insert 模式
  切到 COMMITS 时退出 INSERT，切回后回到 NORMAL；
* 编辑器 COMMITS 里的 Ctrl+点击（真实 SGR 鼠标字节）以当前选中 commit 为左、
  点击行为右进入比较详情并保持选中行不变；右键提交行的 Select for Compare
  设置基准后可右键另一行执行 Compare with Selected 进入比较详情，侧栏 COMMIT
  显示两条 message、CHANGES 更新为该比较的差异文件列表。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commits_editor_pty_test.py

可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
CTRL_SHIFT_P = b"\x1b[112;6u"
CTRL_F = b"\x06"
CMD_F = b"\x1b[102;9u"  # kitty CSI-u Cmd+F（iTerm2/Ghostty 转发字节）
CTRL_W = b"\x17"
ALT_W = b"\x1b[119;3u"
ESC = b"\x1b"
ENTER = b"\r"
DOWN = b"\x1b[B"
UP = b"\x1b[A"
TAB = b"\t"
BACKTAB = b"\x1b[Z"
ALT_J = b"\x1b[106;3u"
ALT_K = b"\x1b[107;3u"
OPEN_COMMITS_KITTY = b"\x1b[103;7u"  # kitty CSI-u Ctrl+Alt+G
OPEN_COMMITS_META = b"\x1b\x07"  # 传统终端的 Meta + Ctrl+G
OPEN_COMMITS_XTERM = b"\x1b[27;7;103~"  # xterm modifyOtherKeys=2 Ctrl+Alt+G
ARROW_OPEN = "\u2197"
BEIJING_TZ = timezone(timedelta(hours=8))
HOVER_DELAY = 1.05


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


def short(ws: Path, rev: str = "HEAD") -> str:
    return git(ws, "rev-parse", "--short", rev).strip()


def make_repo(ws: Path) -> None:
    """构造含 merge 第二父、保留分支、线性提交与多行工作区改动的仓库。

    删除 side 分支但保留它的提交通过 merge 第二父可达，用来验证 first-parent
    设置确实改变图；保留 feature/demo 分支用来验证分支过滤与 j 分支选择。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    git(ws, "config", "user.name", "Test")
    git(ws, "config", "user.email", "test@example.com")
    (ws / ".git" / "info" / "exclude").write_text(".home/\n")
    (ws / "notes.txt").write_text("one\ntwo\nthree\nfour\nfive\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "init")
    for i in range(1, 21):
        git(ws, "commit", "--allow-empty", "-m", f"commit number {i}")
    # side 分支提交只通过 merge 第二父可达，之后删掉分支。
    git(ws, "checkout", "-b", "side")
    git(ws, "commit", "--allow-empty", "-m", "side work")
    git(ws, "checkout", "main")
    git(ws, "merge", "--no-ff", "side", "-m", "merge side")
    git(ws, "branch", "-D", "side")
    for i in range(21, 31):
        git(ws, "commit", "--allow-empty", "-m", f"commit number {i}")
    # 保留 feature/demo 分支，并在 main 上 merge，形成双父提交与分支筛选目标。
    git(ws, "checkout", "-b", "feature/demo", "HEAD~5")
    git(ws, "commit", "--allow-empty", "-m", "feature unique")
    git(ws, "checkout", "main")
    git(ws, "merge", "--no-ff", "feature/demo", "-m", "merge feature")
    (ws / "notes.txt").write_text("one\ntwo\nthree\nfour\nfive\nchanged\n")


def click(
    tui: vt.RealCroftPty,
    col0: int,
    row0: int,
    settle: float = 0.35,
    button: int = 0,
) -> None:
    tui.send(
        f"\x1b[<{button};{col0 + 1};{row0 + 1}M\x1b[<{button};{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def hover_dwell(tui: vt.RealCroftPty, col0: int, row0: int) -> None:
    tui.send(f"\x1b[<35;{col0 + 1};{row0 + 1}M", settle=0.05)
    time.sleep(HOVER_DELAY)
    tui.pump(0.25)


def move_away(tui: vt.RealCroftPty) -> None:
    """把指针移到终端底部空白行，清掉悬浮提示。"""
    tui.send(f"\x1b[<35;3;{tui.rows - 1}M", settle=0.05)
    tui.pump(0.2)


def wheel(tui: vt.RealCroftPty, col0: int, row0: int, up: bool, n: int = 1) -> None:
    button = 64 if up else 65
    for _ in range(n):
        tui.send(f"\x1b[<{button};{col0 + 1};{row0 + 1}M", settle=0.06)
    tui.pump(0.35)


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def find_cell(
    screen: str, needle: str, after_row: int = 0, start_col: int = 0
) -> tuple[int, int] | None:
    for y, line in enumerate(screen.splitlines()):
        if y < after_row:
            continue
        x = line.find(needle, start_col)
        if x >= 0:
            return x, y
    return None


def compact(screen: str) -> str:
    return re.sub(r"\s+", "", screen)


def sidebar_geometry(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def sidebar_text(screen: str) -> str:
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    return "\n".join(line[left + 1 : right] for line in lines if left < len(line))


def editor_text(screen: str) -> str:
    lines = screen.splitlines()
    if not lines:
        return ""
    left, right = sidebar_geometry(lines)
    return "\n".join(line[right + 1 :] for line in lines if len(line) > right + 1)


def sidebar_has_commits(screen: str) -> bool:
    side = sidebar_text(screen)
    return "COMMITS" in side and "working tree" in side


def sidebar_commits_header(tui: vt.RealCroftPty) -> tuple[int, int, int, str]:
    """返回侧栏 COMMITS 标题行 `(行, ↗ 列, ? 列, 行文本)`，并验证 ↗ 在 ? 左侧。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if y == 0:
            continue
        body = line[left + 1 : right]
        if "COMMITS" in body and "?" in body and "*" in body:
            arrow = line.find(ARROW_OPEN, left + 1, right)
            question = line.find("?", left + 1, right)
            assert arrow >= 0, f"侧栏 COMMITS 标题行没有 ↗ 图标：{line!r}"
            assert arrow < question, f"侧栏 COMMITS 的 ↗ 应在 ? 左侧：{line!r}"
            return y, arrow, question, line
    raise AssertionError("找不到侧栏 COMMITS 标题行：\n" + "\n".join(lines))


def assert_sidebar_open_button(tui: vt.RealCroftPty) -> tuple[int, int]:
    y, arrow, _question, _line = sidebar_commits_header(tui)
    return arrow, y


def click_sidebar_open_button(tui: vt.RealCroftPty, settle: float = 0.9) -> str:
    arrow, y = assert_sidebar_open_button(tui)
    click(tui, arrow, y, settle=settle)
    return wait_editor_open(tui)


def wait_sidebar_commits(tui: vt.RealCroftPty, present: bool, what: str) -> str:
    return wait_for(
        tui,
        lambda s: sidebar_has_commits(s) == present,
        ("显示" if present else "隐藏") + what + "时的侧栏 COMMITS",
    )


def selected_editor_row(screen: str) -> str:
    for line in editor_text(screen).splitlines():
        if "\u258e" in line:
            return line
    raise AssertionError(f"编辑区提交图找不到选中行（▎）：\n{screen}")


def selected_contains(screen: str, needle: str) -> bool:
    return any(
        "\u258e" in line and needle in line
        for line in editor_text(screen).splitlines()
    )


def editor_header(tui: vt.RealCroftPty) -> tuple[int, int, int, int, str]:
    """返回编辑器 COMMITS 标题行 `(行, 过滤入口列, 查找列, 设置列, 行文本)`。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if y == 0 or right >= len(line):
            continue
        body = line[right + 1 :]
        if "COMMITS" in body and ("All Branches" in body or "\u00a5" in body):
            find_x = right + 1 + body.rindex("?")
            settings_x = right + 1 + body.rindex("*")
            filter_x = right + 1 + body.index("COMMITS") + 1
            return y, filter_x, find_x, settings_x, line
    raise AssertionError("找不到编辑器 COMMITS 标题行：\n" + "\n".join(lines))


def wait_editor_open(
    tui: vt.RealCroftPty, timeout: float = 8.0, require_status: bool = True
) -> str:
    def ready(s: str) -> bool:
        if require_status and "Opened COMMITS in Editor" not in s:
            return False
        return any(
            "COMMITS" in line and ("All Branches" in line or "\u00a5" in line)
            for line in editor_text(s).splitlines()
        )

    screen = wait_for(tui, ready, "在编辑器区打开 COMMITS", timeout)
    # 编辑器标签栏出现 COMMITS 标签。
    top = screen.splitlines()[0]
    assert "COMMITS" in top and "\u2715" in top, f"编辑器标签栏没有 COMMITS 标签：{top!r}"
    return screen


def wait_popup(tui: vt.RealCroftPty, title: str) -> str:
    return wait_for(tui, lambda s: title in s, f"打开 {title} 弹层")


def assert_sidebar_commits_hidden(screen: str) -> None:
    assert not sidebar_has_commits(screen), (
        f"编辑器显示 COMMITS 时侧栏不应再绘制 COMMITS：\n{sidebar_text(screen)}"
    )


def assert_sidebar_commits_shown(screen: str) -> None:
    assert sidebar_has_commits(screen), (
        f"侧栏应恢复显示 COMMITS：\n{sidebar_text(screen)}"
    )


def open_filter_by_click(tui: vt.RealCroftPty) -> str:
    header_y, _fx, _find_x, _set_x, line = editor_header(tui)
    col = line.index("All Branches") if "All Branches" in line else line.index("\u00a5")
    click(tui, col, header_y, settle=0.5)
    return wait_popup(tui, "Filter Branches")


def open_settings_by_click(tui: vt.RealCroftPty) -> str:
    header_y, _fx, _find_x, settings_x, _line = editor_header(tui)
    click(tui, settings_x, header_y, settle=0.5)
    return wait_popup(tui, "COMMITS Settings")


def open_find_by_click(tui: vt.RealCroftPty) -> str:
    header_y, _fx, find_x, _set_x, _line = editor_header(tui)
    click(tui, find_x, header_y, settle=0.5)
    return wait_popup(tui, "Find Commit")


def toggle_first_parent(
    tui: vt.RealCroftPty, expect_checked: bool, timeout: float = 8.0
) -> str:
    """打开设置弹窗并点击第 4 项，验证复选框状态后关闭。"""
    screen = open_settings_by_click(tui)
    row = find_cell(screen, "Only follow the first parent")
    assert row is not None, f"设置弹窗里找不到 first-parent 项：\n{screen}"
    click(tui, row[0] + 2, row[1], settle=0.55)
    want = "[✓]" if expect_checked else "[ ]"
    screen = wait_for(
        tui,
        lambda s: any(
            want in line and "Only follow the first parent" in line
            for line in s.splitlines()
        ),
        f"first-parent 设置变为 {want}",
    )
    tui.send(ESC, settle=0.35)
    return screen


def wait_after_refresh(tui: vt.RealCroftPty, pred, what: str) -> str:
    return wait_for(tui, pred, what, timeout=8.0)


def main() -> None:
    croft_bin = vt.find_croft_bin()
    today = datetime.now(BEIJING_TZ)
    today_label = f"{today.month}/{today.day}"
    with tempfile.TemporaryDirectory(prefix="croft-commits-editor-pty-") as ws_str:
        ws = Path(ws_str)
        make_repo(ws)
        notes = ws / "notes.txt"
        num25_short = short(ws, git(ws, "log", "--format=%H", "--grep=^commit number 25$", "-n1").strip())
        merge_feature_short = short(ws, git(ws, "log", "--format=%H", "--grep=^merge feature$", "-n1").strip())
        merge_side_short = short(ws, git(ws, "log", "--format=%H", "--grep=^merge side$", "-n1").strip())
        feature_short = short(ws, "feature/demo")
        base_short = short(ws, "feature/demo~1")

        # 字符回退模式下每个提交占两行（节点行 + 连线行）；40 行视口放不下
        # merge side/side work，用 60 行让初始图能看到它们，同时内容仍高于
        # 视口以保留滚动条/滚轮验证。
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=60,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            wait_sidebar_commits(tui, True, "首次打开 Source Control")
            tui.pump(0.4)

            # --- 1) 侧栏 COMMITS 标题行 ↗、tooltip、快捷键/命令面板/点击打开 ---
            screen = tui.screen_text()
            top_title = screen.splitlines()[1]
            assert ARROW_OPEN not in top_title, (
                f"SOURCE CONTROL 顶部标题行不应再画 ↗：{top_title!r}"
            )
            arrow_x, commits_header_y = assert_sidebar_open_button(tui)
            hover_dwell(tui, arrow_x, commits_header_y)
            assert "Open COMMITS in Editor (Ctrl+Alt+G)" in tui.screen_text(), (
                "悬浮侧栏 COMMITS 标题行 ↗ 应显示带快捷键的 tooltip"
            )
            move_away(tui)

            # 键盘：kitty CSI-u Ctrl+Alt+G 打开；Alt+W（Vim 模式）关闭并恢复侧栏。
            tui.send(OPEN_COMMITS_KITTY, settle=0.8)
            screen = wait_editor_open(tui)
            assert_sidebar_commits_hidden(screen)
            tui.send(ALT_W, settle=0.6)
            wait_for(tui, lambda s: "COMMITS" not in s.splitlines()[0], "Alt+W 关闭 COMMITS 标签")
            wait_sidebar_commits(tui, True, "Alt+W 关闭 COMMITS 标签")
            assert_sidebar_open_button(tui)

            # 键盘：传统终端的 Meta + Ctrl+G。
            tui.send(OPEN_COMMITS_META, settle=0.8)
            wait_editor_open(tui)
            tui.send(ALT_W, settle=0.6)
            wait_for(
                tui,
                lambda s: "COMMITS" not in s.splitlines()[0],
                "Meta Ctrl+Alt+G 打开后 Alt+W 关闭",
            )
            wait_sidebar_commits(tui, True, "Meta 编码关闭后")

            # 键盘：xterm modifyOtherKeys=2 编码，且序列分两块到达。
            split = len(OPEN_COMMITS_XTERM) - 2
            tui.send(OPEN_COMMITS_XTERM[:split], settle=0.1)
            tui.send(OPEN_COMMITS_XTERM[split:], settle=0.8)
            wait_editor_open(tui)
            tui.send(ALT_W, settle=0.6)
            wait_for(
                tui,
                lambda s: "COMMITS" not in s.splitlines()[0],
                "xterm 编码打开后 Alt+W 关闭",
            )
            wait_sidebar_commits(tui, True, "xterm 编码关闭后")

            # 命令面板：Git: Open COMMITS in Editor 与快捷键提示。
            tui.send(CTRL_SHIFT_P, settle=0.5)
            wait_for(
                tui,
                lambda s: "Command Palette" in s or "Type a command" in s,
                "Ctrl+Shift+P 打开命令面板",
            )
            tui.send("Open COMMITS", settle=0.5)
            screen = wait_for(
                tui,
                lambda s: "Git: Open COMMITS in Editor" in s and "1 match" in s,
                "命令面板匹配 Git: Open COMMITS in Editor",
            )
            assert "Ctrl+Alt+G" in compact(screen), (
                f"命令面板应显示快捷键 Ctrl+Alt+G：\n{screen}"
            )
            tui.send(ENTER, settle=0.8)
            wait_editor_open(tui)
            tui.send(ALT_W, settle=0.6)
            wait_for(
                tui,
                lambda s: "COMMITS" not in s.splitlines()[0],
                "命令面板打开后 Alt+W 关闭",
            )
            wait_sidebar_commits(tui, True, "命令面板关闭后")

            # 鼠标：点击侧栏 COMMITS 标题行的 ↗ 打开编辑器，进入后续主流程。
            screen = click_sidebar_open_button(tui)
            header_y, _filter_x, find_x, settings_x, line = editor_header(tui)
            assert "▾ COMMITS" in line, f"编辑器标题缺少 COMMITS 折叠头：{line!r}"
            assert "$ All Branches" in line, f"编辑器标题缺少过滤摘要：{line!r}"
            assert "?" in line and "*" in line, f"编辑器标题缺少查找/设置入口：{line!r}"
            assert line.index("$ All Branches") < find_x < settings_x, (
                f"查找/设置入口顺序不对：{line!r}"
            )
            assert ARROW_OPEN not in editor_text(screen), (
                "编辑器 COMMITS 标题行不应重复显示 ↗（已经在编辑器中）"
            )
            body = editor_text(screen)
            for text in ("merge feature", "feature unique", "merge side", "side work"):
                assert text in body, f"编辑器 COMMITS 图缺少 {text!r}：\n{body}"
            assert merge_feature_short in body, f"图中看不到短 hash {merge_feature_short}：\n{body}"
            assert "Test" in body, f"图中看不到作者列：\n{body}"
            assert today_label in body, f"图中看不到日期列 {today_label}：\n{body}"
            assert_sidebar_commits_hidden(screen)
            print(
                "COMMITS header icon, keyboard encodings, command palette and "
                "mouse click open editor COMMITS OK"
            )

            # --- 2) 编辑器标题入口 hover tooltip ---
            for needle, label in (
                (line.index("All Branches"), "Filter Branches (F)"),
                (find_x, "Find Commit (Ctrl+F)"),
                (settings_x, "COMMITS Settings (S)"),
            ):
                hover_dwell(tui, needle, header_y)
                assert label in tui.screen_text(), f"悬浮 COMMITS 标题入口应显示 {label!r}"
                move_away(tui)

            # --- 3) 键盘 f / s / / / Ctrl+F / r 都在编辑器 COMMITS 中生效 ---
            tui.send("f", settle=0.5)
            wait_popup(tui, "Filter Branches")
            tui.send(ESC, settle=0.35)
            tui.send("s", settle=0.5)
            wait_popup(tui, "COMMITS Settings")
            tui.send(ESC, settle=0.35)
            tui.send("/", settle=0.5)
            wait_popup(tui, "Find Commit")
            tui.send(ESC, settle=0.35)
            tui.send(CTRL_F, settle=0.5)
            wait_popup(tui, "Find Commit")
            tui.send(ESC, settle=0.35)
            tui.send("r", settle=0.5)
            wait_for(
                tui,
                lambda s: "Refreshed Source Control" in s,
                "COMMITS 内按 r 刷新",
            )
            print("COMMITS key f/s///Ctrl+F/r work in editor view OK")

            # --- 4) Tab / BackTab 不把焦点交给侧栏 ---
            tui.send(TAB, settle=0.25)
            tui.send("f", settle=0.5)
            wait_popup(tui, "Filter Branches")
            tui.send(ESC, settle=0.35)
            tui.send(BACKTAB, settle=0.25)
            tui.send("s", settle=0.5)
            wait_popup(tui, "COMMITS Settings")
            tui.send(ESC, settle=0.35)
            print("Tab/BackTab keep focus in editor COMMITS OK")

            # --- 5) Filter Branches 鼠标点击实际改变图，再 Show All 恢复 ---
            screen = open_filter_by_click(tui)
            row = find_cell(screen, "feature/demo")
            assert row is not None, f"过滤弹窗里找不到 feature/demo：\n{screen}"
            click(tui, row[0] + 2, row[1], settle=0.6)
            tui.pump(0.5)
            tui.send(ESC, settle=0.4)
            screen = wait_after_refresh(
                tui,
                lambda s: "feature unique" in editor_text(s)
                and "merge feature" not in editor_text(s),
                "只显示 feature/demo 分支后的提交图",
            )
            header_line = editor_header(tui)[4]
            assert "feature/demo" in header_line and "$ All Branches" not in header_line, (
                f"过滤激活后标题应显示 ¥ feature/demo：{header_line!r}"
            )
            # 再按 f 打开弹层，点击 Show All 恢复。
            tui.send("f", settle=0.5)
            screen = wait_popup(tui, "Filter Branches")
            show_all = find_cell(screen, "Show All")
            assert show_all is not None, f"过滤弹窗里找不到 Show All：\n{screen}"
            click(tui, show_all[0] + 2, show_all[1], settle=0.6)
            tui.pump(0.4)
            tui.send(ESC, settle=0.4)
            wait_after_refresh(
                tui,
                lambda s: "$ All Branches" in editor_text(s)
                and "merge feature" in editor_text(s)
                and "feature unique" in editor_text(s),
                "Show All 恢复全部分支",
            )
            # 括弧粘贴进入 Filter Branches 查询框（弹层自己持有粘贴内容）。
            tui.send("f", settle=0.5)
            wait_popup(tui, "Filter Branches")
            tui.send(b"\x1b[200~feature\x1b[201~", settle=0.5)
            wait_after_refresh(
                tui,
                lambda s: any(
                    "feature" in line and line.count("│") >= 2
                    for line in s.splitlines()
                ),
                "bracketed paste 写入 Filter Branches 查询框",
            )
            tui.send(ESC, settle=0.4)
            print(
                "filter popup mouse click toggles graph, Show All restores and paste query OK"
            )

            # --- 6) COMMITS Settings 点击 first-parent 实际改变图并恢复 ---
            toggle_first_parent(tui, True)
            wait_after_refresh(
                tui,
                lambda s: "side work" not in editor_text(s)
                and "merge feature" in editor_text(s)
                and "feature unique" in editor_text(s),
                "first-parent 设置隐藏 merge 第二父独有的 side work",
            )
            toggle_first_parent(tui, False)
            wait_after_refresh(
                tui,
                lambda s: "side work" in editor_text(s),
                "取消 first-parent 后 side work 重新出现",
            )
            print("first-parent setting click changes graph and restores OK")

            # --- 7) Find Commit 查找跳转居中、Esc 关闭后 Enter 打开详情 ---
            tui.send("/", settle=0.5)
            wait_popup(tui, "Find Commit")
            tui.send("number 25", settle=0.6)
            wait_for(tui, lambda s: "1 / 1 match" in s, "按 commit message 查找有一个匹配")
            tui.send(ESC, settle=0.4)
            screen = tui.screen_text()
            assert "commit number 25" in editor_text(screen), (
                f"查找后应跳到 commit number 25：\n{editor_text(screen)}"
            )
            tui.send(ENTER, settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {num25_short}" in s,
                "Enter 打开查找选中的 commit 详情",
            )
            # 点击标题的 ? 打开查找，Esc 关闭。
            open_find_by_click(tui)
            tui.send(ESC, settle=0.35)
            print("find popup jump/Enter detail and header ? click OK")

            # --- 8) 鼠标点击 working tree / commit 行与键盘上下更新详情 ---
            tui.send("/", settle=0.4)
            tui.send("merge feature", settle=0.5)
            tui.send(ESC, settle=0.4)
            screen = tui.screen_text()
            row = find_cell(editor_text(screen), "merge feature")
            assert row is not None, f"找不到 merge feature 行：\n{screen}"
            _left, right = sidebar_geometry(screen.splitlines())
            click(tui, right + 1 + row[0] + 2, row[1], settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {merge_feature_short}" in s,
                "点击 merge feature 行更新详情",
            )
            screen = tui.screen_text()
            wt = find_cell(editor_text(screen), "working tree")
            assert wt is not None, f"找不到 working tree 行：\n{screen}"
            click(tui, right + 1 + wt[0] + 2, wt[1], settle=0.6)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s,
                "点击 working tree 行回到工作区",
            )
            tui.send(DOWN, settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {merge_feature_short}" in s,
                "Down 选中第一个提交并更新详情",
            )
            tui.send(UP, settle=0.6)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s,
                "Up 回到 working tree",
            )
            print("mouse row click and Up/Down detail sync OK")

            # --- 9) j/k：merge 节点分支选择弹窗（Esc 取消 / 下移 Enter 确认）与单候选 ---
            tui.send("/", settle=0.4)
            tui.send("merge feature", settle=0.5)
            tui.send(ESC, settle=0.4)
            screen = tui.screen_text()
            row = find_cell(editor_text(screen), "merge feature")
            assert row is not None
            click(tui, right + 1 + row[0] + 2, row[1], settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {merge_feature_short}" in s,
                "选中 merge feature",
            )
            tui.send("j", settle=0.5)
            screen = wait_for(
                tui,
                lambda s: "选择要前往的分支" in compact(s),
                "merge 提交上按 j 打开分支选择弹窗",
            )
            flat = compact(screen)
            assert "第1个分支" in flat and "第2个分支" in flat, f"分支弹窗候选不全：\n{screen}"
            assert "主父提交" in flat, f"分支弹窗缺少主父标记：\n{screen}"
            tui.send(ESC, settle=0.4)
            screen = wait_for(
                tui,
                lambda s: "选择要前往的分支" not in compact(s),
                "Esc 关闭分支选择弹窗",
            )
            assert "merge feature" in selected_editor_row(screen), (
                f"Esc 取消分支选择后仍选中 merge feature：\n{selected_editor_row(screen)!r}"
            )
            tui.send("j", settle=0.5)
            wait_for(
                tui,
                lambda s: "选择要前往的分支" in compact(s),
                "再次按 j 打开分支选择弹窗",
            )
            tui.send(DOWN, settle=0.25)
            tui.send(ENTER, settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {feature_short}" in s
                and "选择要前往的分支" not in compact(s),
                "分支弹窗下移选择 feature/demo 并 Enter 跳转",
            )
            # feature unique 只有一个父提交，按 j 直接跳到父提交，不再弹窗。
            tui.send("j", settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {base_short}" in s
                and "选择要前往的分支" not in compact(s),
                "单候选提交上按 j 直接跳到父提交",
            )
            print("j/k merge branch popup cancel/confirm and single-parent jump OK")

            # --- 10) 右键 commit 行打开提交菜单 ---
            tui.send("/", settle=0.4)
            tui.send("merge feature", settle=0.5)
            tui.send(ESC, settle=0.4)
            screen = tui.screen_text()
            row = find_cell(editor_text(screen), "merge feature")
            assert row is not None
            click(tui, right + 1 + row[0] + 2, row[1], settle=0.5, button=2)
            wait_for(
                tui,
                lambda s: "Cherry-Pick" in s and "Copy Commit Hash" in s and "Compare with Working Tree" in s,
                "右键提交行打开提交菜单",
            )
            tui.send(ESC, settle=0.35)
            wait_for(
                tui,
                lambda s: "Copy Commit Hash" not in s,
                "Esc 关闭提交右键菜单",
            )
            print("right-click commit menu in editor COMMITS OK")

            # --- 11) 滚轮滚动并保持选中；滚动条拖到底部 ---
            screen = tui.screen_text()
            wt = find_cell(editor_text(screen), "working tree")
            assert wt is not None
            click(tui, right + 1 + wt[0] + 2, wt[1], settle=0.6)
            wait_for(tui, lambda s: "Showing working changes" in s, "点击 working tree 行")
            tui.send("/", settle=0.4)
            tui.send("merge feature", settle=0.5)
            tui.send(ESC, settle=0.4)
            screen = tui.screen_text()
            assert "merge feature" in editor_text(screen)
            # 回到顶部：选中 working tree 并确保 merge feature 可见。
            wt = find_cell(editor_text(screen), "working tree")
            assert wt is not None
            click(tui, right + 1 + wt[0] + 2, wt[1], settle=0.5)
            wait_for(
                tui,
                lambda s: selected_contains(s, "working tree"),
                "滚轮测试前选中 working tree",
            )
            editor_left = right + 2
            wheel(tui, editor_left + 10, 12, up=True, n=24)
            wait_for(tui, lambda s: "merge feature" in editor_text(s), "滚轮测试前回到图顶")
            wheel(tui, editor_left + 10, 12, up=False, n=6)
            wait_for(
                tui,
                lambda s: "merge feature" not in editor_text(s)
                and selected_contains(s, "working tree"),
                "向下滚轮滚动图且不改变选中",
            )
            wheel(tui, editor_left + 10, 12, up=True, n=6)
            wait_for(
                tui,
                lambda s: "merge feature" in editor_text(s),
                "向上滚轮回到图顶",
            )
            wheel(tui, editor_left + 10, 12, up=True, n=24)
            wait_for(tui, lambda s: "merge feature" in editor_text(s), "拖动前回到图顶")
            # 找到滚动条列（背景沿行变化的列）与 thumb 顶部。面板高度随
            # 终端行数变化：把采样与拖动范围定到 PROBLEMS 面板上方的编辑区。
            lines = tui.screen_text().splitlines()
            panel_top = next(
                (
                    y
                    for y in range(len(lines) - 1, 4, -1)
                    if "PROBLEMS" in lines[y]
                ),
                tui.rows - 1,
            )
            bar_bottom = panel_top - 4
            varying = []
            for x in range(tui.cols - 15, tui.cols - 1):
                bgs = [
                    tui.cell_style(x, r)[1] for r in range(5, bar_bottom)
                ]
                if len(set(bgs)) > 1:
                    varying.append((x, bgs))
            assert varying, "找不到 COMMITS 滚动条"
            # 最右侧有背景变化的列才是滚动条；选中行整行高亮会让左边的
            # 多个列也出现背景变化，不能取 varying[0]。
            bar_x, bgs = varying[-1]
            track_bg = bgs[-1]
            thumb_rows = [r + 5 for r, bg in enumerate(bgs) if bg != track_bg]
            assert thumb_rows, "滚动条没有可见 thumb"
            press_row = thumb_rows[0]
            tui.send(f"\x1b[<0;{bar_x + 1};{press_row + 1}M", settle=0.15)
            for r in range(press_row + 1, bar_bottom):
                tui.send(f"\x1b[<32;{bar_x + 1};{r + 1}M", settle=0.04)
            tui.send(f"\x1b[<0;{bar_x + 1};{bar_bottom + 1}m", settle=0.5)
            wait_for(
                tui,
                lambda s: " init " in editor_text(s)
                and "merge feature" not in editor_text(s)
                and selected_contains(s, "working tree"),
                "拖动滚动条到底部",
            )
            wheel(tui, editor_left + 10, 12, up=True, n=24)
            wait_for(
                tui,
                lambda s: "merge feature" in editor_text(s),
                "滚轮回顶部",
            )
            print("wheel scroll keeps selection and scrollbar drag jumps to bottom OK")

            # --- 12) Alt+J/K、复用 ↗、Alt+W 与点击 ✕ 关闭后恢复侧栏 ---
            tui.send(ALT_K, settle=0.6)
            wait_sidebar_commits(tui, True, "Alt+K 切到 notes.txt")
            wait_for(tui, lambda s: "1  one" in editor_text(s), "切到 notes.txt 内容")
            tui.send(ALT_J, settle=0.7)
            wait_editor_open(tui, require_status=False)
            assert_sidebar_commits_hidden(tui.screen_text())
            # 点击 notes.txt 标签切走，再点侧栏 COMMITS 标题行 ↗ 复用已有 COMMITS 标签。
            top = tui.screen_text().splitlines()[0]
            notes_idx = top.index("notes.txt")
            click(tui, notes_idx, 0, settle=0.6)
            wait_sidebar_commits(tui, True, "点击 notes.txt 标签")
            click_sidebar_open_button(tui)
            top = tui.screen_text().splitlines()[0]
            assert top.count("COMMITS") == 1, f"复用已有 COMMITS 标签，不应新建：{top!r}"
            assert_sidebar_commits_hidden(tui.screen_text())
            # Vim 模式下用 Alt+W 关闭标签（Ctrl+W 是窗口前缀，分栏时用于导航）。
            tui.send(ALT_W, settle=0.6)
            wait_for(tui, lambda s: "COMMITS" not in s.splitlines()[0], "Alt+W 关闭 COMMITS 标签")
            wait_sidebar_commits(tui, True, "Alt+W 关闭 COMMITS 标签")
            # 再次点击侧栏 ↗ 打开（新建），点击标签上的 ✕ 关闭。
            click_sidebar_open_button(tui)
            top = tui.screen_text().splitlines()[0]
            idx = top.index("COMMITS")
            close_idx = top.index("\u2715", idx)
            click(tui, close_idx, 0, settle=0.6)
            wait_for(tui, lambda s: "COMMITS" not in s.splitlines()[0], "点击 ✕ 关闭 COMMITS 标签")
            wait_sidebar_commits(tui, True, "点击 ✕ 关闭 COMMITS 标签")
            print("Alt+J/K, reopen reuse, Alt+W and tab close restore sidebar OK")

            # --- 13) 分栏：Vim Ctrl+W 导航、非活动组只读绘制、不抢键盘、点击后交互 ---
            click_sidebar_open_button(tui)
            tui.send(ALT_K, settle=0.6)
            wait_sidebar_commits(tui, True, "分栏前切到 notes.txt")
            wait_for(tui, lambda s: "1  one" in editor_text(s), "分栏前显示 notes.txt")
            tui.send(":", settle=0.2)
            tui.send("vs", settle=0.2)
            tui.send(ENTER, settle=0.8)
            wait_for(tui, lambda s: "notes.txt" in s.splitlines()[0] and s.splitlines()[0].count("notes.txt") == 2, "创建左右分栏")
            # 点击左组的 COMMITS 标签，使左组活动标签为 COMMITS。
            top = tui.screen_text().splitlines()[0]
            left_commits = top.index("COMMITS")
            click(tui, left_commits + 1, 0, settle=0.8)
            wait_for(
                tui,
                lambda s: "COMMITS" in editor_text(s) and "working tree" in editor_text(s),
                "左分栏显示 COMMITS",
            )
            screen = tui.screen_text()
            assert_sidebar_commits_hidden(screen)
            # Vim 窗口前缀：左组 COMMITS 按 Ctrl+W l 切到右分栏 notes.txt。
            tui.send(CTRL_W, settle=0.2)
            tui.send("l", settle=0.7)
            tui.pump(0.3)
            wait_sidebar_commits(tui, True, "Ctrl+W l 切到右分栏 notes.txt")
            screen = tui.screen_text()
            top = screen.splitlines()[0]
            assert top.count("notes.txt") == 2, f"Ctrl+W l 后仍保留左右分栏：{top!r}"
            # 右组 notes.txt（Vim 文本编辑）按 Ctrl+W h 切回左组 COMMITS。
            tui.send(CTRL_W, settle=0.2)
            tui.send("h", settle=0.7)
            tui.pump(0.3)
            wait_for(
                tui,
                lambda s: not sidebar_has_commits(s),
                "Ctrl+W h 切回左分栏 COMMITS",
            )
            # 点击右组的 notes.txt 标签：右组活动，左组非活动但继续只读显示 COMMITS。
            top = screen.splitlines()[0]
            right_notes = top.rindex("notes.txt")
            click(tui, right_notes + 1, 0, settle=0.8)
            wait_sidebar_commits(tui, True, "点击右分栏 notes.txt 后")
            wait_for(
                tui,
                lambda s: "1  one" in editor_text(s)
                and "working tree" in editor_text(s)
                and "COMMITS" in editor_text(s),
                "非活动分栏只读绘制 COMMITS 与右分栏 notes.txt 共存",
            )
            screen = tui.screen_text()
            # 非活动左分栏不应抢键盘：右分栏 notes.txt 按 f 不打开 Filter Branches。
            tui.send("f", settle=0.4)
            assert "Filter Branches" not in tui.screen_text(), "焦点在 notes.txt 分栏时 f 不应打开过滤弹层"
            tui.send(ESC, settle=0.25)
            # 点击非活动左分栏的 working tree 行：第一次点击聚焦左组，之后再次点击生效。
            lines = tui.screen_text().splitlines()
            _left, right = sidebar_geometry(lines)
            mid = (right + tui.cols) // 2
            left_half = "\n".join(line[:mid] for line in lines)
            wt = find_cell(left_half, "working tree", start_col=right + 1)
            assert wt is not None, f"非活动左分栏找不到 working tree：\n{tui.screen_text()}"
            click(tui, wt[0] + 2, wt[1], settle=0.6)
            wait_for(
                tui,
                lambda s: not sidebar_has_commits(s),
                "点击非活动分栏激活左侧 COMMITS",
            )
            screen = tui.screen_text()
            lines = screen.splitlines()
            left_half = "\n".join(line[:mid] for line in lines)
            wt = find_cell(left_half, "working tree", start_col=right + 1)
            assert wt is not None
            click(tui, wt[0] + 2, wt[1], settle=0.6)
            wait_for(
                tui,
                lambda s: selected_contains(s, "working tree")
                and not sidebar_has_commits(s),
                "激活后的左分栏 COMMITS 可点击 working tree",
            )
            print("split inactive COMMITS readonly paint, no key steal, click focus OK")

            # 分屏焦点切换：右分栏 notes.txt 进入 Visual Block 多光标 INSERT，
            # 鼠标点击左分栏 COMMITS 再点回右分栏 notes.txt：离开右分栏时
            # 必须退出 INSERT 并清掉旧分屏的块插入多光标，切回后 `iZ` 只能
            # 改首行（单光标）。覆盖鼠标分屏 refocus 入口。
            lines = tui.screen_text().splitlines()
            _left, right = sidebar_geometry(lines)
            mid = (right + tui.cols) // 2
            right_half = "\n".join(line[mid:] for line in lines)
            one = find_cell(right_half, "one")
            assert one is not None, f"右分栏找不到 notes.txt 正文：\n{tui.screen_text()}"
            click(tui, mid + one[0] + 1, one[1], settle=0.6)
            wait_sidebar_commits(tui, True, "点击右分栏 notes.txt 正文聚焦右组")
            tui.send(b"\x16", settle=0.35)
            wait_for(
                tui,
                lambda s: "VISUAL" in s,
                "右分栏 notes.txt 进入 Visual Block",
            )
            tui.send("jI", settle=0.5)
            wait_for(tui, lambda s: "INSERT" in s, "右分栏 Visual Block I 进入 INSERT")
            lines = tui.screen_text().splitlines()
            left_half = "\n".join(line[:mid] for line in lines)
            wt = find_cell(left_half, "working tree", start_col=right + 1)
            assert wt is not None, f"左分栏找不到 COMMITS：\n{tui.screen_text()}"
            click(tui, wt[0] + 2, wt[1], settle=0.7)
            wait_for(
                tui,
                lambda s: not sidebar_has_commits(s),
                "鼠标点击非活动左分栏 COMMITS 使其激活",
            )
            wait_for(
                tui,
                lambda s: "INSERT" not in s and "VISUAL" not in s and "NORMAL" in s,
                "分屏切到 COMMITS 后退出块插入回到 NORMAL",
            )
            tui.send("f", settle=0.5)
            wait_popup(tui, "Filter Branches")
            tui.send(ESC, settle=0.35)
            lines = tui.screen_text().splitlines()
            right_half = "\n".join(line[mid:] for line in lines)
            one = find_cell(right_half, "one")
            assert one is not None, f"切回前右分栏找不到 notes.txt 正文：\n{tui.screen_text()}"
            click(tui, mid + one[0] + 1, one[1], settle=0.7)
            wait_sidebar_commits(tui, True, "鼠标点击非活动右分栏 notes.txt 聚焦右组")
            tui.send("gg0", settle=0.35)
            tui.send("i", settle=0.35)
            wait_for(tui, lambda s: "INSERT" in s, "切回右分栏 notes.txt 后进入 INSERT")
            tui.send("Z", settle=0.4)
            wait_for(
                tui,
                lambda s: "Zone" in editor_text(s) and "Ztwo" not in editor_text(s),
                "切回右分栏 notes.txt 后 iZ 仅单光标修改首行",
            )
            tui.send(ESC, settle=0.35)
            tui.send("u", settle=0.5)
            wait_for(
                tui,
                lambda s: "Zone" not in editor_text(s) and "one" in editor_text(s),
                "分屏块插入清理后 u 恢复正常首行",
            )
            print("split mouse focus clears Visual Block insert and keeps single caret OK")
        finally:
            tui.close()

        # --- 14) 非 Vim 模式下 Ctrl+W 仍直接关闭 COMMITS 标签并恢复侧栏 ---
        tui_nv = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": False, "suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui_nv.wait_contains("notes.txt", timeout=8.0)
            tui_nv.wait_contains("one", timeout=5.0)
            tui_nv.send(CTRL_SHIFT_S, settle=0.8)
            wait_sidebar_commits(tui_nv, True, "非 Vim 模式首次打开 Source Control")
            # 点击 notes.txt 标签把焦点从侧栏拿回编辑器，再测 Ctrl+F 查找栏清理。
            top = tui_nv.screen_text().splitlines()[0]
            notes_x = top.index("notes.txt")
            click(tui_nv, notes_x + 1, 0, settle=0.4)
            tui_nv.send(CTRL_F, settle=0.5)
            wait_for(
                tui_nv,
                lambda s: " Find " in editor_text(s),
                "非 Vim 模式 Ctrl+F 打开内联查找栏",
            )
            tui_nv.send(OPEN_COMMITS_KITTY, settle=0.8)
            wait_editor_open(tui_nv)
            wait_for(
                tui_nv,
                lambda s: " Find " not in editor_text(s),
                "非 Vim 模式打开 COMMITS 后查找栏消失",
            )
            tui_nv.send("f", settle=0.5)
            wait_popup(tui_nv, "Filter Branches")
            tui_nv.send(ESC, settle=0.35)
            tui_nv.send(CTRL_W, settle=0.7)
            wait_for(
                tui_nv,
                lambda s: "COMMITS" not in s.splitlines()[0],
                "非 Vim 模式下 Ctrl+W 关闭 COMMITS 标签",
            )
            wait_sidebar_commits(tui_nv, True, "非 Vim 模式下 Ctrl+W 关闭后")
        finally:
            tui_nv.close()

        # --- 15) 查找栏与 Vim 临态清理：打开/切换/点击 COMMITS 标签 ---
        tui_find = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui_find.wait_ready("NORMAL", timeout=8.0)
            tui_find.wait_contains("one", timeout=5.0)
            tui_find.send(CTRL_SHIFT_S, settle=0.8)
            wait_sidebar_commits(tui_find, True, "查找栏场景首次打开 Source Control")
            tui_find.pump(0.4)
            # 点击 notes.txt 标签把焦点从侧栏拿回编辑器。
            top = tui_find.screen_text().splitlines()[0]
            notes_x = top.index("notes.txt")
            click(tui_find, notes_x + 1, 0, settle=0.4)

            def find_bar_visible(tui: vt.RealCroftPty, what: str) -> str:
                return wait_for(
                    tui,
                    lambda s: " Find " in editor_text(s) or "Find: type to search" in s,
                    what,
                )

            def find_bar_closed(tui: vt.RealCroftPty, what: str) -> str:
                return wait_for(
                    tui,
                    lambda s: " Find " not in editor_text(s) and "Find:" not in s,
                    what,
                )

            def click_tab_menu(tui: vt.RealCroftPty, tab_name: str, label: str) -> str:
                top = tui.screen_text().splitlines()[0]
                x = top.index(tab_name)
                click(tui, x + 1, 0, button=2, settle=0.5)
                screen = wait_for(
                    tui,
                    lambda s: label in s,
                    f"右键 {tab_name} 标签显示 {label}",
                )
                cell = find_cell(screen, label)
                assert cell is not None
                click(tui, cell[0] + 2, cell[1], settle=0.6)
                return tui.screen_text()

            # A) 文本标签打开查找栏并输入查询，不关闭直接 Ctrl+Alt+G 打开 COMMITS。
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "notes.txt 中 Cmd+F 打开内联查找栏")
            tui_find.send("one", settle=0.4)
            assert " Find " in editor_text(tui_find.screen_text()), (
                f"输入查询后查找栏仍应在编辑区显示：\n{tui_find.screen_text()}"
            )
            tui_find.send(OPEN_COMMITS_KITTY, settle=0.8)
            screen = wait_editor_open(tui_find)
            assert_sidebar_commits_hidden(screen)
            find_bar_closed(tui_find, "查找栏打开时直接打开 COMMITS 后查找栏消失")
            # 提交图直接响应按键，不被残留文本查找栏吞掉。
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            tui_find.send(CTRL_F, settle=0.5)
            wait_popup(tui_find, "Find Commit")
            tui_find.send(ESC, settle=0.35)
            # 关闭 COMMITS 回文本标签时，文本查找栏不应重新出现。
            tui_find.send(ALT_W, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "COMMITS" not in s.splitlines()[0],
                "查找栏场景 Alt+W 关闭 COMMITS 标签",
            )
            wait_sidebar_commits(tui_find, True, "查找栏场景关闭 COMMITS 后侧栏恢复")
            find_bar_closed(tui_find, "回到文本标签后查找栏不残留")

            # B) 查找栏打开时 Ctrl+Alt+G 复用已有 COMMITS 标签（不新建）。
            tui_find.send(OPEN_COMMITS_KITTY, settle=0.8)
            wait_editor_open(tui_find)
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s),
                "Alt+K 切回 notes.txt",
            )
            wait_sidebar_commits(tui_find, True, "Alt+K 切回 notes.txt 后侧栏恢复")
            top = tui_find.screen_text().splitlines()[0]
            assert top.count("COMMITS") == 1, f"复用前应只有一个 COMMITS 标签：{top!r}"
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "复用前在 notes.txt 打开查找栏")
            tui_find.send(OPEN_COMMITS_KITTY, settle=0.8)
            wait_editor_open(tui_find)
            screen = tui_find.screen_text()
            top = screen.splitlines()[0]
            assert top.count("COMMITS") == 1, (
                f"Ctrl+Alt+G 应复用已有 COMMITS 标签而不新建：{top!r}"
            )
            wait_sidebar_commits(tui_find, False, "复用 COMMITS 标签后侧栏隐藏")
            find_bar_closed(tui_find, "复用已有 COMMITS 标签后查找栏消失")
            tui_find.send("s", settle=0.5)
            wait_popup(tui_find, "COMMITS Settings")
            tui_find.send(ESC, settle=0.35)

            # C) 鼠标点击已有 COMMITS 标签时同样清理查找栏。
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s),
                "Alt+K 回 notes.txt 测点击标签",
            )
            wait_sidebar_commits(tui_find, True, "点击标签前切回 notes.txt 侧栏恢复")
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "点击 COMMITS 标签前打开查找栏")
            top = tui_find.screen_text().splitlines()[0]
            commits_x = top.index("COMMITS")
            click(tui_find, commits_x + 1, 0, settle=0.8)
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s) and "working tree" in editor_text(s),
                "点击 COMMITS 标签切回提交图",
            )
            wait_sidebar_commits(tui_find, False, "点击 COMMITS 标签后侧栏隐藏")
            find_bar_closed(tui_find, "点击 COMMITS 标签后查找栏消失")
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)

            # D) Vim Insert 临态：文本标签 INSERT 中 Ctrl+Alt+G 打开 COMMITS，
            #    不应把 INSERT 带入提交图，切回文本标签应回到 NORMAL。
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s),
                "Alt+K 回 notes.txt 测 Vim Insert 临态",
            )
            tui_find.send("i", settle=0.4)
            wait_for(tui_find, lambda s: "INSERT" in s, "notes.txt 进入 Vim INSERT 模式")
            tui_find.send(OPEN_COMMITS_KITTY, settle=0.8)
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s) and "working tree" in editor_text(s),
                "INSERT 中按 Ctrl+Alt+G 打开 COMMITS",
            )
            wait_for(tui_find, lambda s: "INSERT" not in s, "COMMITS 视图不应保留 INSERT")
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s) and "NORMAL" in s,
                "从 COMMITS 切回 notes.txt 后回到 NORMAL",
            )

            # E) 查找栏打开时 Alt+J 仍切换编辑器标签：切到 COMMITS 时清理
            #    查找栏，查询字符不会写进文本缓冲；切回 notes.txt 后查找栏
            #    不重现。
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "Alt+J 切标签前在 notes.txt 打开查找栏")
            tui_find.send("onexyz", settle=0.4)
            tui_find.send(ALT_J, settle=0.8)
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                "查找栏打开时 Alt+J 切换到 COMMITS 标签",
            )
            wait_sidebar_commits(tui_find, False, "Alt+J 切到 COMMITS 后侧栏隐藏")
            find_bar_closed(tui_find, "Alt+J 切到 COMMITS 时清理查找栏")
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s),
                "Alt+K 切回 notes.txt",
            )
            find_bar_closed(tui_find, "切回 notes.txt 后查找栏不残留")
            assert "onexyz" not in editor_text(tui_find.screen_text()), (
                f"查找栏查询字符不应写进文本缓冲区：\n{tui_find.screen_text()}"
            )

            # E2) 固定 notes.txt 后进入 Visual Block Insert（多光标 + INSERT），
            #     打开查找栏再右键 COMMITS 标签选 Close Others：其它标签都固定
            #     时没有标签被关闭，但活动页已切到 COMMITS（Close Others 提前
            #     返回路径），仍须清理查找栏、多光标与 INSERT；notes.txt 保留，
            #     切回后 NORMAL 且正文未变。
            click_tab_menu(tui_find, "notes.txt", "Pin")
            top = tui_find.screen_text().splitlines()[0]
            notes_x = top.index("notes.txt")
            click(tui_find, notes_x + 1, 0, button=2, settle=0.5)
            wait_for(
                tui_find,
                lambda s: "Unpin" in s,
                "固定 notes.txt 后标签菜单显示 Unpin",
            )
            tui_find.send(ESC, settle=0.35)
            tui_find.send(b"\x16", settle=0.35)
            wait_for(
                tui_find,
                lambda s: "VISUAL BLOCK" in s,
                "notes.txt 进入 Vim VISUAL BLOCK",
            )
            tui_find.send("jI", settle=0.5)
            wait_for(tui_find, lambda s: "INSERT" in s, "Visual Block I 进入 INSERT")
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "Visual Block INSERT 中打开查找栏")
            tui_find.send("one", settle=0.3)
            click_tab_menu(tui_find, "COMMITS", "Close Others")
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                "固定 notes 时 Close Others 后 COMMITS 成为活动标签",
            )
            top = tui_find.screen_text().splitlines()[0]
            assert "notes.txt" in top, (
                f"固定 notes.txt 不应被 Close Others 关闭：{top!r}"
            )
            find_bar_closed(tui_find, "固定 notes 时 Close Others 后查找栏消失")
            wait_for(
                tui_find,
                lambda s: "INSERT" not in s and "NORMAL" in s,
                "固定 notes 时 Close Others 后退出 INSERT 回到 NORMAL",
            )
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            tui_find.send(ALT_K, settle=0.6)
            screen = wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s) and "NORMAL" in s,
                "Alt+K 切回保留的 notes.txt",
            )
            assert "INSERT" not in screen and "VISUAL" not in screen, (
                f"切回 notes.txt 后不应残留块插入/Visual 状态：\n{screen}"
            )
            assert "1  one" in editor_text(screen) and "1  X" not in editor_text(screen)
            click_tab_menu(tui_find, "notes.txt", "Unpin")

            # E3) `:s///c` 交互确认中（Vim 此时仍是 NORMAL）右键 COMMITS 标签
            #     选 Close Others：固定的 notes.txt 保留，确认状态必须清除，
            #     y/f 不能继续旧替换或吞掉图按键；切回 notes 内容未变、NORMAL。
            click_tab_menu(tui_find, "notes.txt", "Pin")
            top = tui_find.screen_text().splitlines()[0]
            notes_x = top.index("notes.txt")
            click(tui_find, notes_x + 1, 0, settle=0.35)
            tui_find.send(":", settle=0.25)
            tui_find.send("%s/one/X/gc", settle=0.3)
            tui_find.send(b"\r", settle=0.6)
            screen = wait_for(
                tui_find,
                lambda s: "replace with X" in s,
                "notes.txt 进入 :s///c 交互确认",
            )
            assert "NORMAL" in screen, f":s///c 确认时 Vim 应仍为 NORMAL：\n{screen}"
            click_tab_menu(tui_find, "COMMITS", "Close Others")
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                ":s///c 确认中 Close Others 后 COMMITS 成为活动标签",
            )
            wait_for(
                tui_find,
                lambda s: "replace with" not in s,
                ":s///c 确认提示随关闭标签清除",
            )
            tui_find.send("y", settle=0.3)
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            tui_find.send(ALT_K, settle=0.6)
            screen = wait_for(
                tui_find,
                lambda s: "1  one" in editor_text(s) and "NORMAL" in s,
                ":s///c 确认清除后切回 notes.txt",
            )
            assert "replace with" not in screen
            assert "1  X" not in editor_text(screen), (
                f"旧 :s///c 确认不应把替换写进 notes.txt：\n{screen}"
            )
            click_tab_menu(tui_find, "notes.txt", "Unpin")

            # E4) 固定 notes.txt 后在 Vim Insert 中输入字符，Close Others 切走
            #     再切回：旧 Insert 撤销组必须在切走时关闭，随后非 Vim 的括弧
            #     粘贴不能并入旧 Insert 撤销步（u 只撤销粘贴，再 u 才撤销 Q）。
            click_tab_menu(tui_find, "notes.txt", "Pin")
            top = tui_find.screen_text().splitlines()[0]
            notes_x = top.index("notes.txt")
            click(tui_find, notes_x + 1, 0, settle=0.35)
            tui_find.send("i", settle=0.35)
            wait_for(tui_find, lambda s: "INSERT" in s, "E4 进入 Vim INSERT")
            tui_find.send("Q", settle=0.35)
            wait_for(
                tui_find,
                lambda s: "Qone" in editor_text(s)
                and "Qtwo" not in editor_text(s),
                "E4 在 notes.txt 单光标插入 Q",
            )
            click_tab_menu(tui_find, "COMMITS", "Close Others")
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                "E4 Close Others 切到 COMMITS",
            )
            wait_for(
                tui_find,
                lambda s: "INSERT" not in s and "NORMAL" in s,
                "E4 切到 COMMITS 后退出 INSERT",
            )
            tui_find.send(ALT_K, settle=0.6)
            wait_for(
                tui_find,
                lambda s: "Qone" in editor_text(s)
                and "Qtwo" not in editor_text(s)
                and "NORMAL" in s,
                "E4 切回保留的 notes.txt 且仍为单光标",
            )
            tui_find.send("0", settle=0.25)
            tui_find.send(b"\x1b[200~Y\x1b[201~", settle=0.4)
            wait_for(
                tui_find,
                lambda s: ("QYone" in editor_text(s) or "YQone" in editor_text(s))
                and "QYtwo" not in editor_text(s)
                and "YQtwo" not in editor_text(s),
                "E4 括号粘贴单光标插入 Y",
            )
            tui_find.send("u", settle=0.5)
            wait_for(
                tui_find,
                lambda s: "Qone" in editor_text(s)
                and "QYone" not in editor_text(s)
                and "YQone" not in editor_text(s),
                "E4 u 只撤销粘贴，保留旧 Insert 的 Q",
            )
            tui_find.send("u", settle=0.5)
            wait_for(
                tui_find,
                lambda s: "one" in editor_text(s)
                and "Qone" not in editor_text(s)
                and "Qtwo" not in editor_text(s),
                "E4 再按 u 撤销旧的 Q",
            )
            tui_find.send(":", settle=0.25)
            tui_find.send("w", settle=0.25)
            tui_find.send(b"\r", settle=0.5)
            click_tab_menu(tui_find, "notes.txt", "Unpin")

            # F) Vim Insert + 查找栏打开时右键 COMMITS 标签选 Close Others：
            #    关闭 notes.txt 后 COMMITS 成为活动标签，必须清理查找栏、退出
            #    INSERT 并直接响应图上按键。
            tui_find.send("i", settle=0.4)
            wait_for(tui_find, lambda s: "INSERT" in s, "Close Others 前进入 Vim INSERT")
            tui_find.send(CMD_F, settle=0.5)
            find_bar_visible(tui_find, "Close Others 前在 notes.txt 打开查找栏")
            tui_find.send("one", settle=0.4)
            top = tui_find.screen_text().splitlines()[0]
            commits_x = top.index("COMMITS")
            click(tui_find, commits_x + 1, 0, button=2, settle=0.5)
            screen = wait_for(
                tui_find,
                lambda s: "Close Others" in s,
                "右键 COMMITS 标签显示 Close Others",
            )
            cell = find_cell(screen, "Close Others")
            assert cell is not None
            click(tui_find, cell[0] + 2, cell[1], settle=0.8)
            wait_for(
                tui_find,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                "Close Others 后 COMMITS 成为活动标签",
            )
            top = tui_find.screen_text().splitlines()[0]
            assert "notes.txt" not in top, f"Close Others 应关闭 notes.txt：{top!r}"
            find_bar_closed(tui_find, "Close Others 后查找栏消失")
            wait_for(
                tui_find,
                lambda s: "INSERT" not in s and "NORMAL" in s,
                "Close Others 后 COMMITS 退出 INSERT 回到 NORMAL",
            )
            tui_find.send("f", settle=0.5)
            wait_popup(tui_find, "Filter Branches")
            tui_find.send(ESC, settle=0.35)
            print(
                "find bar and Vim transient cleanup on open/switch/click/close-others COMMITS OK"
            )
        finally:
            tui_find.close()

        # --- 16) 编辑器 COMMITS：Ctrl+点击比较与右键 Select/Compare with Selected ---
        compare_ws = ws / "compare"
        compare_ws.mkdir()
        (compare_ws / ".home").mkdir()
        git(compare_ws, "init", "-b", "main")
        notes_cmp = compare_ws / "notes.txt"
        notes_cmp.write_text("alpha\nbeta\n")
        git(compare_ws, "add", "notes.txt")
        git(compare_ws, "commit", "-m", "first commit")
        s1 = short(compare_ws, "HEAD")
        notes_cmp.write_text("alpha\nbeta\nsecond\n")
        git(compare_ws, "add", "notes.txt")
        git(compare_ws, "commit", "-m", "second commit")
        s2 = short(compare_ws, "HEAD")
        notes_cmp.write_text("alpha\nbeta\nsecond\nthird\n")
        git(compare_ws, "add", "notes.txt")
        git(compare_ws, "commit", "-m", "third commit")
        s3 = short(compare_ws, "HEAD")

        tui_cmp = vt.RealCroftPty(
            croft_bin,
            compare_ws,
            open_file=notes_cmp,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui_cmp.wait_ready("NORMAL", timeout=8.0)
            tui_cmp.wait_contains("alpha", timeout=5.0)
            tui_cmp.send(CTRL_SHIFT_S, settle=0.8)
            wait_sidebar_commits(tui_cmp, True, "比较场景首次打开 Source Control")
            tui_cmp.send(OPEN_COMMITS_KITTY, settle=0.9)
            wait_editor_open(tui_cmp)
            for summary in ("first commit", "second commit", "third commit"):
                wait_for(
                    tui_cmp,
                    lambda s, w=summary: w in editor_text(s),
                    f"编辑器 COMMITS 图中出现 {summary}",
                )
            tui_cmp.pump(0.3)

            def cmp_cell(needle: str) -> tuple[int, int]:
                lines = tui_cmp.screen_text().splitlines()
                _left, right = sidebar_geometry(lines)
                for y, line in enumerate(lines):
                    idx = line.find(needle, right + 1)
                    if idx >= 0:
                        return y, idx
                raise AssertionError(
                    f"编辑器 COMMITS 中找不到 {needle!r}：\n{tui_cmp.screen_text()}"
                )

            # 1) 普通点击 first commit 进入单 commit 详情。
            y1, x1 = cmp_cell("first commit")
            click(tui_cmp, x1 + 2, y1, settle=0.7)
            wait_for(
                tui_cmp,
                lambda s: f"Showing commit {s1}" in s,
                "普通点击选中 first commit",
            )
            screen = tui_cmp.screen_text()
            side = sidebar_text(screen)
            assert s1 in side and "first commit" in side and "notes.txt" in side, (
                f"单 commit 详情应更新侧栏 COMMIT/CHANGES：\n{side}"
            )
            # 选中行与比较基准/对象行都会画左侧 ▎ 色条，不能靠 ▎ 区分选中
            # 态；记录普通点击选中 first 时的行底色作为选中态基准。
            y1_sel, x1_sel = cmp_cell("first commit")
            first_selected_bg = tui_cmp.cell_style(x1_sel + 2, y1_sel)[1]

            # 2) Ctrl+点击 third commit：以选中的 first 为左、third 为右比较，
            #    选中行保持 first，侧栏 COMMIT 显示两条 message、CHANGES 更新。
            y3, x3 = cmp_cell("third commit")
            tui_cmp.send(
                f"\x1b[<16;{x3 + 3};{y3 + 1}M\x1b[<16;{x3 + 3};{y3 + 1}m",
                settle=0.5,
            )
            screen = wait_for(
                tui_cmp,
                lambda s: f"Showing changes {s1}..{s3}" in s,
                "Ctrl+点击 third commit 进入 first..third 比较",
            )
            side = sidebar_text(screen)
            assert s1 in side and s3 in side, (
                f"比较详情的 COMMIT 区应显示两条 commit：\n{side}"
            )
            assert "first commit" in side and "third commit" in side, (
                f"比较详情的 COMMIT 区应显示两端 message：\n{side}"
            )
            assert "notes.txt" in side, f"比较详情的 CHANGES 应列出差异文件：\n{side}"
            y1_cmp, x1_cmp = cmp_cell("first commit")
            y3_cmp, x3_cmp = cmp_cell("third commit")
            assert tui_cmp.cell_style(x1_cmp + 2, y1_cmp)[1] == first_selected_bg, (
                f"Ctrl+点击比较后选中行底色应保持 first：\n{screen}"
            )
            assert tui_cmp.cell_style(x3_cmp + 2, y3_cmp)[1] != first_selected_bg, (
                f"third commit 作为比较对象不应是选中行底色：\n{screen}"
            )

            # 3) 右键 second commit -> Select for Compare，再右键 third commit
            #    -> Compare with Selected (second)，侧栏更新为 second..third 比较。
            y2, x2 = cmp_cell("second commit")
            click(tui_cmp, x2 + 2, y2, settle=0.7)
            wait_for(
                tui_cmp,
                lambda s: f"Showing commit {s2}" in s,
                "普通点击选中 second commit",
            )
            y2, x2 = cmp_cell("second commit")
            click(tui_cmp, x2 + 2, y2, button=2, settle=0.5)
            screen = wait_for(
                tui_cmp,
                lambda s: "Select for Compare" in s,
                "右键 second commit 显示 Select for Compare",
            )
            cell = find_cell(screen, "Select for Compare")
            assert cell is not None
            click(tui_cmp, cell[0] + 2, cell[1], settle=0.5)
            wait_for(
                tui_cmp,
                lambda s: f"Selected {s2} for compare" in s,
                "右键 Select for Compare 设置 second 为基准",
            )
            y3, x3 = cmp_cell("third commit")
            click(tui_cmp, x3 + 2, y3, button=2, settle=0.5)
            label_cs = f"Compare with Selected ({s2})"
            screen = wait_for(
                tui_cmp,
                lambda s: label_cs in s,
                "右键 third commit 显示 Compare with Selected",
            )
            cell = find_cell(screen, label_cs)
            assert cell is not None
            click(tui_cmp, cell[0] + 2, cell[1], settle=0.5)
            screen = wait_for(
                tui_cmp,
                lambda s: f"Showing changes {s2}..{s3}" in s,
                "右键 Compare with Selected 进入 second..third 比较",
            )
            side = sidebar_text(screen)
            assert s2 in side and s3 in side and s1 not in side, (
                f"右键比较应更新侧栏 COMMIT 为 second..third：\n{side}"
            )
            assert "second commit" in side and "third commit" in side, (
                f"右键比较的 COMMIT 区应显示两端 message：\n{side}"
            )
            assert "notes.txt" in side, f"右键比较的 CHANGES 应列出差异文件：\n{side}"

            # 4) Ctrl+Shift+点击在编辑器 COMMITS 中仍是 Go Back 鼠标手势，
            #    不能被无 Shift 的 Ctrl+点击比较分支吞掉；打开 COMMITS 前在
            #    notes.txt 记录过导航位置，应回到该文本标签。
            y1, x1 = cmp_cell("first commit")
            tui_cmp.send(
                f"\x1b[<20;{x1 + 3};{y1 + 1}M\x1b[<20;{x1 + 3};{y1 + 1}m",
                settle=0.6,
            )
            screen = wait_for(
                tui_cmp,
                lambda s: "Back to " in s and "notes.txt line " in s,
                "COMMITS 中 Ctrl+Shift+点击触发 Go Back 回到 notes.txt",
            )
            assert "alpha" in editor_text(screen), (
                f"Go Back 后编辑区应显示 notes.txt 文本：\n{screen}"
            )
            top = screen.splitlines()[0]
            assert "COMMITS" in top, f"Go Back 不应关闭 COMMITS 标签：{top!r}"
            wait_sidebar_commits(tui_cmp, True, "Go Back 回到文本标签后侧栏恢复")
            # 再点回 COMMITS 标签，确认图仍可用。
            commits_x = top.index("COMMITS")
            click(tui_cmp, commits_x + 1, 0, settle=0.8)
            wait_for(
                tui_cmp,
                lambda s: "COMMITS" in editor_text(s)
                and "working tree" in editor_text(s),
                "从文本标签点击回 COMMITS 标签",
            )
            print(
                "editor COMMITS Ctrl+click, right-click Compare and Ctrl+Shift+click Go Back OK"
            )
        finally:
            tui_cmp.close()

        print("ALL COMMITS EDITOR REAL PTY CHECKS PASSED")


if __name__ == "__main__":
    main()
