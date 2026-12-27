#!/usr/bin/env python3
"""F01 活动栏 File 菜单与共享 PathPicker（Open File / Open Folder / Exit）真实 PTY 回归测试。

验证真实用户操作路径：
* 点击活动栏最顶部 File 图标（fallback `·`）打开菜单，校验 Open File… / Open Folder… /
  Open Recent / Exit 四项；
* Open File…：
  - 默认高亮跳过 `..` 选中首个真实条目；
  - 空输入按 Backspace 退到父目录；
  - 键入前缀出现 Suggestions，按 Tab / Shift+Tab 在建议间循环填充；
  - Tab 填入带 `/` 的目录后按 Enter 只进入浏览，不意外关闭或切根；
  - 点击输入框 `×` 按钮清空输入；
  - 输入工作区外部文件绝对路径按 Ctrl+Enter（CSI-u）在固定标签打开外部文件并聚焦编辑器；
* Open Folder…：
  - 输入普通文件路径按 Enter 显示 `Not a folder` 报错且保持弹窗开启；
  - 输入不存在路径按 Enter 显示错误提示且保持弹窗开启；
  - 浏览/输入有效目标目录并点击主按钮 `Select Folder`（或 Ctrl+Enter）切换工作区根，
    Explorer 刷新显示新目录内容且保留先前打开的外部文件标签；
* 修改已打开文件使其变脏，点击 File → Exit，验证触发未保存改动确认弹窗而不是直接丢失退出。

用法：
    cargo build --bin croft
    python3 docs/file_menu_path_picker_pty_test.py
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import picker_nav_pty_test as pnav  # noqa: E402
import vim_pty_test as vt  # noqa: E402

ENTER = b"\r"
CTRL_ENTER = b"\x1b[13;5u"
TAB = b"\t"
SHIFT_TAB = b"\x1b[Z"
BACKSPACE = b"\x7f"
ESC = b"\x1b"
ROW_BAR = "\u258e"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def sgr_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_file_icon(tui: vt.RealCroftPty) -> tuple[int, int]:
    lines = tui.screen_text().splitlines()
    for y, line in enumerate(lines[:10]):
        col = line[:4].find("F")
        if col >= 0:
            for fy in range(max(0, y - 3), y):
                fcol = lines[fy][:4].find("·")
                if fcol >= 0:
                    return fcol + 1, fy + 1
    raise AssertionError(f"File 图标未找到:\n{tui.screen_text()}")


def find_text_cell(screen: str, needle: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        x = line.find(needle)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} 未找到:\n{screen}")


def selected_picker_line(tui: vt.RealCroftPty) -> str:
    return pnav.path_selected_row(tui.screen_text())[1]


def open_file_menu_item(tui: vt.RealCroftPty, label: str) -> str:
    fx, fy = find_file_icon(tui)
    tui.send(sgr_click(fx, fy), settle=0.20)
    screen = wait_for(
        tui,
        lambda s: "Open File" in s and "Open Folder" in s and "Open Recent" in s and "Exit" in s,
        "File 菜单四项齐全",
    )
    x, y = find_text_cell(screen, label)
    tui.send(sgr_click(x, y), settle=0.25)
    return tui.screen_text()


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("F01 File menu & shared PathPicker Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-f01-picker-") as root_str:
        root = Path(root_str)
        ws1 = root / "ws_one"
        ws2 = root / "ws_two"
        ext_dir = root / "external_box"
        for d in (ws1, ws2, ext_dir, ws1 / "dir_alpha", ws1 / "dir_beta"):
            d.mkdir()
        (ws1 / "dir_alpha" / "inside_alpha.txt").write_text("inside alpha\n")
        (ws1 / "dir_beta" / "inside_beta.txt").write_text("inside beta\n")
        (ws1 / "local.txt").write_text("local body\n")
        (ws2 / "ws_two_marker.txt").write_text("marker in ws2\n")
        ext_file = ext_dir / "outside_note.txt"
        ext_file.write_text("OUTSIDE_FILE_MARKER\n")

        tui = vt.RealCroftPty(
            croft_bin,
            ws1,
            open_file=ws1 / "local.txt",
            zen=False,
            cols=130,
            rows=32,
            config={"vim_mode": False},
        )
        try:
            wait_for(tui, lambda s: "local body" in s and "EXPLORER" in s, "初始工作区就绪", timeout=8.0)
            tui.pump(0.35)

            # 1. 打开 Open File…，校验默认跳过 `..` 选中首个真实目录 dir_alpha
            open_file_menu_item(tui, "Open File")
            wait_for(tui, lambda s: "Current folder" in s and "dir_alpha" in s, "Open File 列出当前目录")
            sel = selected_picker_line(tui)
            assert "dir_alpha" in sel and ".." not in sel, f"默认应跳过 .. 选中 dir_alpha，实际: {sel!r}"

            # 2. 输入前缀 `dir_`，验证 Suggestions、Tab/Shift+Tab 循环与 Tab 后 Enter 仅浏览
            tui.send("dir_", settle=0.40)
            wait_for(tui, lambda s: "Suggestions" in s and "dir_beta" in s, "Suggestions 列出 dir_alpha 与 dir_beta")
            tui.send(TAB, settle=0.25)
            wait_for(tui, lambda s: "dir_alpha/" in s, "首次 Tab 填入 dir_alpha/")
            tui.send(TAB, settle=0.25)
            wait_for(tui, lambda s: "dir_beta/" in s, "再次 Tab 循环到 dir_beta/")
            tui.send(SHIFT_TAB, settle=0.25)
            wait_for(tui, lambda s: "dir_alpha/" in s, "Shift+Tab 回到 dir_alpha/")
            # Tab 填入目录后按 Enter 应进入浏览 dir_alpha（显示 inside_alpha.txt），不关闭弹窗
            tui.send(ENTER, settle=0.40)
            wait_for(tui, lambda s: "inside_alpha.txt" in s and "Current folder" in s, "Tab 后 Enter 仅进入浏览 dir_alpha")

            # 3. 空输入按 Backspace 返回父目录 ws_one，再按一次回到 root（看到 external_box）
            tui.send(BACKSPACE, settle=0.35)
            wait_for(tui, lambda s: "dir_beta" in s and "local.txt" in s, "空输入 Backspace 返回 ws_one")

            # 4. 键入一些字符，点击输入框右侧 `×` 清空输入
            tui.send("junk_text", settle=0.30)
            screen = wait_for(tui, lambda s: "junk_text" in s and "×" in s, "出现 × 清除按钮")
            cx, cy = find_text_cell(screen, "×")
            tui.send(sgr_click(cx, cy), settle=0.30)
            wait_for(tui, lambda s: "junk_text" not in s and "dir_alpha" in s, "点击 × 清空输入并保留当前目录")

            # 5. 输入工作区外部文件绝对路径并按 Ctrl+Enter 在固定标签打开并聚焦编辑器
            tui.send(str(ext_file), settle=0.45)
            tui.send(CTRL_ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "OUTSIDE_FILE_MARKER" in s and "Current folder" not in s,
                "Ctrl+Enter 打开工作区外文件并聚焦编辑器",
            )
            print("  Open File (skip .. / Tab cycle / Enter browse / Backspace / × / outside file): ok")

            # 6. 打开 Open Folder…：测试文件路径报错、不存在路径报错、以及切根保留外部标签
            open_file_menu_item(tui, "Open Folder")
            wait_for(tui, lambda s: "Select Folder" in s and "Current folder" in s, "Open Folder 弹窗打开")

            # 输入普通文件路径按 Ctrl+Enter -> Not a folder 报错且弹窗保持打开
            tui.send(str(ext_file), settle=0.40)
            tui.send(CTRL_ENTER, settle=0.35)
            wait_for(tui, lambda s: "Not a folder" in s and "Select Folder" in s, "文件路径报错 Not a folder 且保持弹窗")

            # 点 `×` 清除，输入不存在路径 -> No such folder 报错且保持弹窗
            screen = tui.screen_text()
            cx, cy = find_text_cell(screen, "×")
            tui.send(sgr_click(cx, cy), settle=0.25)
            tui.send(str(root / "definitely_missing_dir"), settle=0.35)
            tui.send(CTRL_ENTER, settle=0.35)
            wait_for(tui, lambda s: "No such folder" in s and "Select Folder" in s, "缺失路径报错 No such folder 且保持弹窗")

            # 点 `×` 清除，输入有效目录 ws2 并点击主按钮 `Select Folder` 切根
            screen = tui.screen_text()
            cx, cy = find_text_cell(screen, "×")
            tui.send(sgr_click(cx, cy), settle=0.25)
            tui.send(str(ws2), settle=0.40)
            screen = tui.screen_text()
            bx, by = find_text_cell(screen, "Select Folder")
            tui.send(sgr_click(bx, by), settle=0.45)
            wait_for(
                tui,
                lambda s: "ws_two_marker.txt" in s and "OUTSIDE_FILE_MARKER" in s and "Select Folder" not in s,
                "Open Folder 切换工作区根至 ws_two 且保留已打开外部文件标签",
            )
            print("  Open Folder (validation errors / re-root keeping open tabs): ok")

            # 7. 修改当前已打开文件使其变脏，点击 File → Exit 校验未保存改动守卫
            tui.send("DIRTY_EDIT ", settle=0.25)
            wait_for(tui, lambda s: "DIRTY_EDIT" in s, "编辑器内容变脏")
            open_file_menu_item(tui, "Exit")
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" in s and "[D]iscard and quit" in s,
                "脏文件下 File -> Exit 弹出未保存改动确认守卫",
            )
            # 先 Esc 取消，验证不退出
            tui.send(ESC, settle=0.25)
            wait_for(tui, lambda s: "UNSAVED CHANGES" not in s and "Cancelled" in s, "Esc 取消退出")
            # 再次触发 Ctrl+Q，按 d 放弃改动干净退出
            tui.send(b"\x11", settle=0.25)
            wait_for(tui, lambda s: "UNSAVED CHANGES" in s and "[D]iscard and quit" in s, "再次弹出退出确认")
            tui.send(b"d", settle=0.15)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
            print("  File -> Exit unsaved guard: ok")
        finally:
            tui.close()

    print("FILE MENU & SHARED PATH PICKER REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
