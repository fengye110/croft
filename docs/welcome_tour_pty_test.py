#!/usr/bin/env python3
"""欢迎页/命令面板移除 Take the Tour 入口的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘操作路径验证：

* boxed 主题（black）的欢迎页不再显示底部 Take the Tour 按钮；
* 点击原来按钮所在的底部中央区域不会启动 guided tour；
* 命令面板（Ctrl+Shift+P）搜索 `tour` 不再出现 `Help: Take the Tour`；
* Croft Loch 主题欢迎页的 Start 列表只有 New File / Go to File / Command
  Palette 三行，不含 Take the Tour；终端很矮放不下 Start 列表时也不会出现
  tour chip；
* 命令行入口 `croft demo` 仍能启动 guided tour（进度 1/8），Esc 退出后回到
  欢迎页、提示 `Tour finished`，并且不残留演示用的临时项目；
* 老用户 `config.json` 里的 `tour_done` 会被静默忽略/清理：外部修改设置文件
  触发重载后状态栏显示 `Settings reloaded`，不带 unknown setting 告警。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/welcome_tour_pty_test.py

可用 `CROFT_BIN` 指定其它二进制。
"""

from __future__ import annotations

import shlex
import stat
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_P = b"\x1b[112;6u"  # CSI-u Ctrl+Shift+P（打开命令面板）
ESC = b"\x1b"


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """在 1-based (col, row) 处发送真实的 xterm SGR 鼠标左键按下 + 抬起。"""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def check_boxed_theme_welcome(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-no-tour-black-") as ws:
        tui = vt.RealCroftPty(
            croft_bin, Path(ws), config={"theme": "black"}, rows=36, cols=140
        )
        try:
            tui.wait_contains("IN THIS", timeout=8.0)
            tui.pump(0.4)
            screen = tui.screen_text()
            assert "LIGHTWEIGHT." in screen, f"不在欢迎页:\n{screen}"
            assert "Take the Tour" not in screen, (
                f"boxed 主题欢迎页仍显示 Take the Tour:\n{screen}"
            )

            # 点击原来底部按钮所在的位置（底部倒数第二行中央），不应启动 tour。
            sgr_left_click(tui, 140 // 2, 36 - 2)
            tui.pump(0.5)
            after_click = tui.screen_text()
            assert "1/8" not in after_click and "Tour" not in after_click, (
                f"点击原按钮位置启动了 tour:\n{after_click}"
            )

            # 命令面板中不再有 Help: Take the Tour。输入完整标题后应出现
            # 面板独有的空结果提示，确保 Ctrl+Shift+P 真的打开了面板。
            tui.send(CTRL_SHIFT_P, settle=0.3)
            tui.wait_contains("Command Palette", timeout=4.0)
            tui.send("help take the tour", settle=0.4)
            screen = tui.wait_contains("No commands match", timeout=4.0)
            assert "Take the Tour" not in screen, (
                f"命令面板仍显示 Take the Tour:\n{screen}"
            )
            assert "Help: Take the Tour" not in screen, (
                f"命令面板仍显示 Help: Take the Tour:\n{screen}"
            )
            tui.send(ESC, settle=0.25)
        finally:
            tui.close()
    print("  boxed 主题欢迎页无 Take the Tour、点击不启动 tour、命令面板无该命令: ok")


def check_loch_theme(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-no-tour-loch-") as ws:
        tui = vt.RealCroftPty(
            croft_bin, Path(ws), config={"theme": "loch"}, rows=36, cols=140
        )
        try:
            tui.wait_contains("What's new", timeout=8.0)
            tui.pump(0.4)
            screen = tui.screen_text()
            assert "Take the Tour" not in screen, (
                f"Loch 欢迎页仍显示 Take the Tour:\n{screen}"
            )
            for label in ("New File", "Go to File", "Command Palette"):
                assert label in screen, f"Loch Start 列表缺少 {label!r}:\n{screen}"
        finally:
            tui.close()

        # 终端太矮、Start 列表放不下时也不显示 tour chip。先等欢迎页的
        # 标语出现，再断言 Start 列表确实隐藏且没有 Take the Tour 入口。
        tui = vt.RealCroftPty(
            croft_bin, Path(ws), config={"theme": "loch"}, rows=9, cols=100
        )
        try:
            screen = tui.wait_contains("Lightweight", timeout=8.0)
            assert "New File" not in screen, (
                f"窄屏下 Start 列表本该隐藏:\n{screen}"
            )
            assert "Take the Tour" not in screen, (
                f"Loch 窄屏仍显示 tour chip:\n{screen}"
            )
        finally:
            tui.close()
    print("  Loch 欢迎页三行 Start 无 Take the Tour、窄屏隐藏 Start 且无 tour chip: ok")


def check_legacy_tour_done_config(croft_bin: str) -> None:
    """旧配置里的 tour_done 不应触发 unknown setting 告警。"""
    with tempfile.TemporaryDirectory(prefix="croft-legacy-tour-done-") as ws:
        tui = vt.RealCroftPty(
            croft_bin,
            Path(ws),
            config={"theme": "black", "tour_done": True},
            rows=36,
            cols=140,
        )
        try:
            tui.wait_contains("IN THIS", timeout=8.0)
            cfg = tui.xdg_config / "croft" / "config.json"
            # 在外部改动设置文件，触发 croft 的配置监听与重新合并；
            # 若 tour_done 被当成未知设置，状态栏会报告 warning。
            cfg.write_text(cfg.read_text() + "\n// reload\n")
            screen = tui.wait_contains("Settings reloaded", timeout=8.0)
            tui.pump(0.3)
            screen = tui.screen_text()
            assert "Settings reloaded with" not in screen and "warning" not in screen.lower(), (
                f"旧 tour_done 触发了设置告警:\n{screen}"
            )
        finally:
            tui.close()
    print("  旧配置 tour_done 静默忽略：重载无 unknown setting 告警: ok")


def check_croft_demo(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-demo-keep-") as ws, \
            tempfile.TemporaryDirectory(prefix="croft-demo-wrapper-") as wrap:
        # 用临时包装脚本走真实的 `croft demo` 子命令（harness 固定以工作区
        # 作为位置参数启动二进制）。
        wrapper = Path(wrap) / "croft-demo-wrapper.sh"
        wrapper.write_text(
            "#!/bin/sh\n"
            'cd "$1" || exit 1\n'
            f"exec {shlex.quote(croft_bin)} demo\n"
        )
        wrapper.chmod(wrapper.stat().st_mode | stat.S_IXUSR)

        tui = vt.RealCroftPty(str(wrapper), Path(ws), rows=36, cols=140)
        try:
            tui.wait_contains("1/8", timeout=10.0)
            assert "Take the Tour" not in tui.screen_text()
            tui.send(ESC, settle=0.5)
            tui.wait_contains("Tour finished", timeout=5.0)
            tui.pump(0.3)
            screen = tui.screen_text()
            assert "Take the Tour" not in screen, (
                f"退出 tour 后欢迎页仍有入口:\n{screen}"
            )
            demo_root = tui.home / ".cache" / "croft" / "demo"
            leftovers = (
                list(demo_root.glob("croft-demo-*")) if demo_root.exists() else []
            )
            assert not leftovers, f"demo 临时项目残留: {leftovers}"
        finally:
            tui.close()
    print("  croft demo 仍可启动 tour，Esc 退出并清理临时项目: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Welcome no-Tour Real PTY test...")
    check_boxed_theme_welcome(croft_bin)
    check_loch_theme(croft_bin)
    check_croft_demo(croft_bin)
    check_legacy_tour_done_config(croft_bin)
    print("WELCOME NO-TOUR REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
