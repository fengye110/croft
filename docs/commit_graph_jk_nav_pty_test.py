#!/usr/bin/env python3
"""COMMITS 图 j/k 分支导航的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实键盘/鼠标路径验证：

* COMMITS 中有焦点时按 `j` 沿当前提交所在分支去较旧的父提交；按 `k` 去较新
  的子提交；只有一个目标时直接选中，不弹窗；
* j/k 单候选跳转以及分支弹窗确认跳转后，立即像鼠标点击 commit 行一样加载
  目标提交详情：无需按 Enter，CHANGES 与 COMMIT 立即更新为该提交的文件与
  message；没有候选、取消弹窗或点击外部关闭弹窗时不打开新详情；
* 当前提交是 merge 节点（较早方向存在多个父提交）时按 `j` 弹出分支选择
  窗口：标题为“选择要前往的分支（Merge 节点）”，副标题显示较早方向与按图谱
  从左到右排列的分支数量，第 1 个分支标“主父提交”；`j`/`k`、方向键与内部
  kitty CSI-u 编码都能切换选中，Enter 确认跳转，Esc 取消；
* 当前提交是分叉节点（较新方向存在多个子提交）时按 `k` 弹出“分叉节点”
  弹窗，列出较新方向的子分支；候选超过 5 条时列表可滚动并显示滚动条；
* 弹窗整体在终端中水平、垂直居中；
* 候选卡片的色条、圆点与 COMMITS 图中对应分支的 lane 颜色一致，选中卡片
  边框也跟随该分支颜色；
* 弹窗内鼠标点击卡片切换选中、点击“取消”/“确认跳转”按钮、点击外部关闭、
  滚轮切换；弹窗打开时其他快捷键不穿透；
* j/k 导航后选中的提交固定在 COMMITS 可见区垂直居中，导航到最旧根提交时
  下方留白、不贴最后一行；尾部居中后滚轮向上可减少留白，再向下可滚回居中
  位置，而普通选择贴底后向下滚轮不会滚出尾部空白；
* 根提交再按 `j`、最新提交再按 `k` 都不移动、不弹窗；
* 默认加载窗口（400 条）里选中的提交，若其父提交落在窗口之外（多分支
  topo-order 交错，即使该提交本身在窗口靠前位置），按 `j` 会自动翻倍扩图
  并在刷新后跳到父提交、打开其详情；扩图后根提交再按 `j` 保持不动且不再扩图。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_jk_nav_pty_test.py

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
ROWS = 60
COLS = 160
POPUP_WIDTH = 78
LANE_COLORS = (
    "#4e9aff",
    "#8cc265",
    "#ebcb8b",
    "#b48ead",
    "#5fb4b4",
    "#d08770",
)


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


def make_commit(ws: Path, message: str, days_ago: int = 1, path: str = "f.txt") -> str:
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
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    full: dict[str, str] = {}

    # 在公共根提交之前接一段 30 条线性历史，让 COMMITS 面板在 60 行终端里
    # 可滚动，用来验证 j/k 导航把选中提交固定在窗口垂直居中、尾部下方留白。
    for idx in range(30):
        key = f"OLD{idx:02d}"
        full[key] = make_commit(ws, key, 42 - idx)

    # COMMON：后面 5 条独立分支 + main 上 MAIN_BASE 都是它的直接子提交，
    # 因此 COMMON 是一个 6 子分支的分叉节点。
    full["COMMON"] = make_commit(ws, "COMMON", 12)
    common = full["COMMON"]

    for idx, name in enumerate(("ONE", "TWO", "THREE", "FOUR", "FIVE")):
        git(ws, "checkout", "-q", "-b", f"b-{name.lower()}", common)
        key = f"B{name}"
        full[key] = make_commit(ws, key, 11 - idx)

    # main 分支继续：MAIN_BASE 后分叉出 feature，main 再提交 MAIN_TIP 并
    # merge feature，形成 MERGE_FEATURE 的两个父提交（MAIN_TIP / FEATURE_A）。
    git(ws, "checkout", "-q", "main")
    full["MBASE"] = make_commit(ws, "MBASE", 6)
    main_base = full["MBASE"]

    git(ws, "checkout", "-q", "-b", "feat", main_base)
    full["FEAT"] = make_commit(ws, "FEAT", 5, "feature.txt")
    git(ws, "update-ref", "refs/remotes/origin/feat", full["FEAT"])

    git(ws, "checkout", "-q", "main")
    full["MTIP"] = make_commit(ws, "MTIP", 4)
    ts = int(time.time()) - 3 * 86400
    env = {"GIT_AUTHOR_DATE": f"{ts} +0000", "GIT_COMMITTER_DATE": f"{ts} +0000"}
    git(
        ws,
        "merge",
        "--no-ff",
        "-m",
        "MERGE",
        "feat",
        env_extra=env,
    )
    full["MERGE"] = git(ws, "rev-parse", "HEAD").strip()
    # 只保留远端 origin/feat 徽章，避免 FEAT 行被两个结算 ref 挤占摘要。
    git(ws, "branch", "-D", "feat")
    # 所有对象都建完后再取短 hash，与 croft 中 git %h 的缩写一致。
    return {
        key: git(ws, "rev-parse", "--short", sha).strip()
        for key, sha in full.items()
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


def compact(text: str) -> str:
    """去掉空白，便于匹配 PTY 屏幕中宽字符之间被模拟器插入的空格。"""
    return "".join(text.split())


def lines_have(lines: list[str], needle: str) -> bool:
    target = compact(needle)
    return any(target in compact(line) for line in lines)


def screen_has_compact(screen: str, needle: str) -> bool:
    return lines_have(screen.splitlines(), needle)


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


def commit_graph_text(screen: str) -> str:
    rows = sidebar_rows(screen.splitlines())
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    if header is None:
        raise AssertionError("找不到 COMMITS 标题：\n" + "\n".join(rows))
    return "\n".join(rows[header + 1 :])


def wait_commit_graph_has(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle in commit_graph_text(s), what)


def click_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def click_commit_row(tui: vt.RealCroftPty, summary: str) -> None:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    for y in range(header + 1, len(rows)):
        idx = rows[y].find(summary)
        if idx >= 0:
            click_cell(tui, left + 1 + idx, y, settle=0.45)
            return
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(rows))


def focus_commit(tui: vt.RealCroftPty, summary: str, short: str) -> None:
    """点击 COMMITS 行使其成为当前选中提交；等待详情出现后退回工作区布局。"""
    assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), "聚焦前不应残留分支弹窗"
    click_commit_row(tui, summary)
    wait_for(
        tui,
        lambda s: f"Showing commit {short}" in s,
        f"点击 {summary} 进入详情",
    )
    tui.send(ESC, settle=0.3)
    wait_for(
        tui,
        lambda s: f"Showing commit {short}" not in s,
        f"Esc 退出 {summary} 详情",
    )
    tui.pump(0.15)


def wait_popup(tui: vt.RealCroftPty, needle: str, what: str) -> str:
    return wait_for(
        tui,
        lambda s: screen_has_compact(s, needle) and screen_has_compact(s, "确认跳转"),
        what,
    )


def wait_popup_gone(tui: vt.RealCroftPty, what: str) -> None:
    wait_for(tui, lambda s: not screen_has_compact(s, "选择要前往的分支"), what)


def wait_detail_content(
    tui: vt.RealCroftPty,
    short: str,
    message: str,
    changes_path: str,
    what: str,
) -> None:
    """等待目标提交详情出现并验证 COMMIT 消息与 CHANGES 已更新（无需 Enter）。"""
    wait_for(tui, lambda s: f"Showing commit {short}" in s, what)
    _header, msg_box, changes = cd.detail_parts(tui)
    assert message in msg_box, (
        f"{what}：COMMIT 只读消息应已更新为 {message!r}，实际：\n{msg_box}"
    )
    assert changes_path in changes, (
        f"{what}：CHANGES 应已更新并列出 {changes_path!r}，实际：\n{changes}"
    )


def leave_detail(tui: vt.RealCroftPty, short: str, what: str) -> None:
    tui.send(ESC, settle=0.3)
    wait_for(
        tui,
        lambda s: f"Showing commit {short}" not in s,
        f"{what} 后 Esc 退出详情",
    )
    tui.pump(0.1)


def verify_nav_updates_detail(
    tui: vt.RealCroftPty,
    short: str,
    message: str,
    changes_path: str,
    what: str,
) -> None:
    """j/k（或弹窗确认）跳转后无需 Enter 即进入目标详情并立即更新 CHANGES/COMMIT。"""
    wait_detail_content(tui, short, message, changes_path, what)
    leave_detail(tui, short, what)


def verify_enter_detail(tui: vt.RealCroftPty, short: str, what: str) -> None:
    """未发生跳转（无候选/取消/点击外部关闭）时不应自动打开详情，仍可按 Enter 查看。"""
    assert f"Showing commit {short}" not in tui.screen_text(), (
        f"{what}：未发生 j/k 跳转时不应自动打开详情\n" + tui.screen_text()
    )
    tui.send(b"\r", settle=0.4)
    wait_for(tui, lambda s: f"Showing commit {short}" in s, what)
    tui.send(ESC, settle=0.3)
    wait_for(
        tui,
        lambda s: f"Showing commit {short}" not in s,
        f"{what} 后 Esc 退出详情",
    )


def popup_region(line: str) -> tuple[int, str]:
    """返回整行中弹窗所在的列起点与切片，避免读到左侧并排的 COMMITS 图。"""
    left = (COLS - POPUP_WIDTH) // 2
    return left, line[left : left + POPUP_WIDTH]


def popup_card_line(lines: list[str], needle: str) -> tuple[int, str]:
    """弹窗候选卡片里包含 needle 且带 lane 色条 `▌` 的行。"""
    for y, line in enumerate(lines):
        _, region = popup_region(line)
        if "\u258c" in region and needle in region:
            return y, line
    raise AssertionError(f"弹窗卡片中找不到 {needle!r}：\n" + "\n".join(lines))


def card_color(tui: vt.RealCroftPty, needle: str) -> str:
    lines = tui.screen_text().splitlines()
    y, line = popup_card_line(lines, needle)
    left, region = popup_region(line)
    idx = region.index("\u25cf") if "\u25cf" in region else region.index("\u258c")
    return tui.cell_style(left + idx, y)[0]


def bullet_color(tui: vt.RealCroftPty, needle: str) -> str:
    """弹窗候选项第一行的 `●` 颜色（与 COMMITS lane 颜色比对）。"""
    lines = tui.screen_text().splitlines()
    target = compact(needle)
    for y, line in enumerate(lines):
        left, region = popup_region(line)
        if "\u25cf" in region and "\u258c" in region and target in compact(region):
            return tui.cell_style(left + region.index("\u25cf"), y)[0]
    raise AssertionError(f"弹窗候选项中找不到 {needle!r} 的圆点：\n" + "\n".join(lines))


def commit_node_color(tui: vt.RealCroftPty, summary: str) -> str:
    """读取 COMMITS 图中某提交节点 `●` 的前景色（即该分支 lane 颜色）。"""
    lines = tui.screen_text().splitlines()
    for y, line in enumerate(lines):
        if summary in line and "\u25cf" in line:
            idx = line.index("\u25cf")
            return tui.cell_style(idx, y)[0]
    raise AssertionError(f"COMMITS 图中找不到 {summary!r} 的节点颜色：\n" + "\n".join(lines))


def selected_check_line(lines: list[str], needle: str) -> bool:
    """弹窗候选卡片的选中行带 `✓`，且该行包含指定文案。"""
    target = compact(needle)
    return any(
        "\u2713" in region and target in compact(region)
        for line in lines
        for _, region in [popup_region(line)]
    )



def selected_commit_graph_row(
    tui: vt.RealCroftPty,
) -> tuple[int, str, int, int]:
    """返回 COMMITS 中当前选中行 `(屏幕行, 该行侧栏文本, 可见区顶行, 可见区底行)`。

    选中且 COMMITS 持有键盘时，侧栏左边框列画 `▎`（ROW_BAR）。
    """
    lines = tui.screen_text().splitlines()
    left, _right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    body_top = header + 1
    body_bottom = ROWS - 2  # 最后一行是底部状态栏
    for y in range(body_top, body_bottom + 1):
        if lines[y][left] == "\u258e":
            return y, rows[y], body_top, body_bottom
    raise AssertionError("COMMITS 中找不到选中行（侧栏左边框 ▎）：\n" + "\n".join(lines))


def wheel_commit_graph(
    tui: vt.RealCroftPty, up: bool, settle: float = 0.3
) -> None:
    """在 COMMITS 面板内发送一次鼠标滚轮事件（向上 64 / 向下 65）。"""
    lines = tui.screen_text().splitlines()
    left, _right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    col = left + 3
    row = min(header + 6, ROWS - 3)
    button = 64 if up else 65
    tui.send(f"\x1b[<{button};{col + 1};{row + 1}M", settle=settle)


def assert_selected_commit_centered(
    tui: vt.RealCroftPty, needle: str, what: str
) -> None:
    y, row, body_top, body_bottom = selected_commit_graph_row(tui)
    assert compact(needle) in compact(row), (
        f"{what}：选中行应包含 {needle!r}，实际为 {row!r}"
    )
    center = (body_top + body_bottom) / 2
    assert abs(y - center) <= 1, (
        f"{what}：选中行应在 COMMITS 可见区垂直居中，"
        f"实际行 {y}，可见区 {body_top}..{body_bottom}，中心 {center}\n"
        + tui.screen_text()
    )


def assert_popup_centered(tui: vt.RealCroftPty, card_width: int) -> None:
    """验证弹窗在终端中水平、垂直居中（按屏幕行列坐标）。"""
    lines = tui.screen_text().splitlines()
    title_y = next(
        (y for y, l in enumerate(lines) if "\u2387" in l),
        None,
    )
    assert title_y is not None, "找不到弹窗标题行：\n" + "\n".join(lines)
    bottom_y = next(
        (y for y in range(title_y + 1, len(lines)) if "确认跳转" in compact(lines[y])),
        None,
    )
    assert bottom_y is not None, "找不到弹窗底部提示行：\n" + "\n".join(lines)
    top_gap = title_y - 1
    bottom_gap = len(lines) - (bottom_y + 2)
    assert abs(top_gap - bottom_gap) <= 1, (
        f"弹窗应垂直居中：顶部留白 {top_gap}，底部留白 {bottom_gap}\n"
        + "\n".join(lines)
    )
    left = (COLS - POPUP_WIDTH) // 2
    # 标题行中的分支图标在弹窗左边框右侧一列，且位于所有宽字符之前。
    icon_col = lines[title_y].find("\u2387")
    assert icon_col == left + 1, (
        f"弹窗应水平居中：标题图标列 {icon_col}，期望 {left + 1}\n" + lines[title_y]
    )
    assert lines[title_y][icon_col - 1] in ("\u2502", "\u258f"), (
        f"标题图标前应是弹窗左边框：\n{lines[title_y]}"
    )
    # 卡片上边框（全单宽字符）验证内部宽度与水平位置。
    card_top_cols = None
    for line in lines:
        if len(line) <= left + 1:
            continue
        cx0 = line.find("\u256d", left)
        if cx0 != left + 1:
            continue
        cx1 = line.find("\u256e", cx0 + 1)
        if cx1 >= 0:
            card_top_cols = (cx0, cx1)
            break
    assert card_top_cols is not None, "找不到候选卡片上边框：\n" + "\n".join(lines)
    cx0, cx1 = card_top_cols
    assert cx1 - cx0 + 1 == card_width, (
        f"卡片宽度 {cx1 - cx0 + 1}，期望 {card_width}"
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS j/k branch navigation Real PTY test...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-jk-pty-") as ws_str:
        ws = Path(ws_str)
        shas = make_repo(ws)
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
                "COMMON",
                "MBASE",
                "FEAT",
                "MTIP",
                "MERGE",
                "BONE",
                "BTWO",
                "BTHREE",
                "BFOUR",
                "BFIVE",
            ):
                wait_commit_graph_has(tui, marker, f"COMMITS 图包含 {marker}")

            # 先记录 COMMITS 图中各分支节点的 lane 颜色，供弹窗颜色一致性验证。
            lane_colors = {
                key: commit_node_color(tui, key)
                for key in (
                    "MTIP",
                    "FEAT",
                    "MBASE",
                    "COMMON",
                )
            }
            for key, color in lane_colors.items():
                assert color in LANE_COLORS, (
                    f"{key} 的 COMMITS 节点颜色 {color!r} 不在统一 lane 调色板中"
                )
            assert lane_colors["MTIP"] != lane_colors["FEAT"], (
                f"merge 两条父分支应显示不同 lane 颜色：{lane_colors}"
            )

            # 1. 单候选直接跳转（不弹窗）：
            #    MAIN_TIP --j--> MAIN_BASE；FEATURE_A --k--> MERGE_FEATURE。
            focus_commit(tui, "MTIP", shas["MTIP"])
            tui.send(b"j", settle=0.35)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), (
                "单父提交按 j 不应弹窗：\n" + tui.screen_text()
            )
            verify_nav_updates_detail(
                tui,
                shas["MBASE"],
                "MBASE",
                "f.txt",
                "j 直接跳到 MAIN_BASE 并立即更新详情",
            )

            focus_commit(tui, "FEAT", shas["FEAT"])
            tui.send(b"k", settle=0.35)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), (
                "单子提交按 k 不应弹窗：\n" + tui.screen_text()
            )
            verify_nav_updates_detail(
                tui,
                shas["MERGE"],
                "MERGE",
                "feature.txt",
                "k 直接跳到 MERGE_FEATURE 并立即更新详情",
            )

            # 2. 边界：merge 是最新提交，k 不动；根提交边界在第 6 节与居中
            #    一起验证。
            focus_commit(tui, "MERGE", shas["MERGE"])
            tui.send(b"k", settle=0.3)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支")
            verify_enter_detail(tui, shas["MERGE"], "最新提交按 k 保持不动")

            # 3. merge 节点（j，较早方向）：两个父分支按图谱从左到右排列，
            #    主父（MAIN_TIP）在前，feature（FEATURE_A）在后。
            focus_commit(tui, "MERGE", shas["MERGE"])
            tui.send(b"j", settle=0.45)
            wait_popup(tui, "选择要前往的分支（Merge节点）", "j 在 merge 节点打开较早方向弹窗")
            lines = tui.screen_text().splitlines()
            assert lines_have(lines, "当前提交") and lines_have(lines, "MERGE"), (
                "弹窗应显示当前提交短 hash 与摘要：\n" + "\n".join(lines)
            )
            assert lines_have(
                lines, "较早方向 · 共 2 条分支（按图谱从左到右排列）"
            ), "弹窗副标题应显示较早方向与分支数：\n" + "\n".join(lines)
            assert lines_have(lines, "第 1 个分支")
            assert lines_have(lines, "第 2 个分支")
            assert lines_have(lines, "主父提交"), "较早方向的第 1 个父提交应标主父提交"
            y_main_tip, _ = popup_card_line(lines, "MTIP")
            y_feature_a, _ = popup_card_line(lines, "FEAT")
            assert y_main_tip < y_feature_a, (
                f"候选应按图谱从左到右：MAIN_TIP 行 {y_main_tip}，FEATURE_A 行 {y_feature_a}"
            )
            assert_popup_centered(tui, POPUP_WIDTH - 2)

            # 候选颜色与 COMMITS 图中该分支 lane 颜色一致，选中边框同色。
            color_main_tip = card_color(tui, "MTIP")
            color_feature_a = card_color(tui, "FEAT")
            bullet_main = bullet_color(tui, "第 1 个分支")
            bullet_feature = bullet_color(tui, "第 2 个分支")
            assert bullet_main == color_main_tip, (
                f"第 1 个分支圆点色 {bullet_main!r} 应等于卡片色 {color_main_tip!r}\n"
                + "\n".join(tui.screen_text().splitlines())
            )
            assert bullet_feature == color_feature_a, (
                f"第 2 个分支圆点色 {bullet_feature!r} 应等于卡片色 {color_feature_a!r}\n"
                + "\n".join(tui.screen_text().splitlines())
            )
            assert color_main_tip == lane_colors["MTIP"], (
                f"MAIN_TIP 候选色 {color_main_tip!r} 应与 COMMITS 中节点色 "
                f"{lane_colors['MTIP']!r} 一致"
            )
            assert color_feature_a == lane_colors["FEAT"], (
                f"FEATURE_A 候选色 {color_feature_a!r} 应与 COMMITS 中节点色 "
                f"{lane_colors['FEAT']!r} 一致"
            )
            border_lines = [
                (y, l) for y, l in enumerate(lines) if "\u256d" in l and "\u256e" in l
            ]
            assert len(border_lines) == 2, f"应有 2 张候选卡片边框：{border_lines}"
            first_border_col = border_lines[0][1].index("\u256d")
            first_border_fg = tui.cell_style(first_border_col, border_lines[0][0])[0]
            second_border_col = border_lines[1][1].index("\u256d")
            second_border_fg = tui.cell_style(second_border_col, border_lines[1][0])[0]
            assert first_border_fg == color_main_tip, (
                f"选中卡片边框色 {first_border_fg!r} 应跟随第 1 分支色 {color_main_tip!r}"
            )
            assert second_border_fg != first_border_fg, "未选中卡片不应使用选中分支高亮色"

            # 弹窗内 j/k、方向键以及 kitty CSI-u 切换选中。
            assert selected_check_line(lines, "第 1 个分支"), "弹窗初始选中第 1 个分支"
            tui.send(b"j", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 2 个分支"), (
                "弹窗内 j 应下移到第 2 个分支：\n" + "\n".join(lines)
            )
            tui.send(b"k", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 1 个分支"), "弹窗内 k 应上移回第 1 个分支"
            tui.send(b"\x1b[B", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 2 个分支"), "方向键 ↓ 应下移到第 2 个分支"
            tui.send(b"\x1b[A", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 1 个分支"), "方向键 ↑ 应上移回第 1 个分支"
            tui.send(b"\x1b[106u", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 2 个分支"), "kitty CSI-u j 应下移"
            tui.send(b"\x1b[107u", settle=0.2)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 1 个分支"), "kitty CSI-u k 应上移"

            # 弹窗打开时其他快捷键不穿透：按 f 不应打开过滤弹层。
            tui.send(b"f", settle=0.25)
            assert "Filter Branches..." not in tui.screen_text(), (
                "弹窗打开时按键不应穿透打开过滤弹层"
            )
            assert screen_has_compact(tui.screen_text(), "选择要前往的分支")

            # Esc 取消：关闭弹窗且选中不变。
            tui.send(ESC, settle=0.3)
            wait_popup_gone(tui, "Esc 取消分支弹窗")
            verify_enter_detail(tui, shas["MERGE"], "Esc 取消后选中仍是 merge")

            # 重开弹窗，按 j 选第 2 个分支，Enter 确认跳到 FEATURE_A。
            focus_commit(tui, "MERGE", shas["MERGE"])
            tui.send(b"j", settle=0.4)
            wait_popup(tui, "选择要前往的分支（Merge节点）", "重新打开 merge 分支弹窗")
            tui.send(b"j", settle=0.2)
            tui.send(b"\r", settle=0.4)
            wait_popup_gone(tui, "Enter 确认后关闭分支弹窗")
            verify_nav_updates_detail(
                tui,
                shas["FEAT"],
                "FEAT",
                "feature.txt",
                "merge 候选第 2 项跳到 FEATURE_A 并立即更新详情",
            )

            # 4. 分叉节点（k，较新方向）：MAIN_BASE 的两个子提交是 MAIN_TIP 与
            #    FEATURE_A，按图谱从左到右排列，且没有主父提交标签。
            focus_commit(tui, "MBASE", shas["MBASE"])
            tui.send(b"k", settle=0.45)
            wait_popup(tui, "选择要前往的分支（分叉节点）", "k 在分叉节点打开较新方向弹窗")
            lines = tui.screen_text().splitlines()
            assert lines_have(lines, "当前提交") and lines_have(lines, "MBASE"), (
                "分叉弹窗应显示当前提交短 hash 与摘要：\n" + "\n".join(lines)
            )
            assert lines_have(
                lines, "较新方向 · 共 2 条分支（按图谱从左到右排列）"
            ), "分叉弹窗副标题应显示较新方向与分支数：\n" + "\n".join(lines)
            assert not lines_have(lines, "主父提交"), "较新方向候选不应带主父提交标签"
            y_main_tip, _ = popup_card_line(lines, "MTIP")
            y_feature_a, _ = popup_card_line(lines, "FEAT")
            assert y_main_tip < y_feature_a, (
                "分叉候选应按图谱从左到右排列：MAIN_TIP 应在 FEATURE_A 之前"
            )
            assert card_color(tui, "MTIP") == lane_colors["MTIP"]
            assert card_color(tui, "FEAT") == lane_colors["FEAT"]

            # 鼠标点击第 2 张卡片切换选中（按真实终端居中坐标计算：2 项弹窗
            # 高 16，top=(60-16)//2=22，列表首卡从第 27 行起，第 2 卡内容行 1
            # 在第 32 行；点击弹窗内部中间列）。
            popup_h = 2 * 4 + 8
            popup_top = (ROWS - popup_h) // 2
            card_cx = (COLS - POPUP_WIDTH) // 2 + POPUP_WIDTH // 2
            second_card_row = popup_top + 1 + 4 + 4 + 1
            click_cell(tui, card_cx, second_card_row, settle=0.35)
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 2 个分支"), (
                "鼠标点击第 2 张卡片应选中第 2 个分支：\n" + "\n".join(lines)
            )

            # 点击“取消”按钮关闭弹窗且不改变当前选中（仍是 MAIN_BASE）。
            confirm_x = (COLS - POPUP_WIDTH) // 2 + 1 + (POPUP_WIDTH - 2) - 10
            cancel_x = confirm_x - 1 - 6
            bottom_row = popup_top + popup_h - 2
            click_cell(tui, cancel_x + 3, bottom_row, settle=0.35)
            wait_popup_gone(tui, "点击取消按钮关闭弹窗")
            verify_enter_detail(tui, shas["MBASE"], "点击取消后选中仍是 MAIN_BASE")

            # 重新打开，鼠标点击第 2 张卡片后再点“确认跳转”按钮。
            focus_commit(tui, "MBASE", shas["MBASE"])
            tui.send(b"k", settle=0.4)
            wait_popup(tui, "选择要前往的分支（分叉节点）", "重新打开分叉弹窗")
            click_cell(tui, card_cx, second_card_row, settle=0.3)
            click_cell(tui, confirm_x + 5, bottom_row, settle=0.4)
            wait_popup_gone(tui, "点击确认跳转关闭弹窗")
            verify_nav_updates_detail(
                tui,
                shas["FEAT"],
                "FEAT",
                "feature.txt",
                "点击确认跳转跳到 FEATURE_A 并立即更新详情",
            )

            # 重开弹窗后点击弹窗外部关闭。
            focus_commit(tui, "MBASE", shas["MBASE"])
            tui.send(b"k", settle=0.4)
            wait_popup(tui, "选择要前往的分支（分叉节点）", "再次打开分叉弹窗")
            click_cell(tui, 5, 5, settle=0.35)
            wait_popup_gone(tui, "点击弹窗外部关闭弹窗")
            verify_enter_detail(tui, shas["MBASE"], "点击外部关闭后选中不变")

            # 5. 6 条子分支（图 2 场景）：列表只显示前 5 条并带滚动条；
            #    j/k 切换越过可见窗口时自动滚动到第 6 条。
            focus_commit(tui, "COMMON", shas["COMMON"])
            tui.send(b"k", settle=0.45)
            wait_popup(tui, "选择要前往的分支（分叉节点）", "根提交 6 条子分支弹窗")
            lines = tui.screen_text().splitlines()
            assert lines_have(
                lines, "较新方向 · 共 6 条分支（按图谱从左到右排列）"
            ), "应显示共 6 条分支：\n" + "\n".join(lines)
            for i in range(1, 6):
                assert lines_have(lines, f"第 {i} 个分支"), f"初始应显示第 {i} 个分支"
            assert not lines_have(lines, "第 6 个分支"), (
                "6 条候选时初始只显示前 5 条，第 6 条应在滚动窗口外：\n"
                + "\n".join(lines)
            )
            assert "\u2588" in "\n".join(lines), "列表应显示滚动条滑块"
            for _ in range(5):
                tui.send(b"j", settle=0.12)
            lines = tui.screen_text().splitlines()
            assert lines_have(lines, "第 6 个分支"), "按 j 到第 6 条应滚动显示出来"
            assert selected_check_line(lines, "第 6 个分支"), "第 6 个分支应处于选中状态"
            assert not lines_have(lines, "第 1 个分支"), (
                "滚动到第 6 条后第 1 条应滚出可见窗口：\n" + "\n".join(lines)
            )
            assert_popup_centered(tui, POPUP_WIDTH - 2 - 1)

            # 鼠标滚轮切换选中：滚轮向下从第 6 条回绕到第 1 条；
            # 滚轮向上回到第 6 条（循环与键盘 j/k 一致）。
            scroll_row = popup_top + 10
            tui.send(
                f"\x1b[<65;{card_cx + 1};{scroll_row + 1}M", settle=0.25
            )
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 1 个分支"), (
                "滚轮向下应从第 6 条循环回第 1 条并滚回顶部：\n" + "\n".join(lines)
            )
            tui.send(
                f"\x1b[<64;{card_cx + 1};{scroll_row + 1}M", settle=0.25
            )
            lines = tui.screen_text().splitlines()
            assert selected_check_line(lines, "第 6 个分支"), (
                "滚轮向上应循环选到第 6 条并滚动到底部：\n" + "\n".join(lines)
            )
            tui.send(ESC, settle=0.3)
            wait_popup_gone(tui, "Esc 关闭 6 条分支弹窗")

            # 6. j/k 导航后的选中提交固定在 COMMITS 可见区垂直居中。沿
            #    COMMON → OLD29 → … → OLD00 一路按 j：单候选直接跳转；
            #    上古提交不足半屏时受顶部边界限制尽量居中，到 OLD26 起
            #    可完全居中，最旧根 OLD00 下方留白，不贴在最后一行。
            focus_commit(tui, "COMMON", shas["COMMON"])
            tui.send(b"j", settle=0.35)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), (
                "线性父提交按 j 不应弹窗：\n" + tui.screen_text()
            )
            _y, row_old29, _, _ = selected_commit_graph_row(tui)
            assert "OLD29" in compact(row_old29), (
                f"COMMON 按 j 应选中 OLD29，实际选中行：{row_old29!r}"
            )
            wait_detail_content(
                tui,
                shas["OLD29"],
                "OLD29",
                "f.txt",
                "COMMON 按 j 立即更新 OLD29 详情（无需 Enter）",
            )
            for _ in range(3):  # OLD28 → OLD27 → OLD26
                tui.send(b"j", settle=0.12)
            wait_detail_content(
                tui,
                shas["OLD26"],
                "OLD26",
                "f.txt",
                "连续 j 导航到 OLD26 立即更新详情",
            )
            tui.pump(0.25)
            assert_selected_commit_centered(tui, "OLD26", "j 导航到 OLD26")

            for _ in range(26):  # OLD25 → … → OLD00
                tui.send(b"j", settle=0.08)
            wait_detail_content(
                tui,
                shas["OLD00"],
                "OLD00",
                "f.txt",
                "连续 j 导航到根 OLD00 立即更新详情",
            )
            tui.pump(0.3)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), (
                "线性父提交按 j 不应弹窗：\n" + tui.screen_text()
            )
            assert_selected_commit_centered(tui, "OLD00", "j 导航到根 OLD00")
            y_root, _, body_top, body_bottom = selected_commit_graph_row(tui)
            center = (body_top + body_bottom) / 2
            assert y_root < body_bottom - 2, (
                f"根提交居中后下方应留白，不应贴最后一行：选中行 {y_root}，"
                f"可见区 {body_top}..{body_bottom}，中心 {center}\n"
                + tui.screen_text()
            )
            rows_after = sidebar_rows(tui.screen_text().splitlines())
            for y in range(y_root + 1, body_bottom + 1):
                assert "\u25cf" not in rows_after[y], (
                    f"根提交下方第 {y} 行应是留白，不应画提交节点：{rows_after[y]!r}\n"
                    + tui.screen_text()
                )

            # 尾部居中时滚轮向上减少下方留白（一次滚 3 个提交；字符回退
            # 模式下每个提交占节点行 + 连线行 2 行，所以选中行下移 6 行），
            # 再向下滚轮能回到居中位置，不会卡在留白区间无响应。
            wheel_commit_graph(tui, up=True)
            y_up, row_up, _, _ = selected_commit_graph_row(tui)
            assert "OLD00" in compact(row_up), (
                f"滚轮向上后选中行仍是 OLD00，实际：{row_up!r}\n" + tui.screen_text()
            )
            assert y_up == y_root + 6, (
                f"滚轮向上应把选中行下移 3 个提交（6 行，减少留白），"
                f"实际 {y_root} → {y_up}\n" + tui.screen_text()
            )
            wheel_commit_graph(tui, up=False)
            assert_selected_commit_centered(
                tui, "OLD00", "滚轮向下回到尾部居中位置"
            )
            y_back, _, _, _ = selected_commit_graph_row(tui)
            assert y_back == y_root, (
                f"滚轮向下应回到原居中行 {y_root}，实际 {y_back}\n"
                + tui.screen_text()
            )

            # 根提交再按 j 保持不动、不弹窗，仍在窗口居中位置，详情仍是 OLD00。
            tui.send(b"j", settle=0.35)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支")
            assert_selected_commit_centered(tui, "OLD00", "根提交按 j 保持不动")
            assert f"Showing commit {shas['OLD00']}" in tui.screen_text(), (
                "根提交按 j 无候选时详情应保持为 OLD00：\n" + tui.screen_text()
            )

            # 普通选择（方向键 ↓）退出居留白、回到末尾贴底；此时向下滚轮
            # 不应再滚出尾部空白。
            tui.send(b"\x1b[B", settle=0.35)
            y_tail, row_tail, _, tail_bottom = selected_commit_graph_row(tui)
            assert "OLD00" in compact(row_tail), (
                f"方向键 ↓ 后选中行仍是 OLD00，实际：{row_tail!r}\n"
                + tui.screen_text()
            )
            # 字符回退每个提交占节点行 + 连线行 2 行，贴底时节点行在可见区
            # 底边界上方 2 行（紧接着连线行与底边框）。
            assert y_tail == tail_bottom - 2, (
                f"普通选择后末尾提交应贴底（节点行 {tail_bottom - 2}），"
                f"实际行 {y_tail}，可见区底 {tail_bottom}\n"
                + tui.screen_text()
            )
            wheel_commit_graph(tui, up=False)
            y_after, row_after, _, _ = selected_commit_graph_row(tui)
            assert "OLD00" in compact(row_after), (
                f"普通贴底后滚轮向下不应丢失选中行：{row_after!r}\n"
                + tui.screen_text()
            )
            assert y_after == y_tail, (
                f"普通到底状态向下滚轮不应滚出尾部留白：{y_tail} → {y_after}\n"
                + tui.screen_text()
            )

            print("COMMITS j/k branch navigation Real PTY test passed.")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass

    run_window_widen_phase(croft_bin)


def make_window_repo(ws: Path) -> dict[str, str]:
    """构造父提交在默认 400 条加载窗口之外的提交图。

    main 有 421 条线性提交（BASE + C001..C420，日期递增）；topic 分支从
    BASE 分叉并提交 TOPIC，日期比 main tip 更新。`git log --topo-order -n400`
    会把 TOPIC 排在第 1 条，而它的父 BASE 排在第 422 条，默认窗口里选不中
    BASE（与多分支仓库中历史中间提交的父提交落在窗口外相同）。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-q", "-b", "main")
    base_ts = 1_700_000_000
    buf = bytearray()
    buf += b"blob\nmark :1\ndata 2\nx\n"

    def add_commit(mark: int, parent: int | None, ts: int, message: str, ref: str) -> None:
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
        buf.extend(b"M 100644 :1 f.txt\n\n")

    add_commit(2, None, base_ts, "BASE", "refs/heads/main")
    mark = 2
    for idx in range(1, 421):
        mark += 1
        add_commit(mark, mark - 1, base_ts + idx * 60, f"C{idx:03d}", "refs/heads/main")
    mark += 1
    add_commit(mark, 2, base_ts + 500 * 60, "TOPIC", "refs/heads/topic")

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
    base = git(ws, "rev-parse", "main~420").strip()
    topic = git(ws, "rev-parse", "topic").strip()
    return {
        "BASE": git(ws, "rev-parse", "--short", base).strip(),
        "TOPIC": git(ws, "rev-parse", "--short", topic).strip(),
    }


