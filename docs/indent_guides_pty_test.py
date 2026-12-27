#!/usr/bin/env python3
"""缩进参考线三模式（cursor / all / off）与旧 disable_indent_guides 迁移的真实 PTY 回归测试。

验证真实用户操作路径与屏幕绘制结果：
* 默认模式 `cursor`：光标位于 3 层嵌套代码块最内层时，只绘制光标所在代码块的单条 `│`
  缩进参考线，外层其余缩进列不绘制 `│`；光标移到第 0 层顶格行时缩进列无 `│`；
* 通过命令面板 `View: Toggle Indent Guides` 依次切换 `cursor` → `all` → `off` → `cursor`：
  - `all`：状态栏显示 `Indent Guides: all`，多级缩进列（含块内空行）同时绘制 `│`，
    且 `config.json` 持久化 `"indent_guides": "all"`；
  - `off`：状态栏显示 `Indent Guides: off`，所有缩进列的 `│` 消失，
    且 `config.json` 持久化 `"indent_guides": "off"`；
  - 回到 `cursor`：状态栏显示 `Indent Guides: cursor`，恢复仅绘制当前块单条 `│`；
* 旧配置迁移：
  - `config.json` 仅含 `"disable_indent_guides": true` 启动时迁移为 `off`（无 `│` 且无未知设置告警）；
  - `config.json` 仅含 `"disable_indent_guides": false` 启动时迁移为 `cursor`（仅绘制当前块 `│` 且无告警）。

用法（仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/indent_guides_pty_test.py
"""

from __future__ import annotations

import json
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_P = b"\x1b[112;6u"
GUIDE = "\u2502"  # │

SAMPLE_CODE = "\n".join(
    [
        "const TOP: i32 = 0;",
        "fn outer() {",
        "    if a {",
        "        if b {",
        "            let x = 1;",
        "",
        "            let y = 2;",
        "        }",
        "    }",
        "}",
        "",
    ]
)


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def guide_cols_on_row(screen: str, needle: str) -> list[int]:
    """返回包含 `needle` 的代码行里、正文左侧缩进区中绘制 `│` 的相对列偏移列表。"""
    for line in screen.splitlines():
        pos = line.find(needle)
        if pos >= 0:
            # 行号 gutter 位于文本区左缘之前；文本从 `fn outer()` 的 `f` 所在列起始
            return line, pos
    raise AssertionError(f"row containing {needle!r} not found:\n{screen}")


def text_origin_col(screen: str) -> int:
    for line in screen.splitlines():
        idx = line.find("fn outer()")
        if idx >= 0:
            return idx
    raise AssertionError(f"cannot locate text origin (`fn outer()`):\n{screen}")


def indent_guides_offsets(screen: str, row_needle: str) -> list[int]:
    origin = text_origin_col(screen)
    for line in screen.splitlines():
        pos = line.find(row_needle)
        if pos >= 0:
            prefix = line[origin:pos]
            return [i for i, ch in enumerate(prefix) if ch == GUIDE]
    raise AssertionError(f"row containing {row_needle!r} not found:\n{screen}")


def blank_line_guides_offsets(screen: str) -> list[int]:
    """返回 `let x = 1;` 与 `let y = 2;` 之间空行的缩进 `│` 相对列偏移列表。"""
    origin = text_origin_col(screen)
    lines = screen.splitlines()
    for i, line in enumerate(lines):
        if "let x = 1;" in line and i + 1 < len(lines):
            blank = lines[i + 1]
            # 最多查看前 16 列缩进区
            seg = blank[origin : origin + 16]
            return [j for j, ch in enumerate(seg) if ch == GUIDE]
    raise AssertionError(f"blank line after `let x = 1;` not found:\n{screen}")


def run_palette_toggle(tui: vt.RealCroftPty, expect_status: str) -> str:
    tui.send(CTRL_SHIFT_P, settle=0.15)
    wait_for(tui, lambda s: "Command Palette" in s or ">" in s, "Command Palette")
    tui.send("View: Toggle Indent Guides", settle=0.15)
    wait_for(tui, lambda s: "Toggle Indent Guides" in s, "Toggle Indent Guides item")
    tui.send(b"\r", settle=0.20)
    return wait_for(
        tui,
        lambda s: expect_status in s,
        f"status {expect_status!r}",
    )


