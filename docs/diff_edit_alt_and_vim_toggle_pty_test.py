#!/usr/bin/env python3
"""针对 Review 修复的两个真实 Diff 交互缺陷的真实 PTY 回归测试：

1. Bug 2（F24）：非 Vim 模式下点击 Diff 右栏进入内联编辑态后，`Alt+Down`/`Alt+Up`
   与 `Alt+Right`（左覆写右）仍必须生效（先退出编辑选区再执行 hunk 跳转/覆写），
   不再被 `is_editing_right()` 分支静默吞掉；
2. Bug 3（F23/F22）：Vim 模式下在可编辑 Diff 右栏处于 Visual 选区时，点击状态栏
   VIM/VISUAL 胶囊关闭 Vim 后必须同步清理 `diff.selection`，不得让残留右栏选区
   悄悄把 Diff 切入右栏内联编辑态导致后续按键意外改写文件。

用法：
    cargo build --bin croft
    python3 docs/diff_edit_alt_and_vim_toggle_pty_test.py
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

ALT_UP_META = b"\x1b\x1b[A"
ALT_DOWN = b"\x1b[1;3B"
ALT_LEFT = b"\x1b[1;3D"
ALT_RIGHT = b"\x1b[1;3C"
CTRL_Z = b"\x1a"
CTRL_Q = b"\x11"
CTRL_P = b"\x10"
ENTER = b"\r"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> str:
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


def find_text_cell(
    screen: str, needle: str, min_x: int = 0, max_x: int | None = None
) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        end = len(line) if max_x is None else min(len(line), max_x)
        x = line.find(needle, min_x, end)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} 未找到:\n{screen}")


def make_two_hunk_repo(ws: Path) -> Path:
    def git(*args: str) -> None:
        subprocess.run(["git", *args], cwd=ws, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    git("init", "-b", "main")
    git("config", "user.name", "Tester")
    git("config", "user.email", "t@example.com")
    f = ws / "demo.txt"
    lines = ["HUNK_ONE_OLD"] + [f"ctx_{i:02d}" for i in range(1, 22)] + ["HUNK_TWO_OLD"]
    f.write_text("\n".join(lines) + "\n")
    git("add", ".")
    git("commit", "-m", "init")
    lines2 = ["HUNK_ONE_NEW"] + [f"ctx_{i:02d}" for i in range(1, 22)] + ["HUNK_TWO_NEW"]
    f.write_text("\n".join(lines2) + "\n")
    return f


def open_working_diff(tui: vt.RealCroftPty) -> str:
    tui.send(CTRL_P, settle=0.25)
    tui.wait_contains("Search files by name")
    tui.send(">View: Show Source Control", settle=0.35)
    wait_for(tui, lambda s: "Show Source Control" in s, "Show Source Control 命令")
    tui.send(ENTER, settle=0.45)
    screen = wait_for(tui, lambda s: "CHANGES" in s and "demo.txt" in s, "Source Control 列出 demo.txt")
    dx, dy = find_text_cell(screen, "demo.txt")
    tui.send(sgr_click(dx, dy), settle=0.45)
    return wait_for(
        tui,
        lambda s: "HUNK_ONE_OLD" in s and "HUNK_ONE_NEW" in s,
        "打开 demo.txt 的工作区并排 Diff",
    )


def exercise_non_vim_right_edit_alt_hunk_keys(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-bug2-diff-edit-") as ws_str:
        ws = Path(ws_str)
        demo = make_two_hunk_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            zen=False,
            cols=130,
            rows=20,
            config={"vim_mode": False},
        )
        try:
            wait_for(tui, lambda s: "EXPLORER" in s, "非 Vim 工作区就绪")
            screen = open_working_diff(tui)
            # 点击右栏 HUNK_ONE_NEW 进入右栏内联编辑态
            rx, ry = find_text_cell(screen, "HUNK_ONE_NEW", min_x=40)
            tui.send(sgr_click(rx, ry), settle=0.25)
            # 验证已进入右栏编辑态：键入 X 再 Ctrl+Z 撤销（保持文件干净便于后续覆写）
            tui.send(b"X", settle=0.25)
            wait_for(tui, lambda s: "XHUNK_ONE_NEW" in s or "HUNK_ONE_NEWX" in s, "确认已进入右栏内联编辑态")
            tui.send(CTRL_Z, settle=0.25)
            wait_for(tui, lambda s: "XHUNK_ONE_NEW" not in s and "HUNK_ONE_NEWX" not in s, "撤销探测字符")

            # 仍处于右栏内联编辑态下按 Alt+Down：应立即退出编辑并跳到第二个 hunk（HUNK_TWO_NEW）
            tui.send(ALT_DOWN, settle=0.35)
            wait_for(
                tui,
                lambda s: "HUNK_TWO_NEW" in s,
                "右栏内联编辑态按 Alt+Down 应跳到 HUNK_TWO_NEW 而非被吞掉",
            )

            # 在 HUNK_TWO_NEW 点击进入右栏编辑态，再发 Meta 前缀 Alt+Up 跳回 HUNK_ONE_NEW
            screen = tui.screen_text()
            rx2, ry2 = find_text_cell(screen, "HUNK_TWO_NEW", min_x=40)
            tui.send(sgr_click(rx2, ry2), settle=0.25)
            tui.send(ALT_UP_META, settle=0.35)
            wait_for(
                tui,
                lambda s: "HUNK_ONE_NEW" in s,
                "右栏内联编辑态按 Meta Alt+Up 应退出编辑并跳回 HUNK_ONE_NEW",
            )

            # 跳回 HUNK_TWO_NEW，点击进入右栏编辑态，直接按 Alt+Right（左覆写右，还原该 hunk）
            tui.send(ALT_DOWN, settle=0.35)
            screen = wait_for(tui, lambda s: "HUNK_TWO_NEW" in s, "回到 HUNK_TWO_NEW")
            rx2, ry2 = find_text_cell(screen, "HUNK_TWO_NEW", min_x=40)
            tui.send(sgr_click(rx2, ry2), settle=0.25)
            tui.send(ALT_RIGHT, settle=0.45)
            wait_for(
                tui,
                lambda s: "HUNK_TWO_OLD" in s and "HUNK_TWO_NEW" not in s,
                "右栏内联编辑态按 Alt+Right 应执行左覆写右",
            )
            assert "HUNK_TWO_OLD" in demo.read_text() and "HUNK_TWO_NEW" not in demo.read_text(), (
                "Alt+Right 应将磁盘上的第二处 hunk 还原为 HUNK_TWO_OLD"
            )

            tui.send(CTRL_Q, settle=0.15)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    # 两文件 Diff 右栏内联编辑态下按 Alt+Left（右覆写左 else 分支）
    with tempfile.TemporaryDirectory(prefix="croft-bug2-twofile-") as ws_str:
        ws = Path(ws_str)
        left_f = ws / "left.txt"
        right_f = ws / "right.txt"
        left_f.write_text("LEFT_ONLY_VAL\nkeep\n")
        right_f.write_text("RIGHT_WIN_VAL\nkeep\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=left_f,
            zen=False,
            cols=130,
            rows=20,
            config={"vim_mode": False},
        )
        try:
            wait_for(tui, lambda s: "LEFT_ONLY_VAL" in s and "EXPLORER" in s, "两文件工作区就绪")
            # 在 Explorer 中右键 left.txt -> Select for Compare，再右键 right.txt -> Compare with Selected
            screen = tui.screen_text()
            lx, ly = find_text_cell(screen, "left.txt", max_x=32)
            tui.send(f"\x1b[<2;{lx};{ly}M\x1b[<2;{lx};{ly}m".encode(), settle=0.25)
            menu1 = wait_for(tui, lambda s: "Select for Compare" in s, "Explorer 右键菜单 Select for Compare")
            sx, sy = find_text_cell(menu1, "Select for Compare")
            tui.send(sgr_click(sx, sy), settle=0.25)
            screen2 = wait_for(tui, lambda s: "Select for Compare" not in s, "菜单关闭")
            rx_e, ry_e = find_text_cell(screen2, "right.txt", max_x=32)
            tui.send(f"\x1b[<2;{rx_e};{ry_e}M\x1b[<2;{rx_e};{ry_e}m".encode(), settle=0.25)
            menu2 = wait_for(tui, lambda s: "Compare with Selected" in s, "Explorer 右键菜单 Compare with Selected")
            cx, cy = find_text_cell(menu2, "Compare with Selected")
            tui.send(sgr_click(cx, cy), settle=0.45)
            screen = wait_for(
                tui,
                lambda s: "LEFT_ONLY_VAL" in s and "RIGHT_WIN_VAL" in s,
                "打开两文件并排 Diff",
            )
            # 点击右栏 RIGHT_WIN_VAL 进入右栏内联编辑态，然后直接按 Alt+Left（右覆写左）
            rx, ry = find_text_cell(screen, "RIGHT_WIN_VAL", min_x=40)
            tui.send(sgr_click(rx, ry), settle=0.25)
            tui.send(ALT_LEFT, settle=0.45)
            wait_for(
                tui,
                lambda s: "LEFT_ONLY_VAL" not in s and "RIGHT_WIN_VAL" in s,
                "两文件 Diff 右栏编辑态按 Alt+Left 应执行右覆写左",
            )
            assert "RIGHT_WIN_VAL" in left_f.read_text(), "Alt+Left 应将右栏内容写回 left.txt"
            tui.send(CTRL_Q, settle=0.15)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Bug 2 (non-Vim diff right-edit Alt+Down / Alt+Up / Alt+Right / Alt+Left): ok")


def exercise_vim_diff_visual_toggle_clears_selection(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-bug3-diff-vim-") as ws_str:
        ws = Path(ws_str)
        demo = make_two_hunk_repo(ws)
        before_text = demo.read_text()
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            zen=False,
            cols=130,
            rows=24,
            config={"vim_mode": True},
        )
        try:
            wait_for(tui, lambda s: "NORMAL" in s and "EXPLORER" in s, "Vim 工作区就绪")
            open_working_diff(tui)
            # 在 Diff 右栏进入 Visual 模式选定几个字符
            tui.send(b"vll", settle=0.30)
            screen = wait_for(tui, lambda s: "VISUAL" in s.splitlines()[-1], "Diff 右栏进入 Vim VISUAL 模式")

            # 点击状态栏 VISUAL 胶囊关闭 Vim 模式
            status_y = len(screen.splitlines()) - 1
            vx = screen.splitlines()[status_y].find("VISUAL")
            assert vx >= 0
            tui.send(sgr_click(vx + 1, status_y + 1), settle=0.30)
            wait_for(
                tui,
                lambda s: "VIM" in s.splitlines()[-1] and "VISUAL" not in s.splitlines()[-1],
                "点击状态栏胶囊关闭 Vim",
            )

            # 此时按普通字母 Q 不得意外进入右栏内联编辑改写文件
            tui.send(b"Q", settle=0.30)
            assert "QHUNK" not in tui.screen_text() and "HUNK_ONE_NEWQ" not in tui.screen_text(), (
                f"关闭 Vim 后残留选区意外把 Q 插入了右栏:\n{tui.screen_text()}"
            )
            assert demo.read_text() == before_text, "磁盘文件不应被意外修改"

            # 反向 OFF->ON：非 Vim 下点击右栏建立内联编辑选区，再点击状态栏 VIM 胶囊开启 Vim，
            # 确认选区被清理、状态栏显示 NORMAL（未带入 VISUAL），且按 j 正常导航不修改文件。
            screen = tui.screen_text()
            rx, ry = find_text_cell(screen, "HUNK_ONE_NEW", min_x=40)
            tui.send(sgr_click(rx, ry), settle=0.25)
            status_y = len(screen.splitlines()) - 1
            vx2 = screen.splitlines()[status_y].find("VIM")
            assert vx2 >= 0
            tui.send(sgr_click(vx2 + 1, status_y + 1), settle=0.30)
            wait_for(
                tui,
                lambda s: "NORMAL" in s.splitlines()[-1] and "VISUAL" not in s.splitlines()[-1],
                "非 Vim 右栏选区点击 VIM 胶囊开启 Vim 应进入干净 NORMAL 态",
            )
            tui.send(b"jj", settle=0.25)
            assert demo.read_text() == before_text, "开启 Vim 后按 j 不应改写文件"

            tui.send(CTRL_Q, settle=0.15)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Bug 3 (toggle Vim ON->OFF & OFF->ON in Diff clears diff selection): ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Diff right-edit Alt chords & Vim toggle selection clear Real PTY test...")
    exercise_non_vim_right_edit_alt_hunk_keys(croft_bin)
    exercise_vim_diff_visual_toggle_clears_selection(croft_bin)
    print("DIFF EDIT ALT & VIM TOGGLE REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