def run_window_widen_phase(croft_bin: str) -> None:
    """默认加载窗口外有父提交时，按 j 自动扩图并在刷新后继续导航。"""
    print("[2/2] j 导航自动扩图越过 400 条加载窗口（真实 PTY）...")
    with tempfile.TemporaryDirectory(prefix="croft-jk-window-pty-") as ws_str:
        ws = Path(ws_str)
        shas = make_window_repo(ws)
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
            for marker in ("TOPIC", "C420"):
                wait_commit_graph_has(tui, marker, f"初始 COMMITS 图包含 {marker}")
            assert "BASE" not in commit_graph_text(tui.screen_text()), (
                "默认 400 条窗口不应加载第 422 条的 BASE：\n" + tui.screen_text()
            )

            # 点击 TOPIC 选中并退出详情，然后按 j 触发跨窗口导航。
            focus_commit(tui, "TOPIC", shas["TOPIC"])
            _y, row, _, _ = selected_commit_graph_row(tui)
            assert "TOPIC" in compact(row), f"当前选中应是 TOPIC：{row!r}"
            t0 = time.perf_counter()
            tui.send(b"j", settle=0.05)
            wait_for(
                tui,
                lambda s: f"Showing commit {shas['BASE']}" in s,
                "j 扩图刷新后跳到父提交 BASE 并打开详情",
                timeout=15.0,
            )
            dt_ms = (time.perf_counter() - t0) * 1000
            _y, row, _, _ = selected_commit_graph_row(tui)
            assert "BASE" in compact(row), f"扩图后选中行应为 BASE：{row!r}"
            assert "BASE" in commit_graph_text(tui.screen_text()), (
                "扩图后 COMMITS 图应加载并显示 BASE：\n" + tui.screen_text()
            )
            print(f"window widen j navigation took {dt_ms:.0f}ms")

            # 退出 BASE 详情后根提交再按 j：保持不动，不弹窗也不再扩图。
            leave_detail(tui, shas["BASE"], "BASE 详情")
            tui.send(b"j", settle=0.5)
            assert not screen_has_compact(tui.screen_text(), "选择要前往的分支"), (
                "根提交按 j 不应弹窗：\n" + tui.screen_text()
            )
            _y, row, _, _ = selected_commit_graph_row(tui)
            assert "BASE" in compact(row), f"根提交按 j 应保持选中 BASE：{row!r}"
            assert f"Showing commit {shas['BASE']}" not in tui.screen_text(), (
                "根提交按 j 无候选时不应重新打开详情：\n" + tui.screen_text()
            )
            print("COMMITS j/k window widen Real PTY test passed.")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