def test_modes_and_persistence(croft_bin: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-indent-guides-") as ws_str:
        ws = Path(ws_str)
        src = ws / "demo.rs"
        src.write_text(SAMPLE_CODE)
        cfg = {
            "vim_mode": True,
            "suppress_terminal_warning": True,
        }
        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=src, config=cfg, rows=30, cols=100, zen=True
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            screen = tui.wait_contains("let y = 2;", timeout=5.0)

            # 光标在顶层独立行（const TOP）：默认 cursor 模式不属于任何缩进块，无参考线
            assert indent_guides_offsets(screen, "let x = 1;") == [], (
                f"cursor mode on top-level line must draw no guide:\n{screen}"
            )

            # 移到第 2 行（fn outer() {）：cursor 模式只画外层第 0 列单条引导线
            tui.send("j", settle=0.12)
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == [0],
                "cursor mode outer block single guide at col 0",
            )
            assert indent_guides_offsets(screen, "if b {") == [0]

            # 移动到第 5 行（`            let x = 1;`），光标在第 3 层块内（块头 `if b {` 缩进 8）
            tui.send("3j", settle=0.15)
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == [8],
                "cursor mode single active guide at col 8",
            )
            assert indent_guides_offsets(screen, "let y = 2;") == [8], (
                f"cursor mode should highlight only inner block col 8:\n{screen}"
            )
            assert blank_line_guides_offsets(screen) == [8], (
                f"cursor mode should continue col 8 across interior blank line:\n{screen}"
            )
            assert indent_guides_offsets(screen, "if b {") == [], (
                f"cursor mode must not draw outer col 0/4 guides:\n{screen}"
            )

            # 1) cursor -> all
            screen = run_palette_toggle(tui, "Indent Guides: all")
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == [0, 4, 8],
                "all mode guides at cols 0, 4, 8",
            )
            assert indent_guides_offsets(screen, "if b {") == [0, 4], (
                f"all mode must draw outer guides on `if b`:\n{screen}"
            )
            assert blank_line_guides_offsets(screen) == [0, 4, 8], (
                f"all mode must draw all guides across blank line:\n{screen}"
            )
            cfg_path = tui.xdg_config / "croft" / "config.json"
            assert json.loads(cfg_path.read_text()).get("indent_guides") == "all"

            # 2) all -> off
            run_palette_toggle(tui, "Indent Guides: off")
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == [],
                "off mode draws no guides",
            )
            assert blank_line_guides_offsets(screen) == []
            assert json.loads(cfg_path.read_text()).get("indent_guides") == "off"

            # 3) off -> cursor
            run_palette_toggle(tui, "Indent Guides: cursor")
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == [8],
                "cursor mode restored at col 8",
            )
            assert json.loads(cfg_path.read_text()).get("indent_guides") == "cursor"

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  indent_guides cursor -> all -> off -> cursor & persistence: ok")


def test_legacy_migration(croft_bin: Path, legacy_disable: bool) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-indent-legacy-") as ws_str:
        ws = Path(ws_str)
        src = ws / "demo.rs"
        src.write_text(SAMPLE_CODE)
        cfg = {
            "vim_mode": True,
            "suppress_terminal_warning": True,
            "disable_indent_guides": legacy_disable,
        }
        tui = vt.RealCroftPty(
            croft_bin, ws, open_file=src, config=cfg, rows=30, cols=100, zen=True
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("let y = 2;", timeout=5.0)
            tui.send("4j", settle=0.18)
            expected = [] if legacy_disable else [8]
            screen = wait_for(
                tui,
                lambda s: indent_guides_offsets(s, "let x = 1;") == expected,
                f"legacy disable_indent_guides={legacy_disable} -> {expected}",
            )
            assert "unknown setting" not in screen.lower(), (
                f"legacy key must migrate silently without warning:\n{screen}"
            )
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  legacy disable_indent_guides={legacy_disable} migration: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Indent guides (cursor/all/off) & legacy migration Real PTY test...")
    test_modes_and_persistence(croft_bin)
    test_legacy_migration(croft_bin, legacy_disable=True)
    test_legacy_migration(croft_bin, legacy_disable=False)
    print("INDENT GUIDES REAL PTY TEST PASSED!")


if __name__ == "__main__":
    main()
