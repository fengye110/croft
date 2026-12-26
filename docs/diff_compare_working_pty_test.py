#!/usr/bin/env python3
"""diffview 标题栏“左侧/右侧文件与 working 目录比较”图标的真实 PTY 测试。

验证真实用户路径：

* 在 Source Control 历史详情打开单文件 diff 后，标题栏出现 `◧`（左侧文件与
  working 同路径文件比较）与 `◨`（右侧文件与 working 同路径文件比较）两个图标；
* 点击 `◧` 打开 `左版本 ↔ working` 的 diffview，点击 `◨` 打开 `右版本 ↔
  working` 的 diffview；
* 普通修改文件分别比较父版本/提交版本与 working 当前内容；
* 左侧/右侧版本不存在时按 0 字节打开（新增提交的父版本、删除提交的本版本）；
* working 文件不存在时递归创建父目录并创建 0 字节文件，diffview 仍正常打开；
* 新建的 working 文件可以通过 diff 的 `→` hunk 按钮写入，并支持 `u` / `Ctrl+U`
  撤销与重做。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/diff_compare_working_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_detail_pty_test as cd  # noqa: E402

LEFT_ICON = "\u25e7"  # ◧
RIGHT_ICON = "\u25e8"  # ◨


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
    gone = ws / "gone/deep/removed.txt"
    gone.parent.mkdir(parents=True)
    app.write_text("one\ntwo\n")
    gone.write_text("removed line\n")
    git(ws, "add", ".")
    git(ws, "commit", "-m", "first commit")
    s1 = git(ws, "log", "-1", "--format=%h").strip()

    # 第二提交：改 src/app.txt、新增 nested/dir/deepadd.txt 与 added2/leaf.txt、
    # 删除 gone/deep/removed.txt。
    app.write_text("one\nTWO\n")
    deep = ws / "nested/dir/deepadd.txt"
    deep.parent.mkdir(parents=True)
    deep.write_text("from commit\nline2\n")
    leaf = ws / "added2/leaf.txt"
    leaf.parent.mkdir(parents=True)
    leaf.write_text("commit leaf\n")
    gone.unlink()
    git(ws, "add", "-A")
    git(ws, "commit", "-m", "second commit")
    s2 = git(ws, "log", "-1", "--format=%h").strip()

    # 工作区状态：
    # * src/app.txt 继续修改，验证“提交版本 vs working”只显示工作区新增行；
    # * deleted 文件在 working 中重新出现，用来验证右侧版本不存在（0 字节）；
    # * added2/leaf.txt 在 working 中被改成不同内容，用来验证左侧版本不存在；
    # * nested 整个目录删除，用来验证 working 文件不存在时递归建目录并写 0 字节。
    app.write_text("one\nTWO\nworking\n")
    gone.write_text("reborn line\n")
    leaf.write_text("working leaf\n")
    shutil.rmtree(ws / "nested")
    return {
        "app": str(app),
        "gone": str(gone),
        "deep": str(deep),
        "leaf": str(leaf),
        "s1": s1,
        "s2": s2,
    }


def symbol_cell(tui: vt.RealCroftPty, symbol: str, after_y: int = 0) -> tuple[int, int]:
    """返回屏幕上（1 起始）指定符号所在的 (列, 行)，从 after_y 行之后找。"""
    lines = tui.screen_text().splitlines()
    for y in range(after_y, len(lines)):
        i = lines[y].find(symbol)
        if i >= 0:
            return i + 1, y + 1
    raise AssertionError(f"屏幕第 {after_y} 行之后找不到 {symbol!r}：\n" + "\n".join(lines))


def click_cell(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.45) -> None:
    tui.send(
        f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m",
        settle=settle,
    )


def click_icon(tui: vt.RealCroftPty, icon: str) -> None:
    col1, row1 = symbol_cell(tui, icon)
    click_cell(tui, col1, row1)


def editor_text(tui: vt.RealCroftPty) -> str:
    """编辑器区域（侧栏右侧）的屏幕文本。"""
    lines = tui.screen_text().splitlines()
    left, right = cd.sidebar_geometry(lines)
    return "\n".join(line[right + 1 :] for line in lines)


def is_working_compare_header(screen: str, left: str, right: str) -> bool:
    """活动 diff 标题栏左右分别为 `left` 与 `right`，且右侧没有 `@ 版本`。"""
    lines = screen.splitlines()
    if len(lines) < 3:
        return False
    parts = lines[2].split("\u2194", 1)
    return (
        len(parts) == 2
        and left in parts[0]
        and right in parts[1]
        and " @ " not in parts[1]
    )


def click_first_seam_revert(tui: vt.RealCroftPty) -> None:
    """点击 diff 主体第一处缝隙 `→`（左 hunk 写回右侧 working 文件）。"""
    lines = tui.screen_text().splitlines()
    _, right = cd.sidebar_geometry(lines)
    icon_row = next(
        (y for y, line in enumerate(lines) if LEFT_ICON in line),
        None,
    )
    assert icon_row is not None, "找不到 diff 标题栏：\n" + "\n".join(lines)
    for y in range(icon_row + 1, len(lines)):
        i = lines[y].find("\u2192", right + 1)
        if i >= 0:
            click_cell(tui, i + 1, y + 1, settle=0.6)
            return
    raise AssertionError("找不到 diff 主体的 → 按钮：\n" + "\n".join(lines))


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("diffview 左右文件与 working 比较真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-diff-working-pty-") as ws_str:
        ws = Path(ws_str)
        info = make_repo(ws)
        s1 = info["s1"]
        s2 = info["s2"]
        app = Path(info["app"])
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
            # 0. Source Control 工作区 diff（HEAD ↔ working）：标题栏同样有
            #    ◧ ◨；新打开的 working 比较视图按当前两栏推导图标来源。
            # ------------------------------------------------------------------
            cd.click_sidebar_needle(tui, "app.txt", after_text="CHANGES")
            cd.wait_for(
                tui,
                lambda s: "app.txt (HEAD) ↔ app.txt" in s,
                "打开 Source Control 工作区 diff",
            )
            tui.pump(0.25)
            header_rows = [
                line for line in tui.screen_text().splitlines() if LEFT_ICON in line
            ]
            assert header_rows, "工作区 diff 标题栏应显示 ◧ / ◨：\n" + tui.screen_text()
            assert RIGHT_ICON in header_rows[0], (
                "工作区 diff 标题栏应显示 ◨：\n" + tui.screen_text()
            )
            click_icon(tui, LEFT_ICON)
            cd.wait_for(
                tui,
                lambda s: s.splitlines()[0].count("app.txt (HEAD) ↔ app.txt") >= 2,
                "点击 ◧ 打开第二个 HEAD ↔ working 比较标签",
            )
            assert RIGHT_ICON in tui.screen_text().splitlines()[2], (
                "新比较视图标题栏应保留 ◨：\n" + tui.screen_text()
            )
            # 在新视图点 ◧：比较当前左栏（HEAD 快照）与 working，复用当前标签，
            # 不新增标签也不跳回其他版本。
            click_icon(tui, LEFT_ICON)
            tui.pump(0.5)
            assert tui.screen_text().splitlines()[0].count(
                "app.txt (HEAD) ↔ app.txt"
            ) == 2, (
                "当前左栏 ↔ working 应复用现有标签：\n" + tui.screen_text()
            )
            # 在新视图点 ◨：比较当前右栏（working 文件）与 working 自身。
            click_icon(tui, RIGHT_ICON)
            cd.wait_for(
                tui,
                lambda s: "app.txt ↔ app.txt" in s,
                "在新视图点击 ◨ 打开 working ↔ working 比较",
            )
            tui.pump(0.4)
            editor = editor_text(tui)
            assert "working" in editor and "two" not in editor.split("Alt")[0], (
                "working ↔ working 比较应显示填充内容的两栏且不再含父版本 two：\n" + editor
            )
            assert RIGHT_ICON in tui.screen_text().splitlines()[2], (
                "working ↔ working 比较视图标题栏仍应显示图标：\n" + tui.screen_text()
            )

            # 进入第二提交详情。
            cd.click_graph_commit(tui, "second commit")
            cd.wait_for(
                tui,
                lambda s: f"Showing commit {s2}" in s,
                f"进入第二提交详情（{s2}）",
            )

            # ------------------------------------------------------------------
            # 1. 普通修改文件：左侧图标 = 父版本 vs working；右侧图标 = 提交版本 vs working
            # ------------------------------------------------------------------
            cd.click_detail_change(tui, "app.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing src/app.txt @ {s2}" in s,
                "打开 src/app.txt 只读 diff",
            )
            tui.pump(0.25)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"app.txt @ {s1}" in diff_header and f"app.txt @ {s2}" in diff_header
            ), (
                "src/app.txt 的提交 diff 标题应显示文件名与父/当前提交真实短 hash：\n"
                + diff_header
            )
            assert "src/app.txt" not in diff_header, (
                "深层路径不应挤占标题栏导致 commit 号被截断：\n" + diff_header
            )
            # 两个图标真实渲染在标题栏。
            screen = tui.screen_text()
            assert LEFT_ICON in screen and RIGHT_ICON in screen, (
                "diffview 标题栏应显示 ◧ / ◨ 两个比较图标：\n" + screen
            )
            assert LEFT_ICON in tui.screen_text().splitlines()[2], (
                "◧ 应画在 diff 标题栏行：\n" + tui.screen_text()
            )

            # 先在原提交 diff 点 ◨ 进入 提交版本 ↔ working，再点 ◧ 验证它比较的
            # 是当前左栏快照（提交版本），而不是原 diff 的父版本。
            click_icon(tui, RIGHT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"app.txt @ {s2}", "app.txt"),
                "点击 ◨ 打开提交版本 ↔ working diff",
            )
            editor = editor_text(tui)
            assert "working" in editor and "TWO" in editor, (
                "右侧对比应显示提交版本 TWO 与 working 新增行：\n" + editor
            )
            assert "two" not in editor.split("Alt")[0], (
                "提交版本与 working 都含 TWO，不应再出现父版本的 two：\n" + editor
            )
            assert RIGHT_ICON in tui.screen_text().splitlines()[2], (
                "提交版本 ↔ working 视图标题栏应保留 ◧ ◨：\n" + tui.screen_text()
            )
            click_icon(tui, LEFT_ICON)
            tui.pump(0.6)
            screen = tui.screen_text()
            diff_header = screen.splitlines()[2]
            assert f"app.txt @ {s1}" not in diff_header and f"app.txt @ {s2}^1" not in diff_header, (
                "commit ↔ working 视图点 ◧ 不得跳到原 diff 的父版本：\n" + screen
            )
            assert f"app.txt @ {s2}" in diff_header, (
                "commit ↔ working 视图标题栏左侧应保持当前左栏提交版本：\n" + screen
            )
            assert (
                screen.splitlines()[0].count(f"app.txt @ {s2} ↔ app.txt") == 1
            ), "当前左栏 ↔ working 应复用现有标签：\n" + screen
            editor = editor_text(tui)
            assert "working" in editor and "TWO" in editor, (
                "commit ↔ working 视图点 ◧ 后仍应显示当前左栏提交版本：\n" + editor
            )
            assert "two" not in editor.split("Alt")[0], (
                "点 ◧ 后不应出现父版本内容 two：\n" + editor
            )

            # 回到原提交 diff 点 ◧ 打开父版本 ↔ working。
            cd.click_detail_change(tui, "app.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing src/app.txt @ {s2}" in s,
                "重新选择原提交 diff",
            )
            tui.pump(0.2)
            click_icon(tui, LEFT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"app.txt @ {s1}", "app.txt"),
                "点击 ◧ 打开父版本 ↔ working diff",
            )
            editor = editor_text(tui)
            assert "two" in editor and "TWO" in editor and "working" in editor, (
                "左侧应显示父版本 two，右侧显示 working 的 TWO/working：\n" + editor
            )
            # 父版本视图标题栏继续显示两个图标；点击 ◨ 比较当前右栏（working）
            # 与 working 自身，而不是原 diff 右侧的提交版本。
            assert RIGHT_ICON in tui.screen_text().splitlines()[2], (
                "父版本 ↔ working 视图标题栏应保留 ◧ ◨：\n" + tui.screen_text()
            )
            click_icon(tui, RIGHT_ICON)
            tui.pump(0.6)
            editor = editor_text(tui)
            assert "working" in editor and "two" not in editor.split("Alt")[0], (
                "父版本 ↔ working 视图点 ◨ 应比较当前右栏 working 自身：\n" + editor
            )

            # 回到原提交 diff 再点右侧图标（复用已打开的提交版本 ↔ working）。
            cd.click_detail_change(tui, "app.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing src/app.txt @ {s2}" in s,
                "重新选择原提交 diff（右图标验证）",
            )
            tui.pump(0.2)
            click_icon(tui, RIGHT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"app.txt @ {s2}", "app.txt"),
                "点击 ◨ 打开提交版本 ↔ working diff",
            )
            tui.pump(0.3)
            editor = editor_text(tui)
            assert "working" in editor and "TWO" in editor, (
                "右侧对比应显示提交版本 TWO 与 working 新增行：\n" + editor
            )
            assert "two" not in editor.split("Alt")[0], (
                "提交版本与 working 都含 TWO，不应再出现父版本的 two：\n" + editor
            )

            # ------------------------------------------------------------------
            # 2. 新增文件：左侧版本不存在（0 字节）+ working 文件不存在（递归建目录、0 字节）。
            # ------------------------------------------------------------------
            deep = Path(info["deep"])
            assert not deep.exists(), "测试前置：nested/dir/deepadd.txt 不应存在"
            cd.click_detail_change(tui, "deepadd.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing nested/dir/deepadd.txt @ {s2}" in s,
                "打开新增文件 deepadd.txt 的提交 diff",
            )
            tui.pump(0.25)
            diff_header = tui.screen_text().splitlines()[2]
            assert (
                f"deepadd.txt @ {s1}" in diff_header
                and f"deepadd.txt @ {s2}" in diff_header
            ), (
                "深层新增路径的提交 diff 标题应显示文件名与提交短 hash：\n"
                + diff_header
            )
            assert "nested/dir" not in diff_header, (
                "深层路径不应挤占标题栏导致 commit 号被截断：\n" + diff_header
            )
            click_icon(tui, LEFT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"deepadd.txt @ {s1}", "deepadd.txt"),
                "点击 ◧ 打开缺失左版本 ↔ 缺失 working 文件",
            )
            assert deep.exists() and deep.is_file(), (
                "working 中不存在的文件应被创建：\n" + str(deep)
            )
            assert deep.stat().st_size == 0, (
                "新建 working 文件应为 0 字节，实际大小 "
                f"{deep.stat().st_size}"
            )
            assert deep.parent.is_dir(), "缺失的父目录应被递归创建"

            # 回到原 diff 点击右侧图标：左=提交中的新增内容，右=刚创建的 0 字节 working。
            cd.click_detail_change(tui, "deepadd.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing nested/dir/deepadd.txt @ {s2}" in s,
                "重新选择新增文件提交 diff",
            )
            tui.pump(0.2)
            click_icon(tui, RIGHT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"deepadd.txt @ {s2}", "deepadd.txt"),
                "点击 ◨ 打开提交新增内容 ↔ 0 字节 working",
            )
            editor = editor_text(tui)
            assert "from commit" in editor and "line2" in editor, (
                "左侧应显示提交中的新增内容：\n" + editor
            )
            assert "\u2192" in editor, (
                "working 文件为 0 字节且与左侧有差异时，应出现 → 写回按钮：\n" + editor
            )

            # 真实点击缝隙 →，把左侧 hunk 写回刚创建的 0 字节 working 文件。
            click_first_seam_revert(tui)
            cd.wait_for(
                tui,
                lambda s: "Reverted hunk in deepadd.txt" in s,
                "点击 → 把左 hunk 写入新建的 working 文件",
            )
            assert deep.read_text() == "from commit\nline2\n", (
                "写回后 working 新文件应包含左 hunk 内容，实际：\n"
                + deep.read_text()
            )

            # u / Ctrl+U 撤销、重做该写回。
            tui.send(b"u", settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "Undid: revert hunk in deepadd.txt" in s,
                "u 撤销写回",
            )
            assert deep.read_text() == "", "撤销后 working 文件应回到 0 字节内容"
            tui.send(b"\x15", settle=0.5)
            cd.wait_for(
                tui,
                lambda s: "Redid: revert hunk in deepadd.txt" in s,
                "Ctrl+U 重做写回",
            )
            assert deep.read_text() == "from commit\nline2\n", (
                "重做后应恢复 hunk 内容，实际：\n" + deep.read_text()
            )

            # 现在 working 已有内容；再点原提交 diff 的 ◧，左版本缺失仍应按 0 字节打开，
            # 右侧显示 working 的现有内容。
            cd.click_detail_change(tui, "deepadd.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing nested/dir/deepadd.txt @ {s2}" in s,
                "再次选择新增文件提交 diff",
            )
            tui.pump(0.2)
            click_icon(tui, LEFT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"deepadd.txt @ {s1}", "deepadd.txt"),
                "左版本不存在且 working 有内容时打开对比",
            )
            editor = editor_text(tui)
            assert "from commit" in editor and "line2" in editor, (
                "左版本按 0 字节时应把 working 内容全部显示为新增：\n" + editor
            )

            # ------------------------------------------------------------------
            # 3. 删除文件：右侧版本不存在（0 字节），working 中重新出现的同路径文件参与对比。
            # ------------------------------------------------------------------
            cd.click_detail_change(tui, "removed.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing gone/deep/removed.txt @ {s2}" in s,
                "打开删除文件 removed.txt 的提交 diff",
            )
            tui.pump(0.25)
            click_icon(tui, RIGHT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"removed.txt @ {s2}", "removed.txt"),
                "点击 ◨ 打开缺失右版本 ↔ working",
            )
            editor = editor_text(tui)
            assert "reborn line" in editor, (
                "右侧版本不存在（0 字节）时应显示 working 中的 reborn line：\n" + editor
            )

            # ------------------------------------------------------------------
            # 4. 工作区中已存在的文件（左版本不存在）：added2/leaf.txt
            # ------------------------------------------------------------------
            cd.click_detail_change(tui, "leaf.txt")
            cd.wait_for(
                tui,
                lambda s: f"Showing added2/leaf.txt @ {s2}" in s,
                "打开新增文件 leaf.txt 的提交 diff",
            )
            tui.pump(0.25)
            click_icon(tui, LEFT_ICON)
            cd.wait_for(
                tui,
                lambda s: is_working_compare_header(s, f"leaf.txt @ {s1}", "leaf.txt"),
                "点击 ◧ 打开 leaf.txt 缺失左版本 ↔ working",
            )
            editor = editor_text(tui)
            assert "working leaf" in editor and "commit leaf" not in editor, (
                "左侧 0 字节时只应显示 working 的 working leaf：\n" + editor
            )

            print("diffview 左右文件与 working 比较真实 PTY 测试通过")
        finally:
            tui.quit_and_wait()


if __name__ == "__main__":
    run()
