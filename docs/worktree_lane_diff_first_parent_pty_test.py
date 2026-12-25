#!/usr/bin/env python3
"""worktree lane diff 的 first-parent 图与窄宽度设置弹层真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* 通过命令面板 `Agent: New Worktree Lane` 创建 worktree lane，点击
  REPOSITORIES 的 lane 行把 Source Control 切到该 lane；
* 在 lane 分支上制造带第二父的 merge 提交（第一父 LANE_MAIN，第二父
  LANE_SIDE），再通过命令面板运行 `Agent: Diff Lane Against Its Base`，
  使 COMMITS 走 `graph_revspec` 的 `branch_history_range` 路径；
* `branch_history_range` 使用 `--first-parent` 时，merge 提交只保留第一父：
  COMMITS 图只显示 LANE_MERGE → LANE_MAIN，不出现第二父 LANE_SIDE，
  merge 行也不再为第二父画出悬空侧 lane（无 `╮` / `│` 等侧线字符）；
* 窄终端（40 列）下点击 COMMITS 标题行齿轮打开 COMMITS Settings，选中
  `Only follow the first parent of commits`：图 3 的长说明按实际宽度折成 4 行
  完整显示、无省略号（`popup_height` 按内宽推导高度，不沿用固定 3 行）。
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
CTRL_J = b"\x0a"
ESC = b"\x1b"

FIRST_PARENT_INFO = (
    "(i) Instead of following all parents of commits, only follow "
    "the first parent when discovering the commits to load."
)


def git(ws: Path, *args: str) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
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


def make_repo(ws: Path) -> None:
    ws.mkdir()
    git(ws, "init", "-b", "main")
    (ws / "f.txt").write_text("BASE\n")
    git(ws, "add", "f.txt")
    git(ws, "commit", "-q", "-m", "BASE_COMMIT")


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def click_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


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
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    return "\n".join(rows[header + 1 :])


def commit_graph_line(screen: str, needle: str) -> str:
    for line in commit_graph_text(screen).splitlines():
        if needle in line:
            return line
    return ""


def flat_text(screen: str) -> str:
    """去掉边框/装饰字符并合并折行与空白，便于匹配被自动换行的说明文本。"""
    cleaned = "".join(
        " " if ch in "│┌┐└┘─▏▕▔▁▌▌▐✓*" else ch for ch in screen
    )
    return " ".join(cleaned.split())


def open_palette_command(tui: vt.RealCroftPty, query: str, title: str) -> None:
    tui.send(CTRL_SHIFT_P, settle=0.5)
    tui.wait_contains("Type a command", timeout=5.0)
    tui.send(query, settle=0.5)
    wait_for(
        tui,
        lambda s: title in s,
        f"命令面板显示 {title!r}",
    )
    tui.send(b"\r", settle=0.7)


def run_lane_diff_phase(croft_bin: str) -> None:
    print("[1/2] worktree lane diff first-parent merge（真实 PTY）...")
    with tempfile.TemporaryDirectory(prefix="croft-lane-diff-pty-") as tmp:
        root = Path(tmp)
        ws = root / "repo"
        make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=50,
            cols=160,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            wait_for(tui, lambda s: "BASE_COMMIT" in commit_graph_text(s), "初始图包含 BASE_COMMIT")

            # 真实命令面板创建 worktree lane。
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
                "REPOSITORIES 出现新 lane（repo-resolve / agent/resolve）",
            )

            # 点击 REPOSITORIES 中的 lane 行，把 Source Control pin 到该 lane。
            lines = tui.screen_text().splitlines()
            row_y = next(i for i, line in enumerate(lines) if "repo-resolve" in line)
            col_x = lines[row_y].index("repo-resolve")
            click_cell(tui, col_x, row_y, settle=0.8)
            wait_for(
                tui,
                lambda s: "Y agent/resolve" in s,
                "底部状态栏切到 lane 分支 agent/resolve",
            )

            lane = root / "repo-resolve"
            assert lane.exists(), f"lane 工作树不存在：{lane}"
            assert git(lane, "branch", "--show-current").strip() == "agent/resolve"

            # 在 lane 分支上制造带第二父的 merge 提交：
            # LANE_MERGE 的第一父是 LANE_MAIN，第二父是 LANE_SIDE。
            git(lane, "checkout", "-q", "-b", "side-tmp")
            (lane / "side.txt").write_text("side\n")
            git(lane, "add", "side.txt")
            git(lane, "commit", "-q", "-m", "LANE_SIDE")
            git(lane, "checkout", "-q", "agent/resolve")
            (lane / "main.txt").write_text("main\n")
            git(lane, "add", "main.txt")
            git(lane, "commit", "-q", "-m", "LANE_MAIN")
            git(lane, "merge", "-q", "--no-ff", "-m", "LANE_MERGE", "side-tmp")
            git(lane, "branch", "-D", "side-tmp")

            # 真实命令面板运行 Agent: Diff Lane Against Its Base，进入
            # `main..agent/resolve` 的 branch_history_range 路径。
            open_palette_command(tui, "diff lane", "Diff Lane Against Its Base")
            wait_for(
                tui,
                lambda s: "COMMITS: agent/resolve against main" in s,
                "状态栏显示 COMMITS: agent/resolve against main",
            )
            # 等图刷新出 merge 和其第一父提交，并确认第二父不出现。
            wait_for(
                tui,
                lambda s: "LANE_MERGE" in commit_graph_text(s)
                and "LANE_MAIN" in commit_graph_text(s),
                "lane diff 图显示 LANE_MERGE 与 LANE_MAIN",
            )
            wait_for(
                tui,
                lambda s: "LANE_SIDE" not in commit_graph_text(s),
                "branch_history_range 排除第二父 LANE_SIDE",
            )
            screen = tui.screen_text()
            graph = commit_graph_text(screen)
            merge_line = commit_graph_line(screen, "LANE_MERGE")
            main_line = commit_graph_line(screen, "LANE_MAIN")
            assert merge_line, f"图中找不到 LANE_MERGE：\n{graph}"
            assert main_line, f"图中找不到 LANE_MAIN：\n{graph}"
            assert "BASE_COMMIT" not in graph, (
                f"lane diff 范围 main..agent/resolve 不应包含 base 分支的提交：\n{graph}"
            )
            # 修复后的 branch_history_range 已截断 merge 的父为第一父：
            # 图布局是单列直线，不出现第二父侧 lane / 悬空竖线。
            for ch in "╮╭│├┤┼":
                assert ch not in merge_line, (
                    f"LANE_MERGE 行不应出现侧线字符 {ch!r}：{merge_line!r}\n{graph}"
                )
                assert ch not in main_line, (
                    f"LANE_MAIN 行不应出现侧线字符 {ch!r}：{main_line!r}\n{graph}"
                )
            assert "●" in merge_line and "●" in main_line, (
                f"lane diff 图应保持单列节点：\n{graph}"
            )
        finally:
            tui.quit_and_wait()


def run_narrow_settings_phase(croft_bin: str) -> None:
    print("[2/2] 40 列窄终端下 COMMITS Settings 的 first-parent 说明完整显示...")
    with tempfile.TemporaryDirectory(prefix="croft-narrow-settings-pty-") as tmp:
        root = Path(tmp)
        ws = root / "repo"
        make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            rows=30,
            cols=40,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)

            # 点击 COMMITS 标题行最右的齿轮（图标在 PTY 里显示为 `*`）。
            lines = tui.screen_text().splitlines()
            header_y = next(i for i, line in enumerate(lines) if "COMMITS" in line)
            gear_x = lines[header_y].rindex("*")
            click_cell(tui, gear_x, header_y, settle=0.8)
            wait_for(tui, lambda s: "COMMITS Settings" in s, "点击齿轮打开 COMMITS Settings")

            # Ctrl+J 三次到第 4 项，等待完整图 3 说明经折行后出现。
            for _ in range(3):
                tui.send(CTRL_J, settle=0.2)
            wait_for(
                tui,
                lambda s: FIRST_PARENT_INFO in flat_text(s),
                "窄终端下完整显示 first-parent 说明（折行不截断）",
            )

            screen = tui.screen_text()
            lines = screen.splitlines()
            start = next(
                i for i, line in enumerate(lines) if "(i) Instead of following" in line
            )
            end = next(i for i, line in enumerate(lines[start:], start) if "load." in line)
            info_lines = lines[start : end + 1]
            assert len(info_lines) >= 4, (
                f"40 列下说明应折成至少 4 行完整显示：{info_lines!r}"
            )
            assert all("\u2026" not in line for line in info_lines), (
                f"说明区域不应出现省略号：{info_lines!r}"
            )
            # 底部提示行仍在说明下方（说明区没有挤压它）。
            assert any("Space/Enter toggle" in line for line in lines[end + 1 :]), (
                f"说明下方应保留底部快捷键提示：\n{screen}"
            )

            # Esc 关闭设置弹层，确认可正常退出。
            tui.send(ESC, settle=0.4)
            wait_for(
                tui,
                lambda s: "COMMITS Settings" not in s,
                "Esc 关闭 COMMITS Settings",
            )
        finally:
            tui.quit_and_wait()


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("worktree lane diff first-parent & narrow settings Real PTY test...")
    run_lane_diff_phase(croft_bin)
    run_narrow_settings_phase(croft_bin)
    print("worktree lane diff first-parent & narrow settings Real PTY test passed.")


if __name__ == "__main__":
    main()
