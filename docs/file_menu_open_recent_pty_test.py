#!/usr/bin/env python3
"""File 菜单 Open Recent 最近工作区的真实 PTY 端到端回归测试。

验证真实用户操作路径与磁盘持久化（~/.config/croft/recent.json）：
* 启动 croft 自动将工作区记录到 recent.json；打开第二个工作区后 recent.json
  按最新优先记录两个工作区；
* 真实 SGR 鼠标点击活动栏顶部 File 图标（fallback `·`）打开 File 菜单，进入
  `Open Recent` 子菜单，校验顶部固定 `Reopen Closed Editor`、中间列出最近工作区、
  底部为 `Clear Recently Opened`；
* 点击第一个工作区行：工作区重新切换回第一个目录（Explorer 刷新显示其文件），
  且 `recent.json` 中该工作区被提升到首位；
* 删除其中一个已记录目录后在 `Open Recent` 中点击该行：状态栏提示
  `Recent folder no longer exists` 且当前工作区不被破坏；
* 点击 `Clear Recently Opened` 清空记录并校验 `recent.json` 为空，再次打开
  `Open Recent` 子菜单显示 `No Recent Workspaces` 且隐藏 Clear 行；
* 启动打开 `.code-workspace` 文件时记录为 `workspace_file` 类型且可从
  `Open Recent` 完整恢复多根工作区。

用法（仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/file_menu_open_recent_pty_test.py
"""

from __future__ import annotations

import json
import shutil
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

DOWN = b"\x1b[B"
RIGHT = b"\x1b[C"
ENTER = b"\r"
ESC = b"\x1b"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def sgr_left_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_file_icon(tui: vt.RealCroftPty) -> tuple[int, int]:
    """活动栏顶部 File 图标（fallback `·`，位于 Explorer `F` 上方 1-3 行）。"""
    lines = tui.screen_text().splitlines()
    for y, line in enumerate(lines[:10]):
        col = line[:4].find("F")
        if col >= 0:
            for fy in range(max(0, y - 3), y):
                fcol = lines[fy][:4].find("·")
                if fcol >= 0:
                    return fcol + 1, fy + 1
    raise AssertionError(f"File activity icon not found:\n{tui.screen_text()}")


def find_text_cell(screen: str, needle: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        x = line.find(needle)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} not found on screen:\n{screen}")


