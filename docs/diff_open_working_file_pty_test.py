#!/usr/bin/env python3
"""diffview 标题栏“在 working tree 打开文件”图标（↗）的真实 PTY 测试。

验证真实用户路径：

* diffview 标题栏（工作区 diff、工作区删除视图、历史详情单文件 diff）显示 `↗`
  打开文件图标；hover 显示 `Open file in working tree`；
* 点击后 working tree 中存在文件时，直接打开该文件为可编辑标签（右侧优先，
  右侧不存在时打开左侧）；已有的 diff 标签保留；
* 左右 working 路径不同（重命名）时：右侧新路径存在就打开右侧，右侧缺失而
  左侧旧路径存在就打开左侧；
* working tree 中没有对应文件和父目录时，弹出确认弹窗提示缺失并询问是否创建；
  `N` / `Esc` 取消而不触碰磁盘；`Y` / Enter 确认后递归创建缺失父目录与 0 字节
  文件并打开它。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/diff_open_working_file_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_detail_pty_test as cd  # noqa: E402

OPEN_ICON = "\u2197"  # ↗
HOVER_DELAY = 1.0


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


def make_repo(ws: Path) -> dict[str, str]:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    (ws / "src").mkdir()
    app = ws / "src/app.txt"
    old = ws / "old.txt"
    gone = ws / "gone/deep/removed.txt"
    deleted = ws / "keep/deep/deleted_in_work.txt"
    app.write_text("one\ntwo\n")
    old.write_text("old body\nline2\n")
    gone.parent.mkdir(parents=True)
    deleted.parent.mkdir(parents=True)
    gone.write_text("removed line\n")
    deleted.write_text("keep me\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "first commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    # 第二提交：修改 src/app.txt、新增 nested/dir/deepadd.txt、重命名 old.txt，
    # 删除 gone/deep/removed.txt。
    app.write_text("one\nTWO\n")
    deep = ws / "nested/dir/deepadd.txt"
    deep.parent.mkdir(parents=True)
    deep.write_text("from commit\nline2\n")
    git(ws, "mv", "old.txt", "renamed.txt")
    gone.unlink()
    git(ws, "add", "-A")
    git(ws, "commit", "-m", "second commit")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区状态：
    # * src/app.txt 继续修改（存在，用来验证直接打开 working 文件）；
    # * nested 整个目录删除（working 中缺失，验证递归创建）；
    # * renamed.txt 存在、old.txt 不存在（先验证右侧存在打开右侧）；
    # * keep 整个目录删除（工作区删除视图，working 中缺失，验证弹窗与递归创建）。
    app.write_text("one\nTWO\nworking\n")
    (ws / "renamed.txt").write_text("renamed body\nline2\n")
    shutil.rmtree(ws / "nested")
    shutil.rmtree(ws / "keep")
    return {
        "app": str(app),
        "old": str(old),
        "renamed": str(ws / "renamed.txt"),
        "deep": str(deep),
        "deleted": str(deleted),
        "s1": s1,
        "s2": s2,
    }


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def open_icon_cell(tui: vt.RealCroftPty) -> tuple[int, int]:
    """返回屏幕（1 起始）上 diff 标题栏 `↗` 图标所在的 (列, 行)。"""
    for y, row in enumerate(tui.grid):
        for x, cell in enumerate(row):
            if cell == OPEN_ICON:
                return x + 1, y + 1
    raise AssertionError("屏幕上找不到 diff 标题栏的 ↗ 图标：\n" + tui.screen_text())


def click_cell(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.45) -> None:
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=settle)


def click_open_icon(tui: vt.RealCroftPty) -> None:
    col1, row1 = open_icon_cell(tui)
    click_cell(tui, col1, row1)


def hover_open_icon(tui: vt.RealCroftPty) -> None:
    col1, row1 = open_icon_cell(tui)
    tui.send(f"\x1b[<35;{col1};{row1}M", settle=0.05)
    time.sleep(HOVER_DELAY)
    tui.pump(0.15)


def wait_diff_open(
    tui: vt.RealCroftPty,
    header_needle: str,
    what: str,
    right_needle: str | None = None,
) -> str:
    def matched(screen: str) -> bool:
        lines = screen.splitlines()
        if len(lines) < 3:
            return False
        header = lines[2]
        if right_needle is None:
            return header_needle in header
        if "\u2194" not in header:
            return False
        left, right = header.split("\u2194", 1)
        return header_needle in left and right_needle in right

    return wait_for(tui, matched, what)


def wait_plain_editor(tui: vt.RealCroftPty, status: str, what: str) -> str:
    """等待普通文件标签打开：状态栏出现 `status`，且第 3 行不再是 diff 标题。"""
    return wait_for(
        tui,
        lambda s: status in s and "\u2194" not in s.splitlines()[2],
        what,
    )


def assert_modal_visible(tui: vt.RealCroftPty, path: str) -> None:
    screen = wait_for(
        tui,
        lambda s: "FILE NOT IN WORKING TREE" in s
        and "No such file or directory in the working tree:" in s
        and "Create the missing directories and an empty file?" in s
        and "[Y]es, create" in s,
        "创建缺失文件的确认弹窗",
    )
    assert path in screen, f"弹窗应显示缺失路径 {path!r}：\n{screen}"


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("diffview 标题栏打开 working tree 文件图标真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-diff-open-working-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        app = Path(info["app"])
        old = Path(info["old"])
        renamed = Path(info["renamed"])
        deep = Path(info["deep"])
        deleted = Path(info["deleted"])
        s2 = info["s2"]
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=app,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("app.txt", timeout=5.0)
            tui.send(cd.CTRL_SHIFT_S, settle=0.6)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            tui.wait_contains("second commit", timeout=8.0)
            tui.pump(0.4)

            # ------------------------------------------------------------------
            # 1. 工作区 diff：标题栏显示 ↗，hover 提示打开 working 文件，
            #    点击后直接打开存在的 working 文件为普通编辑标签。
            # ------------------------------------------------------------------
            cd.click_sidebar_needle(tui, "app.txt", after_text="CHANGES")
            wait_diff_open(
                tui,
                "app.txt (HEAD)",
                "打开工作区 app.txt diff",
                right_needle="app.txt",
            )
            tui.pump(0.25)
            header = tui.screen_text().splitlines()[2]
            assert OPEN_ICON in header, "工作区 diff 标题栏应显示 ↗ 打开文件图标：\n" + header
            hover_open_icon(tui)
            wait_for(
                tui,
                lambda s: "Open file in working tree" in s,
                "↗ hover 显示 Open file in working tree",
            )
            click_open_icon(tui)
            screen = wait_plain_editor(tui, "Opened src/app.txt", "点击 ↗ 打开 working app.txt")
            assert "working" in screen, "打开的 app.txt 应显示 working 中的内容：\n" + screen
            tab_bar = cd.tab_bar(tui)
            assert "app.txt (HEAD)" in tab_bar and "\u2194" in tab_bar, (
                "打开 working 文件后 diff 标签应保留：\n" + tab_bar
            )

            # ------------------------------------------------------------------
            # 2. 工作区删除视图：working 中文件和父目录都不存在 → 点击 ↗ 弹窗；
            #    Esc 取消不创建；再次点击后 Y 确认 → 递归创建目录与 0 字节文件并打开。
            # ------------------------------------------------------------------
            cd.click_sidebar_needle(tui, "deleted_in_work.txt", after_text="CHANGES")
            wait_diff_open(tui, "deleted (HEAD \u2192 /dev/null)", "打开工作区删除视图")
            tui.pump(0.25)
            assert OPEN_ICON in tui.screen_text().splitlines()[2], (
                "删除视图标题栏应显示 ↗ 打开文件图标：\n" + tui.screen_text()
            )
            assert not deleted.exists() and not deleted.parent.exists()
            click_open_icon(tui)
            assert_modal_visible(tui, "keep/deep/deleted_in_work.txt")
            tui.send(b"\x1b", settle=0.35)
            wait_for(
                tui,
                lambda s: "Not created: keep/deep/deleted_in_work.txt" in s
                and "FILE NOT IN WORKING TREE" not in s,
                "Esc 取消创建缺失文件",
            )
            assert not deleted.exists() and not deleted.parent.exists(), (
                "取消创建不得触碰磁盘"
            )
            click_open_icon(tui)
            assert_modal_visible(tui, "keep/deep/deleted_in_work.txt")
            tui.send(b"y", settle=0.55)
            wait_plain_editor(
                tui, "Created keep/deep/deleted_in_work.txt", "Y 确认创建并打开删除文件"
            )
            assert deleted.is_file(), "确认后应创建 0 字节的 working 文件"
            assert deleted.stat().st_size == 0, "新建文件应为 0 字节"
            assert deleted.parent.is_dir(), "缺失父目录应递归创建"

            # ------------------------------------------------------------------
            # 3. 历史详情普通修改 diff：点击 ↗ 直接打开 working 中存在的文件。
            # ------------------------------------------------------------------
            cd.click_graph_commit(tui, "second commit")
            cd.wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                f"进入第二提交详情（{s2}）",
            )
            cd.click_detail_change(tui, "app.txt")
            wait_diff_open(tui, f"app.txt @ {s2}", "打开详情 app.txt diff")
            tui.pump(0.25)
            assert OPEN_ICON in tui.screen_text().splitlines()[2], (
                "历史详情单文件 diff 标题栏应显示 ↗：\n" + tui.screen_text()
            )
            click_open_icon(tui)
            screen = wait_plain_editor(tui, "Opened src/app.txt", "详情 diff 点击 ↗ 打开 app.txt")
            assert "working" in screen, "应打开 working 中的 app.txt 内容：\n" + screen

            # ------------------------------------------------------------------
            # 4. 重命名 diff：左右路径不同，先右侧存在打开右侧；再删右侧建左侧，
            #    点击 ↗ 应回退打开左侧存在的 old.txt，不弹创建窗。
            # ------------------------------------------------------------------
            cd.click_detail_change(tui, "renamed.txt")
            wait_diff_open(tui, f"renamed.txt @ {s2}", "打开重命名 renamed.txt diff")
            tui.pump(0.25)
            assert renamed.exists() and not old.exists()
            click_open_icon(tui)
            screen = wait_plain_editor(
                tui, "Opened renamed.txt", "重命名 diff 点击 ↗ 打开右侧存在的 renamed.txt"
            )
            assert "renamed body" in screen, "应打开右侧 working 文件内容：\n" + screen
            assert "FILE NOT IN WORKING TREE" not in screen, "右侧存在时不应弹创建窗"

            # 回到 diff，把工作区改成仅左侧 old.txt 存在。
            cd.click_detail_change(tui, "renamed.txt")
            wait_diff_open(tui, f"renamed.txt @ {s2}", "回到重命名 diff")
            tui.pump(0.2)
            renamed.unlink()
            old.write_text("old in working\n")
            tui.pump(0.4)
            click_open_icon(tui)
            screen = wait_plain_editor(
                tui, "Opened old.txt", "点击 ↗ 回退打开左侧存在的 old.txt"
            )
            assert "old in working" in screen, "应打开左侧存在的 working 文件：\n" + screen
            assert "FILE NOT IN WORKING TREE" not in screen, "左侧存在时不应弹创建窗"

            # ------------------------------------------------------------------
            # 5. 新增文件 deepadd.txt：working 中左右路径都不存在（父目录也缺失）→
            #    弹窗；N 取消不创建；再次点击 Enter 确认 → 递归创建并打开 0 字节文件。
            # ------------------------------------------------------------------
            cd.click_detail_change(tui, "deepadd.txt")
            wait_diff_open(tui, f"deepadd.txt @ {s2}", "打开新增文件 deepadd.txt diff")
            tui.pump(0.25)
            assert OPEN_ICON in tui.screen_text().splitlines()[2], (
                "新增文件 diff 标题栏应显示 ↗：\n" + tui.screen_text()
            )
            assert not deep.exists() and not deep.parent.exists()
            click_open_icon(tui)
            assert_modal_visible(tui, "nested/dir/deepadd.txt")
            tui.send(b"n", settle=0.35)
            wait_for(
                tui,
                lambda s: "Not created: nested/dir/deepadd.txt" in s
                and "FILE NOT IN WORKING TREE" not in s,
                "N 取消创建 deepadd.txt",
            )
            assert not deep.exists() and not deep.parent.exists(), "N 取消不得创建目录或文件"
            click_open_icon(tui)
            assert_modal_visible(tui, "nested/dir/deepadd.txt")
            tui.send(b"\r", settle=0.55)
            wait_plain_editor(
                tui, "Created nested/dir/deepadd.txt", "Enter 确认创建并打开 deepadd.txt"
            )
            assert deep.is_file(), "确认后应创建 deepadd.txt"
            assert deep.stat().st_size == 0, "新建 deepadd.txt 应为 0 字节"
            assert deep.parent.is_dir(), "缺失的 nested/dir 父目录应递归创建"

            print("diffview 标题栏打开 working tree 文件图标真实 PTY 测试通过")
        finally:
            tui.quit_and_wait()


if __name__ == "__main__":
    run()
