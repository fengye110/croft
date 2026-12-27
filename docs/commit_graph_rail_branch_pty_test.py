#!/usr/bin/env python3
"""COMMITS 分支连线右键 “Show Only This Branch” 的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标操作路径验证：

* 在源控制侧栏 COMMITS 图中，右键提交摘要文字区不会出现新的分支线菜单项
  （仍只有通用提交操作和 “Show Only This Commit's Branch”）；
* 右键 feature 分支的竖直连线（提交节点下一行的 `│`）会弹出提交菜单，并在
  末尾追加 “Show Only This Branch (feature)”；
* 点击后只选中并显示 feature 这一个分支：main 独有提交消失，feature 历史
  保留，标题行过滤摘要同步为 feature；
* feature 分支线保持原来的颜色（该分支原先位于 lane 1 的绿色）：过滤重排
  到 lane 0 后节点 `●` 与连线 `│` 仍用原来的颜色，而不是默认 lane 0 蓝；
* 之后通过 Filter Branches 弹层选择 Show All 恢复全部分支：颜色固定被清除，
  main 与 feature 各自恢复默认 lane 配色；
* 再通过 Filter Branches 弹层只勾选 feature：过滤重排到 lane 0 后 feature
  分支线同样保持原来的颜色，随后 Show All 恢复默认配色；
* 把 COMMITS 打开到编辑器标签页后，在编辑器 COMMITS 图里右键 feature 分支
  连线同样出现 “Show Only This Branch (feature)”，点击后同样只显示该分支且
  保持分支线原色。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_rail_branch_pty_test.py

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
ESC = b"\x1b"
ARROW_OPEN = "\u2197"
RAIL_NODE = "\u25cf"  # ●
RAIL_VERT = "\u2502"  # │
LANE0_BLUE = "#4e9aff"


def git(ws: Path, *args: str, env_extra: dict[str, str] | None = None) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    env.update(env_extra or {})
    return subprocess.run(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.com", *args],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def commit_at(ws: Path, message: str, days_ago: int) -> str:
    ts = int(time.time()) - days_ago * 86400
    env = {
        "GIT_AUTHOR_DATE": f"{ts} +0000",
        "GIT_COMMITTER_DATE": f"{ts} +0000",
    }
    (ws / "f.txt").write_text(message + "\n")
    git(ws, "add", "f.txt", env_extra=env)
    git(ws, "commit", "-m", message, env_extra=env)
    return git(ws, "rev-parse", "HEAD").strip()


def make_repo(ws: Path) -> dict[str, str]:
    """main 与 feature 分叉且都有独立提交，feature 在图中占独立 lane。"""
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    sha: dict[str, str] = {}
    sha["BASE"] = commit_at(ws, "BASE", 10)
    git(ws, "checkout", "-q", "-b", "feature")
    sha["FEATURE1"] = commit_at(ws, "FEATURE1", 8)
    sha["FEATURE2"] = commit_at(ws, "FEATURE2", 6)
    git(ws, "checkout", "-q", "main")
    sha["MAIN1"] = commit_at(ws, "MAIN1", 3)
    sha["MAIN2"] = commit_at(ws, "MAIN2", 1)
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
    raise AssertionError("找不到侧栏边界：\n" + "\n".join(lines))


def sidebar_text(screen: str) -> str:
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    return "\n".join(line[left + 1 : right] for line in lines if left < len(line))


def editor_text(screen: str) -> str:
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    return "\n".join(
        line[right + 1 :] for line in lines if len(line) > right + 1
    )


def click_cell(
    tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35
) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def right_click_cell(
    tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.4
) -> None:
    tui.send(
        f"\x1b[<2;{col0 + 1};{row0 + 1}M\x1b[<2;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def sidebar_commits_header(screen: str) -> str:
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    for line in lines:
        seg = line[left + 1 : right]
        if "COMMITS" in seg and "?" in seg and "*" in seg:
            return seg
    return ""


def sidebar_row_with(
    tui: vt.RealCroftPty, needle: str
) -> tuple[int, str, int, int]:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    header = None
    for y, line in enumerate(lines):
        seg = line[left + 1 : right + 1]
        if "COMMITS" in seg:
            header = y
            break
    assert header is not None, "找不到侧栏 COMMITS：\n" + "\n".join(lines)
    for y in range(header + 1, len(lines)):
        seg = lines[y][left + 1 : right + 1]
        if needle in seg:
            return y, lines[y], left, right
    raise AssertionError(
        f"侧栏 COMMITS 中找不到 {needle!r}：\n" + sidebar_text(tui.screen_text())
    )


def sidebar_node(tui: vt.RealCroftPty, needle: str) -> tuple[int, int, str]:
    y, line, left, _right = sidebar_row_with(tui, needle)
    seg = line[left + 1 :]
    idx = seg.find(RAIL_NODE)
    assert idx >= 0, f"{needle} 行找不到节点 {RAIL_NODE}：{line!r}"
    x = left + 1 + idx
    fg, _bg = tui.cell_style(x, y)
    return x, y, fg


def editor_graph_node(
    tui: vt.RealCroftPty, needle: str
) -> tuple[int, int, str]:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    body_start = right + 1
    for y, line in enumerate(lines):
        if y == 0 or len(line) <= body_start:
            continue
        seg = line[body_start:]
        if needle not in seg or RAIL_NODE not in seg:
            continue
        x = body_start + seg.find(RAIL_NODE)
        fg, _bg = tui.cell_style(x, y)
        return x, y, fg
    raise AssertionError(
        f"编辑器 COMMITS 图中找不到 {needle!r} 的节点行：\n{editor_text(tui.screen_text())}"
    )


def assert_connector(tui: vt.RealCroftPty, x: int, y: int, color: str, what: str) -> None:
    lines = tui.screen_text().splitlines()
    assert y + 1 < len(lines), f"{what}：节点行超出屏幕"
    line = lines[y + 1]
    assert x < len(line) and line[x] == RAIL_VERT, (
        f"{what}：节点 {x},{y} 下方同列应是连线 {RAIL_VERT}，实际 "
        f"{line[x] if x < len(line) else '<越界>'!r}\n{tui.screen_text()}"
    )
    fg, _bg = tui.cell_style(x, y + 1)
    assert fg == color, f"{what}：连线颜色应为 {color}，实际 {fg}"


def menu_item_pos(screen: str, label: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        idx = line.find(label)
        if idx >= 0:
            return y, idx
    raise AssertionError(f"屏幕上找不到菜单项 {label!r}：\n{screen}")


def wait_editor_commits(tui: vt.RealCroftPty) -> None:
    wait_for(
        tui,
        lambda s: "Opened COMMITS in Editor" in s
        and "All Branches" in editor_text(s)
        and "FEATURE2" in editor_text(s),
        "在编辑器区打开 COMMITS 并显示完整图",
        timeout=10.0,
    )


def click_sidebar_commits_open_editor(tui: vt.RealCroftPty) -> None:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if y == 0:
            continue
        seg = line[left + 1 : right]
        if "COMMITS" in seg and "?" in seg and "*" in seg:
            arrow = line.find(ARROW_OPEN, left + 1, right)
            assert arrow >= 0, f"侧栏 COMMITS 标题行没有 {ARROW_OPEN}：{line!r}"
            click_cell(tui, arrow, y, settle=0.7)
            wait_editor_commits(tui)
            return
    raise AssertionError("找不到侧栏 COMMITS 标题行：\n" + "\n".join(lines))


def open_filter_and_show_all(tui: vt.RealCroftPty) -> None:
    """点击侧栏 COMMITS 标题行过滤入口，在弹层里选 Show All 并关闭。"""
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
            # 初始高亮第一个分支行 -> 上移到 Show All 行，Space 切换。
            tui.send(b"\x1b[A", settle=0.2)
            tui.send(b" ", settle=0.35)
            tui.send(ESC, settle=0.3)
            wait_for(
                tui,
                lambda s: "Filter Branches..." not in s,
                "关闭 Filter Branches 弹层",
            )
            return
    raise AssertionError("找不到侧栏 COMMITS 标题：\n" + "\n".join(lines))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS 分支连线右键 Show Only This Branch 真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-rail-branch-pty-") as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
        make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=60,
            cols=160,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            wait_for(tui, lambda s: "SOURCE CONTROL" in s, "打开 SOURCE CONTROL")
            for needle in ("FEATURE2", "FEATURE1", "MAIN2", "MAIN1", "BASE"):
                wait_for(
                    tui,
                    lambda s, n=needle: n in sidebar_text(s),
                    f"侧栏图包含 {needle}",
                )
            tui.pump(0.3)

            # 1) 右键提交摘要文字区：只有原有提交菜单，没有新的分支线菜单项。
            y_text, line_text, left, right = sidebar_row_with(tui, "FEATURE2")
            seg = line_text[left + 1 : right + 1]
            tx = left + 1 + seg.find("FEATURE2")
            right_click_cell(tui, tx, y_text, settle=0.5)
            wait_for(
                tui,
                lambda s: "Show Only This Commit's Branch" in s,
                "摘要文字区右键打开提交菜单",
            )
            assert "Show Only This Branch" not in tui.screen_text(), (
                "摘要文字区右键不应出现 Show Only This Branch：\n" + tui.screen_text()
            )
            tui.send(ESC, settle=0.25)
            wait_for(
                tui,
                lambda s: "Show Only This Commit's Branch" not in s,
                "关闭摘要文字区菜单",
            )

            # 2) 右键 feature 分支竖线：记录节点与连线原色，菜单追加新项。
            x, y, original_fg = sidebar_node(tui, "FEATURE2")
            assert_connector(tui, x, y, original_fg, "初始 feature 分支线")
            assert original_fg.lower() != LANE0_BLUE, (
                f"feature 分支应占独立 lane（颜色不应是 lane0 蓝），实际 {original_fg}"
            )
            right_click_cell(tui, x, y + 1, settle=0.5)
            target_label = "Show Only This Branch (feature)"
            wait_for(
                tui,
                lambda s: target_label in s
                and "Show Only This Commit's Branch" in s,
                "分支连线右键菜单包含 Show Only This Branch (feature)",
            )

            # 3) 点击新项：只显示 feature，main 独有提交消失，分支线颜色保持。
            menu_y, menu_x = menu_item_pos(tui.screen_text(), target_label)
            click_cell(tui, menu_x, menu_y, settle=0.6)
            wait_for(
                tui,
                lambda s: target_label not in s
                and "Showing only branch feature" in s,
                "执行 Show Only This Branch (feature)",
            )
            wait_for(
                tui,
                lambda s: "MAIN2" not in sidebar_text(s)
                and "MAIN1" not in sidebar_text(s),
                "main 独有提交被过滤掉",
            )
            for needle in ("FEATURE2", "FEATURE1", "BASE"):
                wait_for(
                    tui,
                    lambda s, n=needle: n in sidebar_text(s),
                    f"过滤后仍显示 {needle}",
                )
            header = sidebar_commits_header(tui.screen_text())
            assert "feature" in header and "All Branc" not in header, (
                f"过滤后标题摘要应只显示 feature：{header!r}\n"
                + sidebar_text(tui.screen_text())
            )
            nx, ny, filtered_fg = sidebar_node(tui, "FEATURE2")
            assert filtered_fg == original_fg, (
                f"过滤后节点颜色应保持 {original_fg}，实际 {filtered_fg}"
            )
            assert_connector(
                tui, nx, ny, original_fg, "过滤后 feature 分支线颜色保持"
            )

            # 4) Filter Branches -> Show All：恢复全部分支且清除颜色固定。
            open_filter_and_show_all(tui)
            wait_for(
                tui,
                lambda s: "All Branc" in sidebar_commits_header(s)
                and "MAIN2" in sidebar_text(s)
                and "FEATURE2" in sidebar_text(s),
                "Show All 恢复全部分支",
            )
            mx, my, main_fg = sidebar_node(tui, "MAIN2")
            assert main_fg.lower() == LANE0_BLUE, (
                f"恢复全部分支后 main 应回到默认 lane0 蓝，实际 {main_fg}"
            )
            assert_connector(tui, mx, my, main_fg, "Show All 后 main 分支线")
            fx, fy, feature_fg = sidebar_node(tui, "FEATURE2")
            assert feature_fg == original_fg, (
                f"Show All 后 feature 应恢复原 lane 颜色 {original_fg}，实际 {feature_fg}"
            )
            assert_connector(tui, fx, fy, feature_fg, "Show All 后 feature 分支线")

            # 4b) 通过 Filter Branches 弹层只勾选 feature（不经过分支连线右键）：
            #     过滤重排到 lane 0 后 feature 分支线同样保持原来的颜色。
            lines = tui.screen_text().splitlines()
            left, right = sidebar_geometry(lines)
            filter_x = None
            for y, line in enumerate(lines):
                seg = line[left : right + 1]
                if "COMMITS" in seg:
                    filter_x = line.find("\u00a5", left)
                    if filter_x >= 0:
                        click_cell(tui, filter_x, y, settle=0.45)
                        break
            assert filter_x is not None and filter_x >= 0, (
                "找不到 COMMITS 标题行的过滤入口：\n" + "\n".join(lines)
            )
            wait_for(
                tui,
                lambda s: "Filter Branches..." in s and "Show All" in s,
                "打开 Filter Branches 弹层",
            )
            tui.send("feature", settle=0.4)
            tui.send(b" ", settle=0.5)
            tui.send(ESC, settle=0.35)
            wait_for(
                tui,
                lambda s: "Filter Branches..." not in s
                and "All Branc" not in sidebar_commits_header(s)
                and "MAIN2" not in sidebar_text(s)
                and "FEATURE2" in sidebar_text(s),
                "Filter Branches 弹层只选 feature",
            )
            tui.pump(0.25)
            px, py, popup_filtered_fg = sidebar_node(tui, "FEATURE2")
            assert popup_filtered_fg == original_fg, (
                f"Filter Branches 过滤后节点颜色应保持 {original_fg}，"
                f"实际 {popup_filtered_fg}"
            )
            assert_connector(
                tui, px, py, original_fg, "Filter Branches 过滤后 feature 分支线颜色保持"
            )
            open_filter_and_show_all(tui)
            wait_for(
                tui,
                lambda s: "All Branc" in sidebar_commits_header(s)
                and "MAIN2" in sidebar_text(s)
                and "FEATURE2" in sidebar_text(s),
                "Filter Branches 场景恢复 Show All",
            )
            mx2, my2, main_fg2 = sidebar_node(tui, "MAIN2")
            assert main_fg2.lower() == LANE0_BLUE, (
                f"Filter Branches 场景 Show All 后 main 应回到默认 lane0 蓝，"
                f"实际 {main_fg2}"
            )
            assert_connector(tui, mx2, my2, main_fg2, "Filter 场景 Show All 后 main 分支线")
            fx2, fy2, feature_fg2 = sidebar_node(tui, "FEATURE2")
            assert feature_fg2 == original_fg, (
                f"Filter Branches 场景 Show All 后 feature 应恢复原 lane 颜色 "
                f"{original_fg}，实际 {feature_fg2}"
            )
            assert_connector(tui, fx2, fy2, feature_fg2, "Filter 场景 Show All 后 feature 分支线")

            # 5) 在编辑器 COMMITS 标签页中右键分支连线，同样过滤并保持颜色。
            click_sidebar_commits_open_editor(tui)
            ex, ey, editor_fg = editor_graph_node(tui, "FEATURE2")
            assert editor_fg == original_fg, (
                f"编辑器图中 feature 颜色应为 {original_fg}，实际 {editor_fg}"
            )
            assert_connector(tui, ex, ey, editor_fg, "编辑器 feature 分支线")
            right_click_cell(tui, ex, ey + 1, settle=0.5)
            wait_for(
                tui,
                lambda s: target_label in s
                and "Show Only This Commit's Branch" in s,
                "编辑器 COMMITS 分支连线右键菜单包含新项",
            )
            menu_y, menu_x = menu_item_pos(tui.screen_text(), target_label)
            click_cell(tui, menu_x, menu_y, settle=0.6)
            wait_for(
                tui,
                lambda s: target_label not in s
                and "Showing only branch feature" in s,
                "编辑器 COMMITS 执行 Show Only This Branch (feature)",
            )
            wait_for(
                tui,
                lambda s: "MAIN2" not in editor_text(s)
                and "MAIN1" not in editor_text(s)
                and "FEATURE2" in editor_text(s),
                "编辑器图过滤掉 main 独有提交",
            )
            ex2, ey2, editor_filtered_fg = editor_graph_node(tui, "FEATURE2")
            assert "All Branches" not in editor_text(tui.screen_text()), (
                "编辑器过滤后标题摘要不应显示 All Branches：\n"
                + editor_text(tui.screen_text())
            )
            assert editor_filtered_fg == original_fg, (
                f"编辑器过滤后分支线颜色应保持 {original_fg}，实际 {editor_filtered_fg}"
            )
            assert_connector(
                tui, ex2, ey2, original_fg, "编辑器过滤后 feature 分支线颜色保持"
            )
            print("COMMITS 分支连线右键 Show Only This Branch 真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
