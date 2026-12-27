#!/usr/bin/env python3
"""F37 COMMITS 提交图无字体图形渲染（Kitty / iTerm2 / Sixel）与性能优化真实 PTY 回归测试。

验证：
1. Kitty 协议（KITTY_WINDOW_ID=1 + cell_pixel=(10, 20)）：
   - 进入 Source Control 展开 COMMITS 后，发出 Kitty 提交图槽位（i=KITTY_ID_COMMIT_GRAPH_BASE）；
   - 点击/方向键切换 COMMITS 选中行（不滚动、不改变图拓扑）时，增量输出不重发该提交图，
     仅重绘文字区高亮；
   - 切离 Source Control（隐藏侧栏）时，发出 Kitty 删除序列清理该提交图槽位。
2. Sixel 协议（DA1 带属性 4 + cell_pixel=(10, 20)）：
   - 展开 COMMITS 后，发出 Sixel DCS 图形序列（`\x1bPq`）绘制提交图，提交主题正常可读。
3. iTerm2 协议（TERM_PROGRAM=iTerm.app + cell_pixel=(10, 20)）：
   - 展开 COMMITS 后，发出 OSC 1337 提交图且提交主题正常可读。

用法：
    cargo build --bin croft
    python3 docs/commit_graph_graphics_pty_test.py
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

KITTY_ID_COMMIT_GRAPH_BASE = 0x00C0F700 + 32 + 512  # 12646688
CTRL_P = b"\x10"
CTRL_B = b"\x02"
CTRL_Q = b"\x11"
ENTER = b"\r"
DOWN = b"\x1b[B"


def wait_for(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {desc}; screen:\n{last}")


def wait_raw(tui: vt.RealCroftPty, pred, desc: str, timeout: float = 8.0) -> bytes:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.05)
        raw = bytes(tui.raw_output)
        if pred(raw):
            return raw
    raise AssertionError(f"timed out waiting for raw output: {desc}")


def make_branch_repo(ws: Path) -> None:
    def git(*args: str) -> None:
        subprocess.run(["git", *args], cwd=ws, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    git("init", "-b", "main")
    git("config", "user.name", "GraphTester")
    git("config", "user.email", "g@example.com")
    (ws / "a.txt").write_text("base\n")
    git("add", ".")
    git("commit", "-m", "base_commit_msg")
    git("checkout", "-b", "feat")
    (ws / "feat.txt").write_text("feat\n")
    git("add", ".")
    git("commit", "-m", "feat_branch_msg")
    git("checkout", "main")
    (ws / "main2.txt").write_text("main2\n")
    git("add", ".")
    git("commit", "-m", "main_second_msg")
    git("merge", "--no-ff", "feat", "-m", "merge_feat_msg")


def open_source_control(tui: vt.RealCroftPty) -> None:
    tui.send(CTRL_P, settle=0.25)
    tui.wait_contains("Search files by name")
    tui.send(">View: Show Source Control", settle=0.35)
    wait_for(tui, lambda s: "Show Source Control" in s, "命令面板显示 Show Source Control")
    tui.send(ENTER, settle=0.45)
    wait_for(
        tui,
        lambda s: "COMMITS" in s and "merge_feat_msg" in s,
        "Source Control 面板显示 COMMITS 提交列表",
        timeout=10.0,
    )


def sgr_click(col: int, row: int) -> bytes:
    return f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m".encode()


def find_text_cell(screen: str, needle: str) -> tuple[int, int]:
    for y, line in enumerate(screen.splitlines()):
        x = line.find(needle)
        if x >= 0:
            return x + 1, y + 1
    raise AssertionError(f"{needle!r} 未找到:\n{screen}")


def exercise_kitty_commit_graph(croft_bin: str, ws: Path) -> None:
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=ws / "a.txt",
        zen=False,
        cols=130,
        rows=34,
        cell_pixel=(10, 20),
        config={"vim_mode": False},
        env_overrides={"KITTY_WINDOW_ID": "1"},
    )
    try:
        wait_for(tui, lambda s: "EXPLORER" in s, "Kitty 工作区就绪")
        open_source_control(tui)
        id_token = f"i={KITTY_ID_COMMIT_GRAPH_BASE}".encode()
        wait_raw(tui, lambda b: id_token in b, "Kitty COMMITS 提交图已传输")
        tui.pump(0.40)

        # 在 Kitty 透明图层下，点击另一条提交切换选中行：拓扑未变，不应重发提交图
        screen = tui.screen_text()
        cx, cy = find_text_cell(screen, "main_second_msg")
        mark = len(tui.raw_output)
        tui.send(sgr_click(cx, cy), settle=0.45)
        wait_for(tui, lambda s: "main2.txt" in s, "点击提交切换详情并刷新选中行")
        tui.pump(0.30)
        delta = bytes(tui.raw_output[mark:])
        upload_sig = f"a=T,f=100,i={KITTY_ID_COMMIT_GRAPH_BASE}".encode()
        assert upload_sig not in delta and f"i={KITTY_ID_COMMIT_GRAPH_BASE},".encode() not in delta, (
            "Kitty 透明提交图点击切换选中提交时不应重传整张 rail PNG"
        )

        # 隐藏侧栏（Ctrl+B）应删除该提交图槽位
        del_mark = len(tui.raw_output)
        tui.send(CTRL_B, settle=0.40)
        wait_for(tui, lambda s: "COMMITS" not in s, "Ctrl+B 隐藏侧栏")
        del_token = f"a=d,d=i,i={KITTY_ID_COMMIT_GRAPH_BASE}".encode()
        wait_raw(tui, lambda b: del_token in b[del_mark:], "隐藏侧栏后发出 Kitty 删除提交图指令")

        tui.send(CTRL_Q, settle=0.10)
        rc = tui.wait_exit(timeout=5.0)
        assert rc == 0, f"croft exited with {rc}"
    finally:
        tui.close()
    print("  Kitty commit graph render / no re-upload on click / delete on hide: ok")


def exercise_sixel_commit_graph(croft_bin: str, ws: Path) -> None:
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=ws / "a.txt",
        zen=False,
        cols=130,
        rows=34,
        cell_pixel=(10, 20),
        da1_reply=b"\x1b[?62;4c",
        config={"vim_mode": False},
    )
    try:
        wait_for(tui, lambda s: "EXPLORER" in s, "Sixel 工作区就绪")
        mark = len(tui.raw_output)
        open_source_control(tui)
        wait_raw(
            tui,
            lambda b: re.search(rb"\x1bP[0-9;]*q", b[mark:]) is not None,
            "Sixel COMMITS 提交图发出 Sixel DCS 帧",
        )
        assert "merge_feat_msg" in tui.screen_text()

        tui.send(CTRL_Q, settle=0.10)
        rc = tui.wait_exit(timeout=5.0)
        assert rc == 0, f"croft exited with {rc}"
    finally:
        tui.close()
    print("  Sixel commit graph RGB444 render: ok")


def exercise_iterm2_commit_graph(croft_bin: str, ws: Path) -> None:
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=ws / "a.txt",
        zen=False,
        cols=130,
        rows=34,
        cell_pixel=(10, 20),
        config={"vim_mode": False},
        env_overrides={"TERM_PROGRAM": "iTerm.app"},
    )
    try:
        wait_for(tui, lambda s: "EXPLORER" in s, "iTerm2 工作区就绪")
        mark = len(tui.raw_output)
        open_source_control(tui)
        wait_raw(tui, lambda b: b"\x1b]1337;File=" in b[mark:], "iTerm2 COMMITS 提交图发出 OSC 1337")
        assert "merge_feat_msg" in tui.screen_text()

        tui.send(CTRL_Q, settle=0.10)
        rc = tui.wait_exit(timeout=5.0)
        assert rc == 0, f"croft exited with {rc}"
    finally:
        tui.close()
    print("  iTerm2 commit graph render: ok")


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("F37 COMMITS graphics rendering (Kitty / Sixel / iTerm2) Real PTY test...")
    with tempfile.TemporaryDirectory(prefix="croft-f37-graph-") as ws_str:
        ws = Path(ws_str)
        make_branch_repo(ws)
        exercise_kitty_commit_graph(croft_bin, ws)
        exercise_sixel_commit_graph(croft_bin, ws)
        exercise_iterm2_commit_graph(croft_bin, ws)
    print("COMMIT GRAPH GRAPHICS REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
