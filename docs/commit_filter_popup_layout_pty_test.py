#!/usr/bin/env python3
"""Filter Branches 弹层居中/top 对齐/加高的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* 点击 COMMITS 标题行的过滤入口打开 Filter Branches 弹层后，弹层水平居中于
  整个终端（160 列终端、宽 58 → 左边界 51、右边界 108），垂直 top 对齐
  （顶部边框落在屏幕第 0 行）；
* 分支数超过旧上限 10 时窗口更高：仓库含 main 与 14 个 extra 分支（共 15 个），
  列表完整显示 15 行、弹层总高 25 行（底边第 24 行；旧实现上限 10 行列表、
  总高 20 行）；
* 输入过滤词后列表只剩 1 个匹配分支，弹层收窄回最小 3 行列表（总高 13 行，
  底边第 12 行），仍保持顶部对齐与水平居中；清空过滤词后恢复 15 行与高度 25；
* Esc 关闭弹层。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_filter_popup_layout_pty_test.py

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


def make_many_branch_repo(ws: Path) -> None:
    ws.mkdir()
    git(ws, "init", "-b", "main")
    (ws / "f.txt").write_text("BASE\n")
    git(ws, "add", "f.txt")
    git(ws, "commit", "-q", "-m", "BASE_COMMIT")
    base = git(ws, "rev-parse", "HEAD").strip()
    for i in range(14):
        name = f"extra-{i:02d}"
        git(ws, "checkout", "-q", "-b", name, base)
        (ws / f"{name}.txt").write_text(f"{name}\n")
        git(ws, "add", f"{name}.txt")
        git(ws, "commit", "-q", "-m", f"EXTRA_{i:02d}")
    git(ws, "checkout", "-q", "main")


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


def popup_bounds(lines: list[str]) -> tuple[int, int]:
    """从含 Show Remote Branches 的弹层行找弹层左右边框列（0 基）。"""
    _, right = sidebar_geometry(lines)
    for line in lines:
        if "Show Remote Branches" not in line:
            continue
        suffix = line[right + 1 :]
        left_rel = suffix.find("\u258f")
        right_rel = suffix.rfind("\u2595")
        if left_rel >= 0 and right_rel > left_rel:
            return right + 1 + left_rel, right + 1 + right_rel
    raise AssertionError("找不到弹层左右边界：\n" + "\n".join(lines))


def popup_branch_rows(lines: list[str]) -> list[int]:
    """弹层内部带分支时间（`ago`）的行号。"""
    left, right = popup_bounds(lines)
    rows: list[int] = []
    for y, line in enumerate(lines):
        if len(line) <= right:
            continue
        inside = line[left : right + 1]
        if "ago" in inside and "Filter Branches" not in inside:
            rows.append(y)
    return rows


def popup_bottom_row(lines: list[str], left: int, right: int) -> int:
    """弹层底部连续 `▁` 边框所在的行号（即弹层高度 - 1）。"""
    hits = [
        y
        for y, line in enumerate(lines)
        if len(line) > right and line[left : right + 1] == "\u2581" * (right - left + 1)
    ]
    if not hits:
        raise AssertionError("找不到弹层底部边框：\n" + "\n".join(lines))
    # 从上往下第一个满宽 `▁` 行是弹层底边；屏幕底部面板边框也含 `▁`，不能取最后一行。
    return min(hits)


def open_filter_popup(tui: vt.RealCroftPty) -> None:
    """点击 COMMITS 标题行的过滤图标打开 Filter Branches。"""
    lines = tui.screen_text().splitlines()
    header = next(i for i, line in enumerate(lines) if "COMMITS" in line)
    idx = lines[header].index("COMMITS") + len("COMMITS")
    while idx < len(lines[header]) and lines[header][idx] == " ":
        idx += 1
    assert idx < len(lines[header]), f"COMMITS 标题行找不到过滤图标：{lines[header]!r}"
    click_cell(tui, idx, header, settle=0.6)
    wait_for(
        tui,
        lambda s: "Filter Branches" in s and "Show Remote Branches" in s,
        "点击过滤入口打开 Filter Branches 弹层",
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Filter Branches popup layout Real PTY test...")
    with tempfile.TemporaryDirectory(prefix="croft-filter-layout-pty-") as tmp:
        root = Path(tmp)
        ws = root / "repo"
        make_many_branch_repo(ws)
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
            open_filter_popup(tui)
            time.sleep(0.5)
            tui.pump(0.3)

            lines = tui.screen_text().splitlines()
            # 垂直 top 对齐：弹层顶部边框（带 Filter Branches 标题）在屏幕第 0 行。
            assert "Filter Branches" in lines[0], (
                f"弹层顶部边框应在屏幕第 0 行（top 对齐）：{lines[0]!r}"
            )
            left, right = popup_bounds(lines)
            expected_left = (160 - 58) // 2
            assert left == expected_left, (
                f"弹层应水平居中：左边界应为 {expected_left}，实际 {left}（right={right}）"
            )
            assert right - left + 1 == 58, f"弹层宽度应保持 58：got {right - left + 1}"
            assert right == expected_left + 58 - 1, (
                f"弹层右边界应为 {expected_left + 58 - 1}，实际 {right}"
            )

            # 高度更高：15 个分支完整显示 15 行，总高 10 + 15 = 25（旧上限 20）。
            rows = popup_branch_rows(lines)
            assert len(rows) == 15, (
                f"15 个分支应全部显示出来（无需滚动），实际可见 {len(rows)} 行：{rows}"
            )
            assert any("extra-13" in line for line in lines), "最后一个 extra-13 应可见"
            assert any("main" in line for line in lines), "main 分支行应可见"
            bottom = popup_bottom_row(lines, left, right)
            assert bottom == 24, (
                f"15 个分支时弹层总高应为 25（底边第 24 行；旧上限为 20），实际底边 {bottom}"
            )
            assert "Show Remote Branches" in "\n".join(lines), "底部开关行应完整显示"
            assert "Ctrl+R remote" in "\n".join(lines), "底部提示行应完整显示"

            # 输入过滤词收窄到 1 个匹配分支：列表最小 3 行 → 总高 13，底边第 12 行，
            # 仍保持顶部对齐与水平居中。
            tui.send("extra-13", settle=0.5)
            wait_for(
                tui,
                lambda s: len(popup_branch_rows(s.splitlines())) == 1,
                "过滤后列表只剩 1 个匹配分支",
            )
            lines = tui.screen_text().splitlines()
            assert "Filter Branches" in lines[0], "过滤后弹层仍 top 对齐"
            left, right = popup_bounds(lines)
            assert left == expected_left and right == expected_left + 58 - 1, (
                f"过滤后弹层仍水平居中：left={left}, right={right}"
            )
            bottom = popup_bottom_row(lines, left, right)
            assert bottom == 12, (
                f"1 个匹配分支时列表最小 3 行、总高 13（底边第 12 行），实际底边 {bottom}"
            )
            assert "extra-13" in "\n".join(lines), "匹配的 extra-13 应显示"

            # 清空过滤词：恢复 15 行与总高 25。
            tui.send(b"\x7f" * len("extra-13"), settle=0.6)
            wait_for(
                tui,
                lambda s: len(popup_branch_rows(s.splitlines())) == 15,
                "清空过滤词后恢复 15 个分支行",
            )
            lines = tui.screen_text().splitlines()
            left, right = popup_bounds(lines)
            bottom = popup_bottom_row(lines, left, right)
            assert bottom == 24, f"清空后恢复总高 25（底边第 24 行），实际底边 {bottom}"

            tui.send(ESC, settle=0.4)
            wait_for(tui, lambda s: "Filter Branches..." not in s, "Esc 关闭 Filter Branches 弹层")
            print("Filter Branches popup layout Real PTY test passed.")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


if __name__ == "__main__":
    run()