def open_recent_submenu(tui: vt.RealCroftPty) -> str:
    fx, fy = find_file_icon(tui)
    tui.send(sgr_left_click(fx, fy), settle=0.18)
    screen = wait_for(
        tui,
        lambda s: "Open File" in s and "Open Recent" in s and "Exit" in s,
        "File menu",
    )
    rx, ry = find_text_cell(screen, "Open Recent")
    tui.send(sgr_left_click(rx, ry), settle=0.20)
    return wait_for(
        tui,
        lambda s: "Reopen Closed Editor" in s,
        "Open Recent submenu",
    )


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("File menu Open Recent Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-open-recent-") as root_str:
        root = Path(root_str)
        ws1 = root / "ws_alpha"
        ws2 = root / "ws_beta"
        ws_gone = root / "ws_vanished"
        ws_multi_a = root / "multi_one"
        ws_multi_b = root / "multi_two"
        for d in (ws1, ws2, ws_gone, ws_multi_a, ws_multi_b):
            d.mkdir()
        (ws1 / "alpha_only.txt").write_text("alpha\n")
        (ws2 / "beta_only.txt").write_text("beta\n")
        (ws_gone / "gone.txt").write_text("gone\n")
        (ws_multi_a / "one.txt").write_text("one\n")
        (ws_multi_b / "two.txt").write_text("two\n")

        ws_file = root / "duo.code-workspace"
        ws_file.write_text(
            json.dumps(
                {
                    "folders": [
                        {"path": str(ws_multi_a)},
                        {"path": str(ws_multi_b)},
                    ]
                }
            )
        )

        # 共享同一个隔离 XDG_CONFIG_HOME，模拟同一用户跨进程打开多个工作区
        shared_cfg = root / "xdg_config"
        shared_state = root / "xdg_state"
        shared_home = root / "fake_home"
        for d in (shared_cfg / "croft", shared_state, shared_home):
            d.mkdir(parents=True, exist_ok=True)
        (shared_cfg / "croft" / "config.json").write_text(
            json.dumps({"vim_mode": True, "suppress_terminal_warning": True})
        )
        env_extra = {
            "HOME": str(shared_home),
            "XDG_CONFIG_HOME": str(shared_cfg),
            "XDG_STATE_HOME": str(shared_state),
        }
        recent_json = shared_cfg / "croft" / "recent.json"

        def launch(target: Path) -> vt.RealCroftPty:
            return vt.RealCroftPty(
                croft_bin,
                target,
                zen=False,
                rows=38,
                cols=140,
                env_overrides=env_extra,
            )

        # 1) 依次启动 ws1、ws_gone、duo.code-workspace，退出并校验 recent.json 记录顺序
        for target, expect in [
            (ws1, "alpha_only.txt"),
            (ws_gone, "gone.txt"),
            (ws_file, "multi_one"),
        ]:
            tui = launch(target)
            try:
                tui.wait_contains(expect, timeout=8.0)
                tui.send(b"\x11", settle=0.2)
                assert tui.wait_exit(timeout=5.0) == 0
            finally:
                tui.close()

        assert recent_json.exists(), "recent.json was not created on startup"
        data = json.loads(recent_json.read_text())
        assert data["version"] == 1
        kinds = [e["kind"] for e in data["entries"]]
        assert kinds == ["workspace_file", "folder", "folder"], f"unexpected entries: {data}"

        # 删除 ws_gone 以测试缺失目录保护
        shutil.rmtree(ws_gone)

        # 2) 启动 ws2，通过 File -> Open Recent 验证子菜单展示、重开 ws1、缺失目录报错、重开 .code-workspace 与清空
        tui = launch(ws2)
        try:
            tui.wait_contains("beta_only.txt", timeout=8.0)

            screen = open_recent_submenu(tui)
            assert "ws_alpha" in screen, f"ws_alpha missing:\n{screen}"
            assert "ws_vanished" in screen, f"ws_vanished missing:\n{screen}"
            assert "duo.code-work" in screen, f"workspace file missing:\n{screen}"
            assert "Clear Recently Opened" in screen, f"Clear row missing:\n{screen}"

            # 2a) 点击已删除的 ws_vanished -> 报告 no longer exists，仍停留在 ws_beta
            vx, vy = find_text_cell(screen, "ws_vanished")
            tui.send(sgr_left_click(vx, vy), settle=0.20)
            wait_for(
                tui,
                lambda s: "no longer exists" in s,
                "missing recent folder notice",
            )
            assert "beta_only.txt" in tui.screen_text(), "workspace changed on missing target"

            # 2b) 点击 ws_alpha -> 切换工作区根到 ws_alpha，Explorer 显示 alpha_only.txt
            screen = open_recent_submenu(tui)
            ax, ay = find_text_cell(screen, "ws_alpha")
            tui.send(sgr_left_click(ax, ay), settle=0.25)
            wait_for(
                tui,
                lambda s: "alpha_only.txt" in s and "beta_only.txt" not in s,
                "re-rooted to ws_alpha",
            )
            data_after = json.loads(recent_json.read_text())
            assert data_after["entries"][0]["path"].endswith("ws_alpha"), (
                f"ws_alpha should be promoted to top: {data_after}"
            )

            # 2c) 点击 duo.code-workspace（可能因宽度折行） -> 恢复多根工作区（multi_one + multi_two）
            screen = open_recent_submenu(tui)
            wx, wy = find_text_cell(screen, "duo.code-work")
            tui.send(sgr_left_click(wx, wy), settle=0.25)
            wait_for(
                tui,
                lambda s: "multi_one" in s and "multi_two" in s,
                "reopened .code-workspace multi-root",
            )

            # 2d) 点击 Clear Recently Opened -> 清空 recent.json，重开菜单显示 No Recent Workspaces
            screen = open_recent_submenu(tui)
            cx, cy = find_text_cell(screen, "Clear Recently Opened")
            tui.send(sgr_left_click(cx, cy), settle=0.20)
            wait_for(
                tui,
                lambda s: "Cleared recently opened" in s,
                "cleared recent status",
            )
            cleared = json.loads(recent_json.read_text())
            assert cleared["entries"] == [], f"expected empty entries: {cleared}"

            screen = open_recent_submenu(tui)
            assert "No Recent Workspaces" in screen, f"empty header missing:\n{screen}"
            assert "Clear Recently Opened" not in screen, (
                f"Clear row should be hidden when empty:\n{screen}"
            )
            tui.send(ESC, settle=0.12)
            # 退出子菜单回到父级 File 菜单，直接点击 Exit 退出并验证退出码 0
            screen = wait_for(tui, lambda s: "Exit" in s and "Open File" in s, "parent File menu")
            ex, ey = find_text_cell(screen, "Exit")
            tui.send(sgr_left_click(ex, ey), settle=0.20)
            assert tui.wait_exit(timeout=5.0) == 0
        finally:
            tui.close()

    print("FILE MENU OPEN RECENT REAL PTY TEST PASSED!")


if __name__ == "__main__":
    main()
