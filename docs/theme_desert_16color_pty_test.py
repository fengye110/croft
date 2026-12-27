#!/usr/bin/env python3
"""F07 主题扩展（Dark 2026 / Desert / Desert256）与 16 色量化真实 PTY 回归测试。

验证真实终端渲染输出：
* TrueColor 下 Vim Desert 主题：编辑区画布 #333333、Rust 注释 #6dceeb、关键字 #f0e68c、
  字符串 #ffa0a0、函数/变量 #89fb98；
* TrueColor 下 Vim Desert256 主题：编辑区画布 #000000、注释 #87ceeb、关键字 #f0e68c、
  字符串 #ffa0a0、函数/变量 #98fb98；
* 16 色终端（TERM=xterm，无 COLORTERM）下 Desert256 打开 Rust 文件：
  高饱和语法色相保留（函数/变量→ANSI 绿、关键字→ANSI 黄、字符串→ANSI 红、
  注释→ANSI 青），不坍缩为全灰；
* 16 色终端下默认 Dark 2026 主题：状态栏文字与背景不坍缩到同一槽（可读对比度），
  且分层面板分隔线（hairline ▁/▏）前景色异于背景色，不会消失在黑底中。

用法：
    cargo build --bin croft
    python3 docs/theme_desert_16color_pty_test.py
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

SAMPLE_RS = """\
// comment_line
fn compute_sum(alpha_val: usize) -> usize {
    let label_str = "hello_desert";
    alpha_val + label_str.len()
}
"""

ANSI16 = {
    "ansi0": (0, 0, 0),
    "ansi1": (205, 0, 0),
    "ansi2": (0, 205, 0),
    "ansi3": (205, 205, 0),
    "ansi4": (0, 0, 238),
    "ansi5": (205, 0, 205),
    "ansi6": (0, 205, 205),
    "ansi7": (229, 229, 229),
    "ansi8": (127, 127, 127),
    "ansi9": (255, 0, 0),
    "ansi10": (0, 255, 0),
    "ansi11": (255, 255, 0),
    "ansi12": (92, 92, 255),
    "ansi13": (255, 0, 255),
    "ansi14": (0, 255, 255),
    "ansi15": (255, 255, 255),
}


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 6.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def token_style(tui: vt.RealCroftPty, token: str) -> tuple[str, str]:
    lines = tui.screen_text().splitlines()
    # 跳过顶部标签栏/面包屑栏（y < 3），只在编辑器正文行查找语法 token
    for y in range(2, len(lines) - 1):
        line = lines[y]
        if ">" in line and "sample.rs" in line:
            continue
        x = line.find(token)
        if x >= 0:
            return tui.cell_style(x, y)
    raise AssertionError(f"token {token!r} not found in editor body:\n{tui.screen_text()}")


def contrast_ratio(a: tuple[int, int, int], b: tuple[int, int, int]) -> float:
    def lum(rgb: tuple[int, int, int]) -> float:
        def ch(v: int) -> float:
            s = v / 255.0
            return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4

        return 0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])

    la, lb = lum(a), lum(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def exercise_truecolor_desert(croft_bin: str, theme_id: str, expected: dict[str, str]) -> None:
    with tempfile.TemporaryDirectory(prefix=f"croft-theme-{theme_id}-") as ws_str:
        ws = Path(ws_str)
        rs = ws / "sample.rs"
        rs.write_text(SAMPLE_RS)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=rs,
            config={"theme": theme_id},
            cols=120,
            rows=24,
        )
        try:
            wait_for(tui, lambda s: "compute_sum" in s and "hello_desert" in s, f"{theme_id} 渲染 Rust 文件")
            tui.pump(0.35)
            # 光标在第一行，先下移到空白末行，避免当前行高亮影响第一行背景色断言
            tui.send("G", settle=0.25)

            comment_fg, comment_bg = token_style(tui, "comment_line")
            kw_fg, _ = token_style(tui, "fn ")
            fn_fg, _ = token_style(tui, "compute_sum")
            var_fg, _ = token_style(tui, "label_str")
            str_fg, _ = token_style(tui, "hello_desert")

            assert comment_bg == expected["bg"], f"{theme_id} 画布背景期望 {expected['bg']}, 实际 {comment_bg}"
            assert comment_fg == expected["comment"], f"{theme_id} 注释色期望 {expected['comment']}, 实际 {comment_fg}"
            assert kw_fg == expected["keyword"], f"{theme_id} 关键字色期望 {expected['keyword']}, 实际 {kw_fg}"
            assert fn_fg == expected["function"], f"{theme_id} 函数色期望 {expected['function']}, 实际 {fn_fg}"
            assert var_fg == expected["variable"], f"{theme_id} 变量色期望 {expected['variable']}, 实际 {var_fg}"
            assert str_fg == expected["string"], f"{theme_id} 字符串色期望 {expected['string']}, 实际 {str_fg}"

            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  TrueColor {theme_id}: ok")


def exercise_ansi16_desert256_syntax(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-theme-16c-desert-") as ws_str:
        ws = Path(ws_str)
        rs = ws / "sample.rs"
        rs.write_text(SAMPLE_RS)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=rs,
            config={"theme": "desert256"},
            env_overrides={"TERM": "xterm", "COLORTERM": None},
            cols=120,
            rows=24,
        )
        try:
            wait_for(tui, lambda s: "compute_sum" in s and "hello_desert" in s, "16 色 Desert256 渲染 Rust")
            tui.pump(0.35)
            tui.send("G", settle=0.25)

            comment_fg, _ = token_style(tui, "comment_line")
            kw_fg, _ = token_style(tui, "fn ")
            fn_fg, _ = token_style(tui, "compute_sum")
            var_fg, _ = token_style(tui, "label_str")
            str_fg, _ = token_style(tui, "hello_desert")

            assert comment_fg in ("ansi6", "ansi14"), f"16 色注释应为青色，实际 {comment_fg}"
            assert kw_fg in ("ansi3", "ansi11"), f"16 色关键字应为黄色，实际 {kw_fg}"
            assert fn_fg in ("ansi2", "ansi10"), f"16 色函数应为绿色，实际 {fn_fg}"
            assert var_fg in ("ansi2", "ansi10"), f"16 色变量应为绿色，实际 {var_fg}"
            assert str_fg in ("ansi1", "ansi9"), f"16 色字符串应为红色，实际 {str_fg}"

            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  16-colour Desert256 Rust syntax hues: ok")


def exercise_ansi16_dark2026_chrome(croft_bin: str) -> None:
    """16 色下默认 Dark 2026 主题：状态栏文字可读且 hairline 边界可见。"""
    with tempfile.TemporaryDirectory(prefix="croft-theme-16c-dark2026-") as ws_str:
        ws = Path(ws_str)
        rs = ws / "sample.rs"
        rs.write_text(SAMPLE_RS)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=rs,
            zen=False,
            env_overrides={"TERM": "xterm", "COLORTERM": None},
            cols=120,
            rows=24,
        )
        try:
            wait_for(tui, lambda s: "EXPLORER" in s and "Ln 1, Col 1" in s, "16 色默认 Dark 2026 就绪")
            tui.pump(0.35)
            lines = tui.screen_text().splitlines()

            # 状态栏（最后一行）：所有非空白单元格不得前背景同槽，且常规标签文字对比度 >= 4.5
            status_y = len(lines) - 1
            status_line = lines[status_y]
            checked_status = 0
            for x, ch in enumerate(status_line):
                if ch.strip() == "" or ch in ("\u258c", "\u2590"):
                    continue
                fg, bg = tui.cell_style(x, status_y)
                if fg in ANSI16 and bg in ANSI16:
                    assert fg != bg, f"状态栏 col {x} ({ch!r}) 前背景同槽 {fg}"
                    checked_status += 1
            assert checked_status >= 8, f"状态栏检查字符数过少: {checked_status}"
            for label in ("Ln 1, Col 1", "Spaces: 4", "UTF-8"):
                lx = status_line.find(label)
                assert lx >= 0, f"状态栏缺少 {label!r}: {status_line!r}"
                fg, bg = tui.cell_style(lx, status_y)
                if fg in ANSI16 and bg in ANSI16:
                    ratio = contrast_ratio(ANSI16[fg], ANSI16[bg])
                    assert ratio >= 4.5, f"状态栏标签 {label!r} {fg}/{bg} 对比度不足: {ratio:.2f}"

            # 分层分隔线 hairline（▁ 或 ▏）：不能与背景坍缩到同一 ANSI 槽
            hairline_checked = 0
            for y, line in enumerate(lines[:-1]):
                for x, ch in enumerate(line):
                    if ch in ("\u2581", "\u258f"):
                        fg, bg = tui.cell_style(x, y)
                        if fg in ANSI16 and bg in ANSI16:
                            assert fg != bg, f"hairline {ch!r} at ({x},{y}) 坍缩为同槽 {fg}"
                            hairline_checked += 1
            assert hairline_checked >= 10, f"未检测到足够的 hairline 分隔线: {hairline_checked}"

            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  16-colour default Dark 2026 status bar & hairlines: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("F07 Theme (Desert / Desert256 / Dark 2026) & 16-colour Real PTY test...")
    exercise_truecolor_desert(
        croft_bin,
        "desert",
        {
            "bg": "#333333",
            "comment": "#6dceeb",
            "keyword": "#f0e68c",
            "function": "#89fb98",
            "variable": "#89fb98",
            "string": "#ffa0a0",
        },
    )
    exercise_truecolor_desert(
        croft_bin,
        "desert256",
        {
            "bg": "#000000",
            "comment": "#87ceeb",
            "keyword": "#f0e68c",
            "function": "#98fb98",
            "variable": "#98fb98",
            "string": "#ffa0a0",
        },
    )
    exercise_ansi16_desert256_syntax(croft_bin)
    exercise_ansi16_dark2026_chrome(croft_bin)
    print("THEME DESERT & 16-COLOUR REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
