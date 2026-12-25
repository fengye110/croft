#!/usr/bin/env python3
"""diff 视图 next/prev change 跨 CHANGES 文件的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实用户操作路径验证：

1. CHANGES 跨文件导航（工作区仓库）：
   * 打开 Source Control，点击 CHANGES 里的第一个修改文件（alpha.txt）进入
     HEAD↔工作区 diff，初始停在第一个 hunk（底栏 `: 1/2`）；
   * 在当前文件还有后续 hunk 时，Next Change（Alt+↓ / 头部 ↓ 按钮）先文件内
     前进；到当前文件最后一个 hunk 后再触发，跳到 CHANGES 列表中下一个差异
     文件（beta.txt → gamma.txt → 删除文件 gone.txt）并停在它的第一个 hunk
     （`1/2` 或删除视图的 `1/1`）；
   * 在第一个文件第一个 hunk 触发 Previous Change 不动；到达某个文件第一个
     hunk 后再触发，切换到 CHANGES 中上一个差异文件的最后一个 hunk（`2/2`）；
   * 到最后一个差异文件（删除的 gone.txt）再触发 Next Change 不动（不会跳到
     UNTRACKED 里的非差异文件，也不回绕当前文件）；
   * Alt+↑/↓ 覆盖 xterm CSI、Meta 前缀（ESC ESC [A/B）和 kitty CSI-u 三种编码；
   * 真实鼠标点击 diff 头部 ↓ / ↑ 按钮与键盘路径一致；
   * CHANGES 列表当前选中行（显示 `↶ +` 操作区）跟随跨文件导航同步移动。

2. 无定位短 diff（`git diff --staged`，70 行终端下的 14 行短 diff）：
   * 通过 COMMIT 按钮右侧 `▾` 下拉菜单的真实鼠标点击打开 View Staged Changes；
   * 首次 Alt+↓ 先落到首个 hunk、再按一次才前进到 `2/2`（不会因视口中线越过
     最后一个 hunk 而完全不动）；末尾不回绕、开头不回绕；
   * 重新打开（标签被替换为新的无定位 diff）后，首次鼠标点击头部 ↓ 同样先
     落到首个 hunk、再点一次到 `2/2`；无定位首次 Alt+↑ 直接落到最后一个 hunk。

3. 同路径双条目与不可解码删除文件（工作区仓库）：
   * alpha.txt 同时有 staged 与 unstaged 修改（CHANGES 里两条同路径条目），
     另有一个非 UTF-8 的已删除文件 az_deleted.bin 排在 alpha 与 beta 之间；
   * 从 staged alpha 的最后一个 hunk 再 Next：跳过同路径的另一条 alpha、
     跳过打不开的非 UTF-8 删除文件，进入 beta.txt 的第一个 hunk，选中行同步，
     且不残留 git show 错误提示；
   * 从 beta 反向 Previous：跳过该删除文件回到 Changes 里的 alpha 最后一个
     hunk；在 alpha 第一个 hunk 再反向时跳过同路径的 staged 条目，停在原地。

4. 历史详情态（点 COMMITS 中的 commit 后浏览详情 CHANGES 文件）：
   * 点击 DETAIL_COMMIT 进入只读详情，点击 CHANGES 的 mce_a.c 打开
     `mce_a.c @ <短 hash>` 只读 diff；
   * 用真实鼠标点击 diff 头部 ↓ 到 mce_a.c 最后一个 hunk，再点击 ↓ 切到
     详情 CHANGES 的下一个文件 mce_b.c 的第一个 hunk；继续 ↓ 到末尾再点 ↓
     切到 mce_c.c 的 1/2；在 mce_c.c 末尾再点 ↓ 停在原地；
   * 反向 Alt+↑ 从 mce_c.c 回到 mce_b.c 最后一个 hunk，再回到 mce_a.c 最后
     一个 hunk，首文件开头再按停在原地；切换后详情 CHANGES 选中行同步。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/diff_change_cross_file_pty_test.py

可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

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
ALT_DOWN = b"\x1b[1;3B"  # xterm Alt+Down
ALT_UP = b"\x1b[1;3A"  # xterm Alt+Up
ALT_DOWN_META = b"\x1b\x1b[B"  # Meta 前缀 Alt+Down
ALT_UP_META = b"\x1b\x1b[A"  # Meta 前缀 Alt+Up
ALT_DOWN_KITTY = b"\x1b[57420;3u"  # kitty CSI-u Alt+Down
ALT_UP_KITTY = b"\x1b[57419;3u"  # kitty CSI-u Alt+Up

FILES = ("alpha.txt", "beta.txt", "gamma.txt")
DIFF_FILES = (*FILES, "gone.txt")


def git(ws: Path, *args: str) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    return subprocess.run(
        [
            "git",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            *args,
        ],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def make_repo(ws: Path) -> None:
    ws.mkdir()
    git(ws, "init", "-b", "main")
    for name in DIFF_FILES:
        (ws / name).write_text(
            "\n".join(f"{name[:5]} line {i:02}" for i in range(1, 21)) + "\n"
        )
    git(ws, "add", ".")
    git(ws, "commit", "-q", "-m", "BASE")
    # 每个修改文件两个 hunk（第 3 行与第 15 行），中间有足够间隔。
    for name in FILES:
        lines = (ws / name).read_text().splitlines()
        lines[2] = f"{name[:5]} MODIFIED 03"
        lines[14] = f"{name[:5]} MODIFIED 15"
        (ws / name).write_text("\n".join(lines) + "\n")
    # 删除文件：CHANGES 里最后一个差异文件（Deleted 视图，唯一 hunk `1/1`）。
    (ws / "gone.txt").unlink()
    # UNTRACKED 分组里的非差异文件：next/prev 不应切到它。
    (ws / "untracked.txt").write_text("untracked content\n")


def make_staged_repo(ws: Path) -> None:
    """16 行文件 staged 修改两处：git diff --staged 是两 hunk 的短 diff。"""
    ws.mkdir()
    git(ws, "init", "-b", "main")
    (ws / "staged.txt").write_text(
        "\n".join(f"line {i:02}" for i in range(1, 17)) + "\n"
    )
    git(ws, "add", ".")
    git(ws, "commit", "-q", "-m", "BASE")
    lines = (ws / "staged.txt").read_text().splitlines()
    lines[1] = "STAGED 02"
    lines[14] = "STAGED 15"
    (ws / "staged.txt").write_text("\n".join(lines) + "\n")
    git(ws, "add", "staged.txt")


def make_duplicate_repo(ws: Path) -> None:
    """alpha 同路径 staged+unstaged 双条目，az_deleted.bin 为非 UTF-8 删除文件。"""
    ws.mkdir()
    git(ws, "init", "-b", "main")
    for name in ("alpha.txt", "beta.txt"):
        (ws / name).write_text(
            "\n".join(f"{name[:5]} line {i:02}" for i in range(1, 41)) + "\n"
        )
    (ws / "az_deleted.bin").write_bytes(b"\xff\xfe\x00\x01binary\n")
    git(ws, "add", ".")
    git(ws, "commit", "-q", "-m", "BASE")

    # alpha：先 staged 修改 3 处（4 个 hunk：行 2/12/22/32），再 unstaged 改
    # 第 32 行（使 STAGED CHANGES 与 CHANGES 各有一条 alpha.txt 条目）。
    lines = (ws / "alpha.txt").read_text().splitlines()
    lines[1] = "alpha STAGED 02"
    lines[11] = "alpha STAGED 12"
    lines[21] = "alpha STAGED 22"
    (ws / "alpha.txt").write_text("\n".join(lines) + "\n")
    git(ws, "add", "alpha.txt")
    lines = (ws / "alpha.txt").read_text().splitlines()
    lines[31] = "alpha UNSTAGED 32"
    (ws / "alpha.txt").write_text("\n".join(lines) + "\n")

    # beta：两处 unstaged 修改（2 个 hunk）。
    lines = (ws / "beta.txt").read_text().splitlines()
    lines[1] = "beta MODIFIED 02"
    lines[21] = "beta MODIFIED 22"
    (ws / "beta.txt").write_text("\n".join(lines) + "\n")

    # 非 UTF-8 的删除文件：排在 alpha.txt 与 beta.txt 之间（Changes section）。
    (ws / "az_deleted.bin").unlink()


def make_history_repo(ws: Path) -> str:
    """两个提交：DETAIL_COMMIT 改三个文件各两处（每个文件 2 个 hunk）。"""
    ws.mkdir()
    git(ws, "init", "-b", "main")
    names = ("mce_a.c", "mce_b.c", "mce_c.c")
    for name in names:
        (ws / name).write_text(
            "\n".join(f"mce line {i:02}" for i in range(1, 41)) + "\n"
        )
    git(ws, "add", ".")
    git(ws, "commit", "-q", "-m", "BASE_COMMIT")
    for name in names:
        lines = (ws / name).read_text().splitlines()
        lines[1] = f"{name} CHANGED 02"
        lines[21] = f"{name} CHANGED 22"
        (ws / name).write_text("\n".join(lines) + "\n")
    git(ws, "add", ".")
    git(ws, "commit", "-q", "-m", "DETAIL_COMMIT")
    return git(ws, "log", "-1", "--format=%h").strip()


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def click_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def sidebar_geometry(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def hunk_position(screen: str) -> str:
    """diff 底栏右侧行尾的 `: N/M` hunk 位置（含删除视图的 `: 1/1`）。"""
    for line in screen.splitlines():
        m = re.search(r":\s*(\d+)/(\d+)\s*$", line)
        if m:
            return f"{m.group(1)}/{m.group(2)}"
    raise AssertionError("找不到 diff 底栏 hunk 位置：\n" + screen)


def diff_header_line(screen: str) -> str:
    for line in screen.splitlines():
        if "\u21b6 \u21b7" in line:
            return line
    raise AssertionError("找不到 diff 头部行：\n" + screen)


def current_diff_file(screen: str, names: tuple[str, ...] = DIFF_FILES) -> str:
    """当前 diff 头部行里的文件名（多个 diff 标签同时开着也只看顶部头部行）。"""
    header = diff_header_line(screen)
    for name in names:
        if name in header:
            return name
    raise AssertionError(f"当前 diff 头部行找不到 {names}：{header!r}")


def selected_changes_row(
    screen: str, names: tuple[str, ...] = DIFF_FILES
) -> str:
    """列表里当前选中文件行：Changes 条目显示 `↶ +`，staged 条目显示 `−` 操作区。"""
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    for line in lines:
        inner = line[left + 1 : right] if len(line) > right else ""
        if "\u21b6" in inner or "\u2212" in inner:
            for name in names:
                if name in inner:
                    return name
    return ""


def diff_arrow_x(screen: str, arrow: str) -> tuple[int, int]:
    """diff 头部最右的 ↶ ↷ ↑ ↓ 按钮行里 `arrow` 的 (列, 行) 屏幕坐标。"""
    for y, line in enumerate(screen.splitlines()):
        if "\u21b6 \u21b7" not in line:
            continue
        start = line.index("\u21b6 \u21b7")
        idx = line.find(arrow, start)
        if idx >= 0:
            return idx, y
    raise AssertionError(f"找不到 diff 头部的 {arrow!r} 按钮：\n{screen}")


def wait_state(
    tui: vt.RealCroftPty,
    file: str,
    pos: str,
    what: str,
    names: tuple[str, ...] = DIFF_FILES,
) -> str:
    def ok(screen: str) -> bool:
        try:
            return current_diff_file(screen, names) == file and hunk_position(screen) == pos
        except AssertionError:
            return False

    screen = wait_for(tui, ok, what)
    assert selected_changes_row(screen, names) == file, (
        f"{what} 后 CHANGES 选中行应同步到 {file!r}，实际 {selected_changes_row(screen, names)!r}"
    )
    return screen


def step_alt(
    tui: vt.RealCroftPty,
    key: bytes,
    file: str,
    pos: str,
    what: str,
    names: tuple[str, ...] = DIFF_FILES,
) -> None:
    tui.send(key, settle=0.45)
    wait_state(tui, file, pos, what, names)


def wait_staged_pos(tui: vt.RealCroftPty, pos: str, what: str) -> str:
    def ok(screen: str) -> bool:
        try:
            return "git diff --staged" in diff_header_line(screen) and hunk_position(screen) == pos
        except AssertionError:
            return False

    return wait_for(tui, ok, what)


def open_staged_diff_via_commit_menu(tui: vt.RealCroftPty) -> None:
    """通过 ✓ Commit 按钮右侧的 ▾ 打开 Quick actions，再点击 View Staged Changes。"""
    screen = wait_for(
        tui,
        lambda s: "View Staged Changes" not in s and "Commit" in s and "\u25be" in s,
        "COMMIT 按钮行",
    )
    caret = None
    for y, line in enumerate(screen.splitlines()):
        if "Commit" in line and "\u25be" in line:
            caret = (line.index("\u25be"), y)
            break
    assert caret is not None, f"找不到 Commit 下拉 caret：\n{screen}"
    click_cell(tui, caret[0], caret[1], settle=0.6)

    screen = wait_for(tui, lambda s: "View Staged Changes" in s, "Commit Quick actions 菜单")
    target = None
    for y, line in enumerate(screen.splitlines()):
        if "View Staged Changes" in line:
            target = (line.index("View Staged Changes"), y)
            break
    assert target is not None, f"菜单中找不到 View Staged Changes：\n{screen}"
    click_cell(tui, target[0] + 2, target[1], settle=0.8)


def sidebar_rows(screen: str) -> tuple[int, int, list[str]]:
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    rows = [line[left + 1 : right] if len(line) > right else "" for line in lines]
    return left, right, rows


def click_sidebar_row(
    tui: vt.RealCroftPty, needle: str, after: str | None = None, settle: float = 0.5
) -> None:
    left, _, rows = sidebar_rows(tui.screen_text())
    start = 0
    if after is not None:
        start = next((y + 1 for y, row in enumerate(rows) if after in row), len(rows))
    for y in range(start, len(rows)):
        idx = rows[y].find(needle)
        if idx >= 0:
            click_cell(tui, left + 1 + idx, y, settle=settle)
            return
    raise AssertionError(f"侧栏中找不到 {needle!r}（after={after!r}）：\n" + "\n".join(rows))


def click_detail_change(tui: vt.RealCroftPty, path: str) -> None:
    """点击历史详情 CHANGES 中的文件行（CHANGES 标题到 COMMITS 标题之间）。"""
    left, _, rows = sidebar_rows(tui.screen_text())
    changes_y = next(
        (
            y
            for y, row in enumerate(rows)
            if "CHANGES" in row and "STAGED" not in row
        ),
        None,
    )
    assert changes_y is not None, "详情态找不到 CHANGES 标题：\n" + "\n".join(rows)
    commits_y = next(
        (y for y in range(changes_y + 1, len(rows)) if "COMMITS" in rows[y]),
        len(rows),
    )
    for y in range(changes_y + 1, commits_y):
        idx = rows[y].find(path)
        if idx >= 0:
            click_cell(tui, left + 1 + idx, y, settle=0.5)
            return
    raise AssertionError(f"详情 CHANGES 中找不到 {path!r}：\n" + "\n".join(rows))


def wait_detail_diff(
    tui: vt.RealCroftPty, name: str, short: str, pos: str, what: str, timeout: float = 8.0
) -> str:
    def ok(screen: str) -> bool:
        try:
            return f"{name} @ {short}" in diff_header_line(screen) and hunk_position(screen) == pos
        except AssertionError:
            return False

    return wait_for(tui, ok, what, timeout)


def detail_arrow_click(tui: vt.RealCroftPty, arrow: str, settle: float = 0.5) -> None:
    screen = tui.screen_text()
    x, y = diff_arrow_x(screen, arrow)
    click_cell(tui, x, y, settle=settle)


def detail_changes_entries(
    tui: vt.RealCroftPty, names: tuple[str, ...]
) -> list[tuple[str, int, int]]:
    left, _, rows = sidebar_rows(tui.screen_text())
    changes_y = next(
        (
            y
            for y, row in enumerate(rows)
            if "CHANGES" in row and "STAGED" not in row
        ),
        None,
    )
    assert changes_y is not None, "详情态找不到 CHANGES 标题：\n" + "\n".join(rows)
    commits_y = next(
        (y for y in range(changes_y + 1, len(rows)) if "COMMITS" in rows[y]),
        len(rows),
    )
    out = []
    for y in range(changes_y + 1, commits_y):
        for name in names:
            idx = rows[y].find(name)
            if idx >= 0:
                out.append((name, left + 1 + idx, y))
                break
    return out


def assert_detail_selected(
    tui: vt.RealCroftPty, want: str, names: tuple[str, ...]
) -> None:
    """详情 CHANGES 当前选中行的背景色应与其它文件行不同。"""
    entries = detail_changes_entries(tui, names)
    assert {name for name, _, _ in entries} == set(names), (
        f"详情 CHANGES 列表缺少文件：{entries}\n{tui.screen_text()}"
    )
    bgs = {name: tui.cell_style(col, y)[1] for name, col, y in entries}
    for name, bg in bgs.items():
        if name == want:
            continue
        assert bgs[want] != bg, (
            f"详情 CHANGES 选中行应为 {want!r}，但 {want!r} 与 {name!r} "
            f"背景相同：{bgs}\n{tui.screen_text()}"
        )


def run_cross_file_case(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-diff-change-nav-pty-") as tmp:
        root = Path(tmp)
        ws = root / "repo"
        make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            config={"suppress_terminal_warning": True},
            rows=40,
            cols=140,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("alpha.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            wait_for(
                tui,
                lambda s: all(name in s for name in (*DIFF_FILES, "untracked.txt")),
                "CHANGES 列表显示四个差异文件与未跟踪文件",
            )
            time.sleep(0.4)
            tui.pump(0.2)

            # 点击 CHANGES 列表里的 alpha.txt，打开 HEAD↔工作区 diff。
            lines = tui.screen_text().splitlines()
            left, right = sidebar_geometry(lines)
            target = None
            for y, line in enumerate(lines):
                inner = line[left + 1 : right] if len(line) > right else ""
                if "alpha.txt" in inner:
                    target = (y, left + 1 + inner.index("alpha.txt"))
                    break
            assert target, f"CHANGES 列表中找不到 alpha.txt：\n{tui.screen_text()}"
            click_cell(tui, target[1], target[0], settle=0.7)
            wait_state(tui, "alpha.txt", "1/2", "打开 alpha.txt diff 后停在第一个 hunk")

            # 在第一个文件第一个 hunk 再按 previous：不动。
            step_alt(tui, ALT_UP, "alpha.txt", "1/2", "首文件首 hunk 按 Alt+↑ 不动")

            # 正向：alpha 1/2 → 2/2 → beta 1/2（xterm 编码跨文件）→ beta 2/2
            # → gamma 1/2（kitty CSI-u 编码跨文件）→ 2/2 → gone 1/1（删除文件，
            # Meta 编码跨文件）。
            step_alt(tui, ALT_DOWN, "alpha.txt", "2/2", "文件内 Alt+↓ 到 alpha 2/2")
            step_alt(
                tui,
                ALT_DOWN,
                "beta.txt",
                "1/2",
                "alpha 最后一个 hunk 后 Alt+↓ 切到 beta 第一个 hunk",
            )
            step_alt(tui, ALT_DOWN, "beta.txt", "2/2", "文件内 Alt+↓ 到 beta 2/2")
            step_alt(
                tui,
                ALT_DOWN_KITTY,
                "gamma.txt",
                "1/2",
                "beta 最后一个 hunk 后 kitty Alt+↓ 切到 gamma 第一个 hunk",
            )
            step_alt(tui, ALT_DOWN, "gamma.txt", "2/2", "文件内 Alt+↓ 到 gamma 2/2")
            step_alt(
                tui,
                ALT_DOWN_META,
                "gone.txt",
                "1/1",
                "gamma 最后一个 hunk 后 Meta Alt+↓ 切到删除文件 gone 的第一个 hunk",
            )
            # 最后一个差异文件（删除的 gone.txt）再按 next：不动（不跳 untracked，
            # 也不回绕）。
            tui.send(ALT_DOWN, settle=0.5)
            wait_state(tui, "gone.txt", "1/1", "最后一个差异文件 gone 末尾按 Alt+↓ 不动")
            assert "untracked content" not in tui.screen_text(), (
                "next 不应跳到 UNTRACKED 里的非差异文件"
            )

            # 反向：gone 1/1 → gamma 2/2（上一文件最后一个 hunk，kitty 编码）→
            # gamma 1/2 → beta 2/2（Meta 编码跨文件）→ beta 1/2 → alpha 2/2 →
            # alpha 1/2 → 不动。
            step_alt(
                tui,
                ALT_UP_KITTY,
                "gamma.txt",
                "2/2",
                "gone 第一个 hunk 后 kitty Alt+↑ 切到 gamma 最后一个 hunk",
            )
            step_alt(tui, ALT_UP, "gamma.txt", "1/2", "文件内 Alt+↑ 到 gamma 1/2")
            step_alt(
                tui,
                ALT_UP_META,
                "beta.txt",
                "2/2",
                "gamma 第一个 hunk 后 Meta Alt+↑ 切到 beta 的最后一个 hunk",
            )
            step_alt(tui, ALT_UP, "beta.txt", "1/2", "文件内 Alt+↑ 到 beta 1/2")
            step_alt(
                tui,
                ALT_UP,
                "alpha.txt",
                "2/2",
                "beta 第一个 hunk 后 Alt+↑ 切到 alpha 的最后一个 hunk",
            )
            step_alt(tui, ALT_UP, "alpha.txt", "1/2", "文件内 Alt+↑ 到 alpha 1/2")
            tui.send(ALT_UP, settle=0.5)
            wait_state(tui, "alpha.txt", "1/2", "第一个差异文件开头按 Alt+↑ 不动")

            # 真实鼠标点击 diff 头部 ↓ / ↑ 按钮：进入文件内下一个 hunk、到末尾
            # 跨到下一个文件、再点 ↑ 回到上一文件最后一个 hunk。
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.5)
            wait_state(tui, "alpha.txt", "2/2", "点击 diff 头部 ↓ 到 alpha 2/2")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "beta.txt", "1/2", "点击 ↓ 在 alpha 末尾切换到 beta 1/2")
            screen = tui.screen_text()
            up_x, up_y = diff_arrow_x(screen, "\u2191")
            click_cell(tui, up_x, up_y, settle=0.6)
            wait_state(tui, "alpha.txt", "2/2", "点击 ↑ 在 beta 开头切换到 alpha 2/2")

            # 连续点击 ↓：alpha 2/2 → beta 1/2 → beta 2/2 → gamma 1/2 →
            # gamma 2/2 → gone 1/1；在 gone 末尾再点不动；点 ↑ 回到 gamma 2/2。
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "beta.txt", "1/2", "点击 ↓ 从 alpha 2/2 到 beta 1/2")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "beta.txt", "2/2", "点击 ↓ 到 beta 2/2")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "gamma.txt", "1/2", "点击 ↓ 从 beta 2/2 到 gamma 1/2")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "gamma.txt", "2/2", "点击 ↓ 到 gamma 2/2")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "gone.txt", "1/1", "点击 ↓ 从 gamma 2/2 跨到 gone 1/1")
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_state(tui, "gone.txt", "1/1", "点击 ↓ 在最后一个差异文件 gone 不动")
            screen = tui.screen_text()
            up_x, up_y = diff_arrow_x(screen, "\u2191")
            click_cell(tui, up_x, up_y, settle=0.6)
            wait_state(tui, "gamma.txt", "2/2", "点击 ↑ 从 gone 切到 gamma 最后一个 hunk")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run_unpositioned_staged_diff_case(croft_bin: str) -> None:
    print("[2/4] 无定位 git diff --staged 短 diff 的首次跳转...")
    with tempfile.TemporaryDirectory(prefix="croft-staged-nav-pty-") as tmp:
        ws = Path(tmp) / "repo"
        make_staged_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "staged.txt",
            config={"suppress_terminal_warning": True},
            rows=70,
            cols=140,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("staged.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            wait_for(
                tui,
                lambda s: "STAGED CHANGES" in s and "staged.txt" in s,
                "STAGED CHANGES 列表",
            )
            time.sleep(0.4)
            tui.pump(0.2)

            open_staged_diff_via_commit_menu(tui)
            wait_staged_pos(tui, "1/2", "打开 git diff --staged 初始 1/2")
            time.sleep(0.4)
            tui.pump(0.2)

            # 无定位：首次 Alt+↓ 先落到首个 hunk（底层建立定位，位置仍 1/2），
            # 第二次才前进到 2/2；若首次没生效，第二次仍会停在 1/2。
            tui.send(ALT_DOWN, settle=0.45)
            assert hunk_position(tui.screen_text()) == "1/2", (
                f"无定位首次 Alt+↓ 应落在首个 hunk：\n{tui.screen_text()}"
            )
            tui.send(ALT_DOWN, settle=0.45)
            wait_staged_pos(tui, "2/2", "无定位首次 Alt+↓ 后第二次前进到 2/2")
            # 末尾不回绕。
            tui.send(ALT_DOWN, settle=0.45)
            wait_staged_pos(tui, "2/2", "非 CHANGES diff 末尾按 Alt+↓ 不回绕")
            # 开头不回绕。
            tui.send(ALT_UP, settle=0.45)
            wait_staged_pos(tui, "1/2", "Alt+↑ 回到 1/2")
            tui.send(ALT_UP, settle=0.45)
            wait_staged_pos(tui, "1/2", "非 CHANGES diff 开头按 Alt+↑ 不回绕")

            # 停在 2/2 后重新点击 View Staged Changes：标签被替换为新的无定位
            # diff，位置回到 1/2。
            tui.send(ALT_DOWN, settle=0.45)
            wait_staged_pos(tui, "2/2", "再次到 2/2 以便确认重开重置")
            open_staged_diff_via_commit_menu(tui)
            wait_staged_pos(tui, "1/2", "重开 git diff --staged 回到无定位 1/2")
            time.sleep(0.3)
            tui.pump(0.2)

            # 无定位首次鼠标点击头部 ↓：第一次落在首个 hunk，第二次到 2/2。
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.5)
            assert hunk_position(tui.screen_text()) == "1/2", (
                f"无定位首次点击 ↓ 应落在首个 hunk：\n{tui.screen_text()}"
            )
            screen = tui.screen_text()
            down_x, down_y = diff_arrow_x(screen, "\u2193")
            click_cell(tui, down_x, down_y, settle=0.6)
            wait_staged_pos(tui, "2/2", "无定位首次点击 ↓ 后第二次到 2/2")

            # 再重开：无定位首次 Alt+↑ 直接落到最后一个 hunk。
            open_staged_diff_via_commit_menu(tui)
            wait_staged_pos(tui, "1/2", "再次重开回到无定位 1/2")
            time.sleep(0.3)
            tui.pump(0.2)
            tui.send(ALT_UP, settle=0.45)
            wait_staged_pos(tui, "2/2", "无定位首次 Alt+↑ 落到最后一个 hunk")
            tui.send(ALT_UP, settle=0.45)
            wait_staged_pos(tui, "1/2", "有定位时 Alt+↑ 回到第一个 hunk")
            print("  ok")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run_duplicate_path_and_undecodable_deleted_case(croft_bin: str) -> None:
    print("[3/4] 同路径双条目与非 UTF-8 删除文件跳过...")
    names = ("alpha.txt", "az_deleted.bin", "beta.txt")
    with tempfile.TemporaryDirectory(prefix="croft-dup-nav-pty-") as tmp:
        ws = Path(tmp) / "repo"
        make_duplicate_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            config={"suppress_terminal_warning": True},
            rows=40,
            cols=140,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("alpha.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            wait_for(
                tui,
                lambda s: "STAGED CHANGES" in s
                and "CHANGES" in s
                and all(name in s for name in names),
                "STAGED CHANGES + CHANGES 列表",
            )
            time.sleep(0.4)
            tui.pump(0.2)

            # 点击侧栏里第一个 alpha.txt（STAGED CHANGES 里的 staged 条目）。
            lines = tui.screen_text().splitlines()
            left, right = sidebar_geometry(lines)
            target = None
            for y, line in enumerate(lines):
                inner = line[left + 1 : right] if len(line) > right else ""
                if "alpha.txt" in inner:
                    target = (y, left + 1 + inner.index("alpha.txt"))
                    break
            assert target, f"侧栏列表里找不到 alpha.txt：\n{tui.screen_text()}"
            click_cell(tui, target[1], target[0], settle=0.7)
            wait_state(tui, "alpha.txt", "1/4", "打开 staged alpha 停在 1/4", names)

            step_alt(tui, ALT_DOWN, "alpha.txt", "2/4", "文件内到 alpha 2/4", names)
            step_alt(tui, ALT_DOWN, "alpha.txt", "3/4", "文件内到 alpha 3/4", names)
            step_alt(tui, ALT_DOWN, "alpha.txt", "4/4", "文件内到 alpha 4/4", names)
            # 跨到 beta 1/2：先跳过同路径的另一条 alpha，再跳过打不开的非
            # UTF-8 删除文件 az_deleted.bin。
            step_alt(
                tui,
                ALT_DOWN,
                "beta.txt",
                "1/2",
                "跳过同路径 alpha 与非 UTF-8 删除文件到 beta 1/2",
                names,
            )
            assert "git show HEAD failed" not in tui.screen_text(), (
                "跳过无法打开的删除文件后不应残留错误状态"
            )

            # 反向：跳过删除文件回到 Changes 里的 alpha 最后一个 hunk。
            step_alt(
                tui,
                ALT_UP,
                "alpha.txt",
                "4/4",
                "反向跳过不可解码删除文件到 alpha 4/4",
                names,
            )
            step_alt(tui, ALT_UP, "alpha.txt", "3/4", "文件内 Alt+↑ 到 alpha 3/4", names)
            step_alt(tui, ALT_UP, "alpha.txt", "2/4", "文件内 Alt+↑ 到 alpha 2/4", names)
            step_alt(tui, ALT_UP, "alpha.txt", "1/4", "文件内 Alt+↑ 到 alpha 1/4", names)
            # 开头再反向：前一条是同路径的 staged alpha，被跳过，停在原地。
            tui.send(ALT_UP, settle=0.5)
            wait_state(
                tui,
                "alpha.txt",
                "1/4",
                "开头反向跳过同路径 staged alpha 后不动",
                names,
            )
            print("  ok")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run_history_detail_case(croft_bin: str) -> None:
    print("[4/4] 历史详情态跨 CHANGES 文件...")
    names = ("mce_a.c", "mce_b.c", "mce_c.c")
    with tempfile.TemporaryDirectory(prefix="croft-detail-nav-pty-") as tmp:
        ws = Path(tmp) / "repo"
        short = make_history_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "mce_a.c",
            config={"suppress_terminal_warning": True},
            rows=40,
            cols=160,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("mce_a.c", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            wait_for(
                tui,
                lambda s: "COMMITS" in s and "DETAIL_COMMIT" in s,
                "COMMITS 列表显示 DETAIL_COMMIT",
            )
            time.sleep(0.4)
            tui.pump(0.2)

            # 点击 DETAIL_COMMIT 进入只读历史详情。
            click_sidebar_row(tui, "DETAIL_COMMIT", after="COMMITS")
            wait_for(
                tui,
                lambda s: f"Showing commit {short}" in s,
                f"进入 commit 详情（{short}）",
            )
            wait_for(
                tui,
                lambda s: all(name in s for name in names) and "STAGED CHANGES" not in s,
                "详情 CHANGES 列出三个文件",
            )
            time.sleep(0.3)
            tui.pump(0.2)

            # 点击详情 CHANGES 的 mce_a.c，打开只读 diff（初始 1/2）。
            click_detail_change(tui, "mce_a.c")
            wait_detail_diff(tui, "mce_a.c", short, "1/2", "点击 mce_a.c 打开详情 diff")
            assert_detail_selected(tui, "mce_a.c", names)

            # 手动点击头部 ↓ 到最后一个 hunk（2/2）；初始未定位 diff 的首次
            # 点击先落到首个 hunk，因此最多点几次即可到 2/2。
            for _ in range(4):
                if hunk_position(tui.screen_text()) == "2/2":
                    break
                detail_arrow_click(tui, "\u2193")
                time.sleep(0.25)
                tui.pump(0.2)
            wait_detail_diff(
                tui, "mce_a.c", short, "2/2", "点击头部 ↓ 到 mce_a.c 最后一个 hunk"
            )
            assert_detail_selected(tui, "mce_a.c", names)

            # 用户报告路径：在 mce_a.c 最后一个 hunk 再点头部 ↓，切到详情
            # CHANGES 下一个文件 mce_b.c，并停在它的第一个 hunk（1/2）。
            detail_arrow_click(tui, "\u2193", settle=0.5)
            wait_detail_diff(
                tui,
                "mce_b.c",
                short,
                "1/2",
                "mce_a.c 末尾点击 ↓ 跨到 mce_b.c 第一个 hunk",
            )
            assert_detail_selected(tui, "mce_b.c", names)

            # mce_b.c：文件内点 ↓ 到 2/2，再点 ↓ 跨到 mce_c.c 的 1/2。
            detail_arrow_click(tui, "\u2193")
            wait_detail_diff(tui, "mce_b.c", short, "2/2", "mce_b.c 点 ↓ 到最后一个 hunk")
            detail_arrow_click(tui, "\u2193")
            wait_detail_diff(
                tui,
                "mce_c.c",
                short,
                "1/2",
                "mce_b.c 末尾点击 ↓ 跨到 mce_c.c 第一个 hunk",
            )
            assert_detail_selected(tui, "mce_c.c", names)

            # 最后一个详情文件末尾再点 ↓ 不动。
            detail_arrow_click(tui, "\u2193")
            wait_detail_diff(tui, "mce_c.c", short, "2/2", "mce_c.c 点 ↓ 到最后一个 hunk")
            detail_arrow_click(tui, "\u2193")
            wait_detail_diff(
                tui, "mce_c.c", short, "2/2", "最后一个详情文件末尾点击 ↓ 不动"
            )

            # 反向 Alt+↑：mce_c.c 2/2 → 1/2 → 跨到 mce_b.c 2/2 → 1/2 →
            # 跨到 mce_a.c 2/2 → 1/2 → 详情首文件开头不动。
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(tui, "mce_c.c", short, "1/2", "Alt+↑ 到 mce_c.c 1/2")
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(
                tui,
                "mce_b.c",
                short,
                "2/2",
                "mce_c.c 开头 Alt+↑ 跨到 mce_b.c 最后一个 hunk",
            )
            assert_detail_selected(tui, "mce_b.c", names)
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(tui, "mce_b.c", short, "1/2", "Alt+↑ 到 mce_b.c 1/2")
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(
                tui,
                "mce_a.c",
                short,
                "2/2",
                "mce_b.c 开头 Alt+↑ 跨到 mce_a.c 最后一个 hunk",
            )
            assert_detail_selected(tui, "mce_a.c", names)
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(tui, "mce_a.c", short, "1/2", "Alt+↑ 到 mce_a.c 1/2")
            tui.send(ALT_UP, settle=0.45)
            wait_detail_diff(
                tui, "mce_a.c", short, "1/2", "详情首文件开头按 Alt+↑ 不动"
            )
            print("  ok")
        finally:
            try:
                tui.quit_and_wait()
            except Exception:
                pass


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("diff next/prev change cross-file Real PTY test...")
    print("[1/4] CHANGES 跨文件（含删除视图、三种 Alt 编码与鼠标按钮）...")
    run_cross_file_case(croft_bin)
    run_unpositioned_staged_diff_case(croft_bin)
    run_duplicate_path_and_undecodable_deleted_case(croft_bin)
    run_history_detail_case(croft_bin)
    print("diff next/prev change cross-file Real PTY test passed.")


if __name__ == "__main__":
    run()
