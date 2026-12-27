#!/usr/bin/env python3
"""COMMITS 点击 CHANGES 文件后保持选中提交居中的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标操作路径验证：

* Source Control 侧栏 COMMITS 标题行 `↗` 把 COMMITS 打开到编辑器标签页；
* 在编辑器 COMMITS 图中点击某个提交（如 C15）：左侧 Source Control 显示该
  提交的 COMMIT 详情与 CHANGES 差异文件列表；此时 COMMITS 仍占据编辑器大
  可见区，C15 在编辑器图可见区但在侧栏图默认滚动窗口之外；
* 点击 CHANGES 里的文件后，编辑器打开该文件的只读 diff，COMMITS 标签页让位，
  图重新显示在侧栏 CHANGES 下方较小可见区内；
* 刚刚选中的 C15 继续被选中（焦点在编辑器时选中行以整行背景色带高亮显示），
  且滚动到侧栏 COMMITS 可见区垂直中央，不会退回顶部把选中提交滚出视口。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_changes_click_center_pty_test.py

可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
ARROW_OPEN = "\u2197"
ROWS = 60
COLS = 160


def git(ws: Path, *args: str) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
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


def make_repo(ws: Path) -> dict[str, str]:
    """30 条线性 main 提交 C00..C29，每条修改 f.txt。"""
    (ws / ".home").mkdir()
    git(ws, "init", "-q", "-b", "main")
    shas: dict[str, str] = {}
    for idx in range(30):
        (ws / "f.txt").write_text(f"C{idx:02d}\n")
        git(ws, "add", "f.txt")
        git(ws, "commit", "-q", "-m", f"C{idx:02d}")
        shas[f"C{idx:02d}"] = git(ws, "rev-parse", "--short", "HEAD").strip()
    return shas


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def click(tui: vt.RealCroftPty, col: int, row: int, settle: float = 0.4) -> None:
    tui.send(
        f"\x1b[<0;{col + 1};{row + 1}M\x1b[<0;{col + 1};{row + 1}m",
        settle=settle,
    )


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
    return "\n".join(line[right + 1 :] for line in lines if len(line) > right + 1)


def sidebar_has_commits(screen: str) -> bool:
    side = sidebar_text(screen)
    return "COMMITS" in side and "working tree" in side


def sidebar_commits_header(tui: vt.RealCroftPty) -> tuple[int, int]:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if y == 0:
            continue
        body = line[left + 1 : right]
        if "COMMITS" in body and "?" in body and "*" in body:
            arrow = line.find(ARROW_OPEN, left + 1, right)
            assert arrow >= 0, f"侧栏 COMMITS 标题行没有 ↗：{line!r}"
            return y, arrow
    raise AssertionError("找不到侧栏 COMMITS 标题行：\n" + "\n".join(lines))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS 点击 CHANGES 文件后保持选中提交居中真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-changes-center-pty-") as tmp:
        ws = Path(tmp) / "repo"
        ws.mkdir()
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
            wait_for(tui, lambda s: "SOURCE CONTROL" in s, "打开 SOURCE CONTROL")
            wait_for(tui, lambda s: sidebar_has_commits(s), "侧栏显示 COMMITS")
            wait_for(tui, lambda s: "C29" in sidebar_text(s), "初始图包含 C29")

            # 点击侧栏 COMMITS 标题行 ↗ 把 COMMITS 打开到编辑器标签页。
            y, arrow = sidebar_commits_header(tui)
            click(tui, arrow, y, settle=0.9)
            wait_for(
                tui,
                lambda s: "Opened COMMITS in Editor" in s
                and not sidebar_has_commits(s)
                and "All Branches" in editor_text(s),
                "在编辑器区打开 COMMITS",
            )
            wait_for(
                tui,
                lambda s: re.search(r"\bC15\b", editor_text(s)) is not None,
                "编辑器 COMMITS 图加载出 C15",
                timeout=10.0,
            )

            # 在编辑器 COMMITS 图里点击 C15（在编辑器大视口内可见）。
            screen = tui.screen_text()
            lines = screen.splitlines()
            _left, right = sidebar_geometry(lines)
            target_y = None
            target_x = None
            for idx, line in enumerate(lines):
                body = line[right + 1 :] if len(line) > right else ""
                if re.search(r"\bC15\b", body):
                    target_y = idx
                    target_x = right + 1 + body.find("C15")
                    break
            assert target_y is not None, (
                "编辑器 COMMITS 图中找不到 C15 行：\n" + "\n".join(lines)
            )
            click(tui, target_x, target_y, settle=0.6)
            wait_for(
                tui,
                lambda s: f"Showing commit {shas['C15']}" in s,
                "点击 C15 打开 commit 详情",
            )
            wait_for(
                tui,
                lambda s: "CHANGES" in sidebar_text(s)
                and any("f.txt" in line for line in sidebar_text(s).splitlines()),
                "左侧 CHANGES 显示 commit 的差异文件",
            )

            # 点击侧栏 CHANGES 里的 f.txt。
            screen = tui.screen_text()
            lines = screen.splitlines()
            left, right = sidebar_geometry(lines)
            file_y = None
            file_x = None
            for idx, line in enumerate(lines):
                seg = line[left + 1 : right]
                if "f.txt" in seg and "COMMIT" not in seg:
                    file_y = idx
                    file_x = left + 1 + seg.find("f.txt")
                    break
            assert file_y is not None, (
                "侧栏 CHANGES 中找不到 f.txt 行：\n" + "\n".join(lines)
            )
            click(tui, file_x, file_y, settle=0.7)
            wait_for(
                tui,
                lambda s: f"Showing f.txt @ {shas['C15']}" in s,
                "点击 CHANGES 文件后打开该 commit 的 f.txt diff",
            )
            wait_for(
                tui,
                lambda s: sidebar_has_commits(s),
                "点击 CHANGES 文件后 COMMITS 显示回侧栏",
            )
            wait_for(
                tui,
                lambda s: re.search(r"\bC15\b", sidebar_text(s)) is not None,
                "点回侧栏后 COMMITS 可见区包含 C15",
            )

            # 焦点在编辑器时选中行没有 ▎ 字符标记，但选中行铺有独立背景
            # 色带；按背景色找高亮提交行并验证它是 C15 且位于可见区中央。
            screen = tui.screen_text()
            lines = screen.splitlines()
            left, right = sidebar_geometry(lines)
            rows = [line[left + 1 : right + 1] for line in lines]
            header_idx = next(i for i, row in enumerate(rows) if "COMMITS" in row)
            body_top = header_idx + 1
            body_bottom = ROWS - 2
            center = (body_top + body_bottom) / 2
            graph_rows: list[tuple[int, str, str]] = []
            for y in range(header_idx + 1, len(lines)):
                seg = lines[y][left + 1 : right + 1]
                if "Test" not in seg:
                    continue
                match = re.search(r"\b(C\d\d)\b", seg)
                if not match:
                    continue
                x = left + 1 + seg.find("Test")
                bg = tui.cell_style(x, y)[1]
                graph_rows.append((y, match.group(1), bg))
            assert graph_rows, "侧栏 COMMITS 中找不到提交行：\n" + screen
            counts: dict[str, int] = {}
            for _y, _label, bg in graph_rows:
                counts[bg] = counts.get(bg, 0) + 1
            normal_bg = max(counts, key=counts.get)
            highlighted = [
                (y, label) for (y, label, bg) in graph_rows if bg != normal_bg
            ]
            assert len(highlighted) == 1, (
                f"应恰好有一行选中高亮，实际 {highlighted}\n{screen}"
            )
            y_selected, label = highlighted[0]
            assert label == "C15", f"高亮行应为 C15，实际 {label!r}\n{screen}"
            assert abs(y_selected - center) <= 2, (
                f"C15 在侧栏 COMMITS 中应居中：y={y_selected}，"
                f"可见区 {body_top}..{body_bottom}，中心 {center}\n{screen}"
            )
            print("COMMITS 点击 CHANGES 文件后保持选中提交居中真实 PTY 测试通过！")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
