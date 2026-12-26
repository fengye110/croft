#!/usr/bin/env python3
"""COMMITS 右键菜单 Copy Commit Hash 标签与复制的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

* Source Control 的 COMMITS 图中右键一个 commit，菜单里的 Copy Commit Hash
  项显示为 `Copy Commit Hash (<该 commit 的真实完整 commit 号>)`，括号内是该行
  commit 的完整 40 位 hash，而不是 HEAD、短 hash 或别的 commit 的 hash；长标签
  按菜单最大宽度折行时，完整 hash 仍在同一菜单项的续行显示；
* 右键不同的 commit 行，括号内的完整 hash 随被右键的 commit 切换；
* 点击该项后，复制到剪贴板（无系统剪贴板工具时的 OSC 52 路径）的内容仍是该
  commit 的真实完整 commit 号，状态栏显示 `Copied commit hash <短 hash>`；
* 菜单中只出现带括号完整 hash 的新标签，不再出现旧的裸 `Copy Commit Hash`。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_copy_hash_label_pty_test.py

可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import base64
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
OSC52_RE = re.compile(rb"\x1b\]52;[^;]*;([A-Za-z0-9+/=]*)(?:\x07|\x1b\\)")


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


def make_repo(ws: Path) -> tuple[Path, dict[str, str], dict[str, str]]:
    """四个线性 commit，返回 (打开的文件, 完整 hash 表, 短 hash 表)。"""
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    notes = ws / "notes.txt"
    full: dict[str, str] = {}
    short: dict[str, str] = {}
    for i, message in enumerate(
        ("first commit", "second commit", "third commit", "fourth commit")
    ):
        notes.write_text("".join(f"line {j}\n" for j in range(i + 1)))
        git(ws, "add", "notes.txt")
        git(ws, "commit", "-m", message)
        full[message] = git(ws, "rev-parse", "HEAD").strip()
        short[message] = git(ws, "rev-parse", "--short", "HEAD").strip()
    return notes, full, short


def screen_lines(tui: vt.RealCroftPty) -> list[str]:
    return tui.screen_text().splitlines()


def copy_hash_label_visible(tui: vt.RealCroftPty, full_hash: str) -> bool:
    """Copy Commit Hash 项在同一行或紧随的折行续行显示完整 hash。"""
    lines = screen_lines(tui)
    for y, line in enumerate(lines):
        if "Copy Commit Hash" not in line:
            continue
        if f"Copy Commit Hash ({full_hash})" in line:
            return True
        if y + 1 < len(lines) and f"({full_hash})" in lines[y + 1]:
            return True
    return False


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{tui.screen_text()}")


def sidebar_span(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def commit_row(tui: vt.RealCroftPty, summary: str) -> tuple[int, int]:
    """COMMITS 图中含 summary 的屏幕行 (0 起始 y) 与该行侧栏内起点列。"""
    lines = screen_lines(tui)
    left, right = sidebar_span(lines)
    header = None
    for y, line in enumerate(lines):
        if "COMMITS" in line[left : right + 1]:
            header = y
            break
    assert header is not None, "找不到 COMMITS 标题：\n" + "\n".join(lines)
    for y in range(header + 1, len(lines)):
        seg = lines[y][left : right + 1]
        if summary in seg:
            return y, left + seg.index(summary)
    raise AssertionError(f"COMMITS 中找不到 {summary!r}：\n" + "\n".join(lines))


def right_click_commit(tui: vt.RealCroftPty, summary: str) -> None:
    y, col = commit_row(tui, summary)
    col1, row1 = col + 2, y + 1
    tui.send(f"\x1b[<2;{col1};{row1}M\x1b[<2;{col1};{row1}m", settle=0.35)
    wait_for(tui, lambda s: "Copy Commit Hash" in s, f"右键 {summary!r} 的菜单")


def menu_copy_hash_lines(tui: vt.RealCroftPty) -> list[str]:
    return [line for line in screen_lines(tui) if "Copy Commit Hash" in line]


def assert_copy_hash_label(tui: vt.RealCroftPty, full_hash: str) -> None:
    lines = menu_copy_hash_lines(tui)
    assert len(lines) == 1, f"本应只有一行 Copy Commit Hash 菜单项：{lines!r}\n{tui.screen_text()}"
    expected = f"Copy Commit Hash ({full_hash})"
    assert copy_hash_label_visible(tui, full_hash), (
        f"菜单标签应为完整 {expected!r}（长标签可折成续行），屏幕：\n{tui.screen_text()}"
    )
    # `copy_hash_label_visible` 要求带括号完整 hash，旧的无括号裸标签不会通过。


def click_copy_hash_item(tui: vt.RealCroftPty, full_hash: str) -> None:
    expected = f"Copy Commit Hash ({full_hash})"
    assert copy_hash_label_visible(tui, full_hash), (
        f"点击前菜单项应为完整 {expected!r}：\n{tui.screen_text()}"
    )
    for y, line in enumerate(screen_lines(tui)):
        idx = line.find("Copy Commit Hash")
        if idx >= 0:
            col1, row1 = idx + 2, y + 1
            tui.send(
                f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.35
            )
            return
    raise AssertionError(f"屏幕上找不到 Copy Commit Hash 菜单项：\n{tui.screen_text()}")


def close_menu(tui: vt.RealCroftPty) -> None:
    tui.send(b"\x1b", settle=0.25)
    wait_for(tui, lambda s: "Copy Commit Hash" not in s, "关闭右键菜单")


def last_osc52_text(raw: bytes) -> str | None:
    matches = OSC52_RE.findall(raw)
    if not matches:
        return None
    return base64.b64decode(matches[-1]).decode("utf-8", "replace")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS 右键 Copy Commit Hash 标签真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-copy-hash-label-pty-") as ws_str:
        ws = Path(ws_str)
        notes, full, short = make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
            # 让系统剪贴板工具（xclip/xsel/wl-copy）不可用，稳定走 OSC 52，
            # 以便从真实 PTY 字节流里核对复制内容。
            env_overrides={"DISPLAY": None, "WAYLAND_DISPLAY": None},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            for summary in ("first commit", "second commit", "third commit", "fourth commit"):
                tui.wait_contains(summary, timeout=8.0)
            tui.pump(0.3)

            # 1. 右键 second commit：标签里是该 commit 的完整真实 hash。
            right_click_commit(tui, "second commit")
            assert_copy_hash_label(tui, full["second commit"])
            # 不是短 hash 的截断写法，也不是 HEAD 或其他 commit 的 hash。
            screen_text = tui.screen_text()
            for other in ("first commit", "third commit", "fourth commit"):
                assert full[other] not in screen_text, f"标签错配成了 {other} 的 hash"
            assert not copy_hash_label_visible(tui, short["second commit"]), (
                "标签不应只显示短 hash"
            )

            # 2. 点击该项：OSC 52 复制出的内容就是该 commit 的真实完整 hash。
            click_copy_hash_item(tui, full["second commit"])
            tui.pump(0.2)
            assert last_osc52_text(bytes(tui.raw_output)) == full["second commit"], (
                f"复制内容应为 {full['second commit']!r}，"
                f"实际：{last_osc52_text(bytes(tui.raw_output))!r}"
            )
            status = screen_lines(tui)[-1]
            assert f"Copied commit hash {short['second commit']}" in status, (
                f"状态栏应显示复制了该 commit 的短 hash，实际：{status!r}"
            )
            wait_for(
                tui,
                lambda s: "Copy Commit Hash" not in s,
                "点击复制项后菜单关闭",
            )

            # 3. 换一个 commit（first commit）右键：标签随右键的 commit 切换，
            #    点击后复制的是 first commit 的完整 hash，而不是上一次的。
            right_click_commit(tui, "first commit")
            assert_copy_hash_label(tui, full["first commit"])
            assert full["second commit"] not in tui.screen_text(), (
                "换右键 first commit 后标签不应还停在上一个 commit"
            )
            click_copy_hash_item(tui, full["first commit"])
            tui.pump(0.2)
            assert last_osc52_text(bytes(tui.raw_output)) == full["first commit"], (
                f"复制内容应为 {full['first commit']!r}，"
                f"实际：{last_osc52_text(bytes(tui.raw_output))!r}"
            )
            status = screen_lines(tui)[-1]
            assert f"Copied commit hash {short['first commit']}" in status, (
                f"状态栏应显示复制了 first commit 的短 hash，实际：{status!r}"
            )
            wait_for(
                tui,
                lambda s: "Copy Commit Hash" not in s,
                "点击复制项后菜单关闭",
            )

            # 4. HEAD 行（带 main 徽标）右键也显示 HEAD 自己的完整 hash。
            right_click_commit(tui, "fourth commit")
            assert_copy_hash_label(tui, full["fourth commit"])
            close_menu(tui)
        finally:
            tui.close()
    print("PASS: COMMITS 右键 Copy Commit Hash 标签与完整 hash 复制")


if __name__ == "__main__":
    run()
