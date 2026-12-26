#!/usr/bin/env python3
"""Source Control CHANGES 切换、diff 左右交换与 commit 悬停 tips 的真实 PTY 测试。

在真实伪终端中运行最新构建的 croft 二进制，按真实用户操作路径验证：

场景 A（工作区 CHANGES 导航与边界）：
* CHANGES 标题行右侧绘制 `↑` / `↓` 两个切换文件按钮，hover 显示
  `Previous file in CHANGES (F2)` / `Next file in CHANGES (F3)`；
* 点击 `↓` 打开下一个 CHANGES 文件、点击 `↑` 打开上一个文件；首尾不回绕；
* `F3` 打开下一个 CHANGES 文件、`F2` 打开上一个文件，覆盖 SS3
  (`ESC O R`/`ESC O Q`)、CSI tilde (`ESC [ 13~`/`ESC [ 12~`)、kitty CSI-u
  (`ESC [ 57366u`/`ESC [ 57365u`) 与分块到达编码；带 Shift/Alt 修饰的 F3
  不拦截；
* 编辑器焦点下 F2/F3 后焦点仍在编辑器（只读 diff 拒绝 `i` 显示 read-only）；
  侧栏焦点下 F2/F3 后焦点仍在侧栏（Esc 切回 Explorer）；
* 切到 Explorer 视图后 F3 不再切换 CHANGES 文件；Hidden sidebar（Ctrl+B）
  时 F3 不切换；工作区没有 CHANGES 文件时 F3 不切换。

场景 B（两个 commit 比较与时间排序 / commit 悬停 tips / ↔ 交换）：
* 反向点击（先选较新 commit 再比较较老 commit）后比较详情仍按提交时间
  老→新排列：COMMIT 两条 message（含滚动查看较新消息正文）与单文件 diff
  标题、标签栏左侧老、右侧新；
* 比较详情 CHANGES 标题行也有 `↑`/`↓` 箭头，点击与 F2/F3 在多个文件间
  切换；单 commit 详情同样支持；编辑器焦点下切换保持焦点；
* diff 标题栏左、右 commit 短号以及编辑器标签栏短号 hover 都显示完整 commit
  消息，第一行是提交人与北京时间 `Author: ...  Date: ... (+08:00)`（不在
  消息末尾重复）；
* 点击标题中间的 `↔`（hover 显示 `Swap left and right`）交换左右标题、内容、
  标签栏，交换后 hover tips 仍对应各自 commit；再点恢复；
* 单 commit 详情 diff 标题左右（父提交/当前提交）hover tips；
* Compare with Working Tree 单文件 diff 左侧 commit 短号 hover tips，
  `working tree` 侧不显示 commit tips。

场景 C（工作区 diff 交换、刷新与写回保护）：
* 工作区 `a.txt (HEAD) ↔ a.txt` 点击 `↔` 交换为 `a.txt ↔ a.txt (HEAD)`，
  内容增删方向反转；交换后按 `R` 被拒绝并提示先交换回来，磁盘文件不变；
* 交换状态下外部修改工作文件触发 diff 刷新，方向保持不变并显示新内容；
* 再次点击 `↔` 恢复原方向；
* 工作区还原干净后 CHANGES 没有文件，F3 不切换任何 diff。

用法（在仓库根目录）：
    cargo build --bin croft
    python3 docs/scm_changes_nav_diff_swap_pty_test.py
可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_compare_pty_test as cc  # noqa: E402
import commit_detail_pty_test as cd  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
CTRL_SHIFT_E = b"\x1b[101;6u"
CTRL_B = b"\x02"
HOVER_DELAY = 1.0
BEIJING_TZ = timezone(timedelta(hours=8))
ARROW_UP = "\u2191"
ARROW_DOWN = "\u2193"
SWAP = "\u2194"
CLOSE = "\u2715"

# F2/F3 各种实际终端编码。
F2_SS3 = b"\x1bOQ"
F3_SS3 = b"\x1bOR"
F2_CSI = b"\x1b[12~"
F3_CSI = b"\x1b[13~"
F2_KITTY = b"\x1b[57365u"
F3_KITTY = b"\x1b[57366u"
SHIFT_F3_XTERM = b"\x1b[1;2R"
SHIFT_F3_KITTY = b"\x1b[57366;2u"
ALT_F3_SS3 = b"\x1b\x1bOR"


def git(ws: Path, *args: str, env_extra: dict[str, str] | None = None) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    if env_extra:
        env.update(env_extra)
    return subprocess.run(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.com", *args],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def stamp(day: int, hour: int = 10) -> tuple[int, str]:
    """2026-01-0<day> hour:00:00 (+08:00) 的 Unix 秒与 git raw 日期。"""
    dt = datetime(2026, 1, day, hour, 0, 0, tzinfo=BEIJING_TZ)
    ts = int(dt.timestamp())
    return ts, f"@{ts} +0800"


def beijing_detail_time(ts: int) -> str:
    dt = datetime.fromtimestamp(ts, BEIJING_TZ)
    return dt.strftime("%Y-%m-%d %H:%M:%S") + " (+08:00)"


def commit_with_meta(
    ws: Path,
    *msg_args: str,
    author: str,
    ts: int,
    raw_date: str,
) -> str:
    git(ws, "add", "-A")
    git(
        ws,
        "commit",
        *[a for m in msg_args for a in ("-m", m)],
        env_extra={
            "GIT_AUTHOR_NAME": author,
            "GIT_AUTHOR_EMAIL": f"{author.lower()}@example.com",
            "GIT_COMMITTER_NAME": author,
            "GIT_COMMITTER_EMAIL": f"{author.lower()}@example.com",
            "GIT_AUTHOR_DATE": raw_date,
            "GIT_COMMITTER_DATE": raw_date,
        },
    )
    short = git(ws, "log", "-1", "--format=%h").strip()
    actual_ts = int(git(ws, "log", "-1", "--format=%ct").strip())
    assert actual_ts == ts, (actual_ts, ts)
    return short


def make_repo(ws: Path) -> dict:
    """三个 commit：

    * s1 2026-01-01 Alice：base（a.txt / b.txt / notes.txt）
    * s2 2026-01-02 Bob：改 notes.txt（追加 second）
    * s3 2026-01-03 Carol：改 b.txt（追加 third-b）与 notes.txt（追加 third）

    工作区未暂存修改 a.txt / b.txt / notes.txt，CHANGES 有三个文件。
    """
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    a = ws / "a.txt"
    b = ws / "b.txt"
    notes = ws / "notes.txt"
    a.write_text("alpha\n")
    b.write_text("bravo\n")
    notes.write_text("alpha\nbeta\n")

    ts1, d1 = stamp(1)
    s1 = commit_with_meta(ws, "base commit", author="Alice", ts=ts1, raw_date=d1)

    notes.write_text("alpha\nbeta\nsecond\n")
    ts2, d2 = stamp(2)
    s2 = commit_with_meta(
        ws,
        "second commit",
        "second body",
        author="Bob",
        ts=ts2,
        raw_date=d2,
    )

    b.write_text("bravo\nthird-b\n")
    notes.write_text("alpha\nbeta\nsecond\nthird\n")
    ts3, d3 = stamp(3)
    s3 = commit_with_meta(
        ws,
        "third commit",
        "third body",
        author="Carol",
        ts=ts3,
        raw_date=d3,
    )

    # 工作区 CHANGES 三个未暂存修改文件，供 F2/F3 与 CHANGES 箭头切换。
    a.write_text("alpha\nworking-a\n")
    b.write_text("bravo\nthird-b\nworking-b\n")
    notes.write_text("alpha\nbeta\nsecond\nthird\nworking-notes\n")
    return {
        "a": a,
        "b": b,
        "notes": notes,
        "s1": s1,
        "s2": s2,
        "s3": s3,
        "ts1": ts1,
        "ts2": ts2,
        "ts3": ts3,
    }


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 10.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def rows_text(tui: vt.RealCroftPty) -> list[str]:
    return tui.screen_text().splitlines()


def diff_header(tui: vt.RealCroftPty) -> str:
    lines = rows_text(tui)
    return lines[2] if len(lines) > 2 else ""


def tab_bar_text(tui: vt.RealCroftPty) -> str:
    return "\n".join(rows_text(tui)[:2])


def header_sides(tui: vt.RealCroftPty) -> tuple[str, str]:
    """diff 标题栏中间 ↔ 左侧与右侧文本。"""
    header = diff_header(tui)
    idx = header.find(SWAP)
    assert idx >= 0, f"diff 标题栏没有 ↔：\n{header}"
    return header[:idx], header[idx:]


def wait_diff_header_contains(
    tui: vt.RealCroftPty, needle: str, what: str, timeout: float = 8.0
) -> str:
    return wait_for(
        tui,
        lambda s: len(s.splitlines()) > 2
        and needle in s.splitlines()[2]
        and "(HEAD)" in s.splitlines()[2],
        what,
        timeout,
    )


def wait_status_contains(tui: vt.RealCroftPty, needle: str, what: str, timeout: float = 8.0) -> str:
    return wait_for(tui, lambda s: needle in s, what, timeout)


def find_cells(
    tui: vt.RealCroftPty,
    needle: str,
    row0: int | None = None,
    col_range: tuple[int, int] | None = None,
) -> list[tuple[int, int]]:
    """在屏幕 grid 中查找 ASCII needle 的 1-based (列, 行) 位置。"""
    hits: list[tuple[int, int]] = []
    rows = [row0] if row0 is not None else range(tui.rows)
    for y in rows:
        if y < 0 or y >= tui.rows:
            continue
        row = tui.grid[y]
        lo, hi = col_range if col_range is not None else (0, tui.cols)
        for x in range(max(lo, 0), min(hi, tui.cols - len(needle) + 1)):
            if all(str(row[x + i]) == needle[i] for i in range(len(needle))):
                hits.append((x + 1, y + 1))
    return hits


def find_cell(tui: vt.RealCroftPty, needle: str, **kwargs) -> tuple[int, int]:
    hits = find_cells(tui, needle, **kwargs)
    if not hits:
        raise AssertionError(
            f"屏幕上找不到 {needle!r}：\n" + tui.screen_text()
        )
    return hits[0]


def changes_header_arrows(tui: vt.RealCroftPty) -> tuple[int, int, int]:
    """返回 CHANGES 标题行上的 (0-based 行, ↑ 的 1-based 列, ↓ 的 1-based 列)。"""
    lines = rows_text(tui)
    left, right = cc.sidebar_bounds(lines)
    for y in range(tui.rows):
        row = tui.grid[y]
        seg = "".join(row[left : right + 1])
        if "CHANGES" in seg and "STAGED" not in seg and "COMMITS" not in seg:
            ups = [x for x in range(left, right + 1) if row[x] == ARROW_UP]
            downs = [x for x in range(left, right + 1) if row[x] == ARROW_DOWN]
            if ups and downs:
                return y, ups[0] + 1, downs[0] + 1
    raise AssertionError("找不到带 ↑/↓ 切换按钮的 CHANGES 标题行：\n" + tui.screen_text())


def left_click(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.45) -> None:
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=settle)


def hover_cell(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.05) -> None:
    tui.send(f"\x1b[<35;{col1};{row1}M", settle=settle)
    time.sleep(HOVER_DELAY)
    tui.pump(0.2)


def clear_tooltip(tui: vt.RealCroftPty) -> None:
    """把指针移到编辑器正文空白区，关闭残留的悬停弹窗。"""
    tui.send(f"\x1b[<35;{tui.cols - 12};9M", settle=0.35)


def assert_tooltip(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    screen = wait_for(tui, lambda s: needle in s, what, timeout=4.0)
    assert needle in screen, f"{what} 未出现在屏幕上：\n{screen}"


def commit_tip_ready(
    screen: str, message_parts: list[str], author: str, date: str
) -> bool:
    """commit tips 已显示，且 Author 与 Date 合并位于第一行（在消息之前）。"""
    if not (
        all(p in screen for p in message_parts)
        and f"Author: {author}" in screen
        and f"Date: {date}" in screen
    ):
        return False
    lines = screen.splitlines()
    meta_rows = [
        i
        for i, line in enumerate(lines)
        if f"Author: {author}" in line and f"Date: {date}" in line
    ]
    if not meta_rows:
        return False
    # 消息行必须出现在 Author/Date 同一行之后（不能把发送者和时间放末尾）。
    after_meta = "\n".join(lines[meta_rows[0] + 1 :])
    return all(part in after_meta for part in message_parts)


def assert_commit_tip(
    tui: vt.RealCroftPty,
    col1: int,
    row1: int,
    message_parts: list[str],
    author: str,
    date: str,
    what: str,
    forbidden: list[str] | None = None,
) -> None:
    clear_tooltip(tui)
    hover_cell(tui, col1, row1)
    screen = wait_for(
        tui,
        lambda s: commit_tip_ready(s, message_parts, author, date),
        what,
        timeout=5.0,
    )
    for bad in forbidden or []:
        assert bad not in screen, f"{what} 不应出现 {bad!r}：\n{screen}"


def assert_tab_commit_tip(
    tui: vt.RealCroftPty,
    short: str,
    message_parts: list[str],
    author: str,
    date: str,
    what: str,
) -> None:
    """在编辑器标签栏（屏幕前两行）中的 commit 短号上悬停验证 tips。

    走真实鼠标移动路径：先把指针停在同一标签左侧的文件名上（触发普通
    路径提示），再在同一 tab 内逐格滑到短号；只靠进入 tab 时的旧坐标或
    fired 后不重置会一直停留在路径提示，不会显示 commit tips。
    """
    hits: list[tuple[int, int]] = []
    for row0 in (0, 1):
        hits.extend(find_cells(tui, short, row0=row0))
    assert hits, f"标签栏找不到短号 {short}：\n{tab_bar_text(tui)}"
    col1, row1 = hits[0]
    clear_tooltip(tui)
    label_hits = [
        (x, y)
        for x, y in find_cells(tui, "notes.txt", row0=row1 - 1)
        if y == row1 and x < col1
    ]
    assert label_hits, (
        f"标签栏短号左侧找不到文件名 notes.txt：\n{tab_bar_text(tui)}"
    )
    lx, ly = label_hits[0]
    hover_cell(tui, lx, ly)
    step = 1 if col1 >= lx else -1
    for x in range(lx + step, col1 + step, step):
        tui.send(f"\x1b[<35;{x};{ly}M", settle=0.005)
    wait_for(
        tui,
        lambda s: commit_tip_ready(s, message_parts, author, date),
        what,
        timeout=5.0,
    )
    clear_tooltip(tui)


def detail_change_order(tui: vt.RealCroftPty, names: list[str]) -> list[str]:
    """按屏幕上 CHANGES 区域中文件行从上到下的顺序返回文件。"""
    ys = []
    for name in names:
        y, _ = cc.sidebar_click_col(tui, name)
        ys.append((y, name))
    ys.sort()
    return [name for _, name in ys]


def close_detail(tui: vt.RealCroftPty) -> None:
    """点击 COMMIT 标题右侧关闭按钮退出历史详情。"""
    lines = rows_text(tui)
    left, right = cc.sidebar_bounds(lines)
    for y in range(tui.rows):
        row = tui.grid[y]
        seg = "".join(row[left : right + 1])
        if "COMMIT" in seg and "COMMITS" not in seg and CLOSE in seg:
            idx = seg.index(CLOSE)
            left_click(tui, left + idx + 1, y + 1)
            wait_for(
                tui,
                lambda s: "Showing working changes" in s,
                "点击 COMMIT ✕ 退出历史详情",
            )
            return
    raise AssertionError("找不到 COMMIT 标题右侧关闭按钮：\n" + tui.screen_text())


def open_source_control(tui: vt.RealCroftPty, notes: Path) -> None:
    tui.wait_ready("NORMAL", timeout=8.0)
    tui.wait_contains(notes.name, timeout=5.0)
    tui.send(CTRL_SHIFT_S, settle=0.6)
    tui.wait_contains("SOURCE CONTROL", timeout=5.0)
    tui.wait_contains("COMMITS", timeout=8.0)
    for summary in ("base commit", "second commit", "third commit"):
        tui.wait_contains(summary, timeout=8.0)
    tui.wait_contains("CHANGES", timeout=5.0)
    tui.pump(0.4)


def editor_focus_click(tui: vt.RealCroftPty) -> None:
    left_click(tui, tui.cols - 45, 14, settle=0.35)


def assert_read_only_focus(tui: vt.RealCroftPty) -> None:
    """按 i 验证焦点仍在只读 diff 编辑器里（拒绝插入并显示 read-only）。"""
    tui.send(b"i", settle=0.3)
    wait_status_contains(tui, "read-only", "只读 diff 聚焦下按 i 显示 read-only")
    tui.send(b"\x1b", settle=0.2)


def assert_header_order(tui: vt.RealCroftPty, left_needle: str, right_needle: str, what: str) -> None:
    left, right = header_sides(tui)
    assert left_needle in left and right_needle in right, (
        f"{what}：期望左侧含 {left_needle!r}、右侧含 {right_needle!r}，实际：\n{diff_header(tui)}"
    )


def assert_tab_contains(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    wait_for(tui, lambda s: needle in tab_bar_text(tui), what, timeout=6.0)


def run_workspace_nav_scenario(croft_bin: str, ws: Path) -> None:
    print("场景 A：工作区 CHANGES 箭头 / F2 F3 / 焦点与视图边界...")
    info = make_repo(ws)
    notes = Path(info["notes"])
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=notes,
        config={"vim_mode": True, "suppress_terminal_warning": True},
        rows=46,
        cols=170,
        zen=False,
    )
    try:
        open_source_control(tui, notes)

        # 1. CHANGES 标题行右侧的 ↑ / ↓ 箭头：hover tips 与点击切换文件。
        header_y0, up_col, down_col = changes_header_arrows(tui)
        header_y = header_y0 + 1  # 1-based 行
        hover_cell(tui, up_col, header_y)
        assert_tooltip(tui, "Previous file in CHANGES (F2)", "CHANGES ↑ 按钮 hover tip")
        hover_cell(tui, down_col, header_y)
        assert_tooltip(tui, "Next file in CHANGES (F3)", "CHANGES ↓ 按钮 hover tip")

        # 初始没有选中 CHANGES 文件：点击 ↓ 打开第一个 a.txt，继续 ↓ 依次
        # 打开 b.txt、notes.txt；到末尾再点 ↓ 保持 notes.txt（不回绕）。
        left_click(tui, down_col, header_y)
        wait_diff_header_contains(tui, "a.txt (HEAD)", "点击 CHANGES ↓ 打开第一个文件 a.txt")
        for expected in ("b.txt", "notes.txt"):
            _, up_col, down_col = changes_header_arrows(tui)
            header_y = changes_header_arrows(tui)[0] + 1
            left_click(tui, down_col, header_y)
            wait_diff_header_contains(tui, f"{expected} (HEAD)", f"点击 CHANGES ↓ 打开 {expected}")
        # 末尾继续点 ↓：保持 notes.txt。
        _, up_col, down_col = changes_header_arrows(tui)
        header_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, down_col, header_y, settle=0.35)
        assert_header_order(tui, "notes.txt (HEAD)", "notes.txt", "末尾 ↓ 不回绕")
        # ↑ 返回 b.txt、a.txt；到第一个再点 ↑ 保持 a.txt。
        for expected in ("b.txt", "a.txt"):
            _, up_col, down_col = changes_header_arrows(tui)
            header_y = changes_header_arrows(tui)[0] + 1
            left_click(tui, up_col, header_y)
            wait_diff_header_contains(tui, f"{expected} (HEAD)", f"点击 CHANGES ↑ 打开 {expected}")
        _, up_col, down_col = changes_header_arrows(tui)
        header_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, up_col, header_y, settle=0.35)
        assert_header_order(tui, "a.txt (HEAD)", "a.txt", "开头 ↑ 不回绕")

        # 2. F3 下一个 / F2 上一个：覆盖全部实际编码（当前 a.txt）。
        cases = [
            (F3_SS3, "b.txt", "F3 SS3"),
            (F3_CSI, "notes.txt", "F3 CSI tilde"),
            (F2_SS3, "b.txt", "F2 SS3"),
            (F2_CSI, "a.txt", "F2 CSI tilde"),
            (F3_KITTY, "b.txt", "F3 kitty CSI-u"),
            (F2_KITTY, "a.txt", "F2 kitty CSI-u"),
        ]
        for seq, expected, what in cases:
            tui.send(seq, settle=0.4)
            wait_diff_header_contains(tui, f"{expected} (HEAD)", f"{what} 打开 {expected}")

        # 分块到达：先发 ESC O（不切换），再发 R 完成 F3。
        tui.send(b"\x1bO", settle=0.12)
        assert_header_order(tui, "a.txt (HEAD)", "a.txt", "分块前缀 ESC O 尚未切换")
        tui.send(b"R", settle=0.4)
        wait_diff_header_contains(tui, "b.txt (HEAD)", "分块 F3 打开 b.txt")

        # 带 Shift / Alt 修饰的 F3 不拦截 CHANGES 切换（仍是 b.txt）。
        for seq, what in [
            (SHIFT_F3_XTERM, "Shift+F3 xterm 1;2R"),
            (SHIFT_F3_KITTY, "Shift+F3 kitty CSI-u"),
            (ALT_F3_SS3, "Alt+F3 SS3 Meta 前缀"),
        ]:
            tui.send(seq, settle=0.35)
            assert_header_order(tui, "b.txt (HEAD)", "b.txt", f"{what} 不应切换 CHANGES 文件")

        # 3. 编辑器焦点下 F3/F2 仍切换 CHANGES 并保持编辑器焦点。
        editor_focus_click(tui)
        tui.send(F3_SS3, settle=0.45)
        wait_diff_header_contains(tui, "notes.txt (HEAD)", "编辑器焦点下 F3 打开 notes.txt")
        assert_read_only_focus(tui)
        tui.send(F2_SS3, settle=0.45)
        wait_diff_header_contains(tui, "b.txt (HEAD)", "编辑器焦点下 F2 返回 b.txt")
        tui.send(F2_SS3, settle=0.45)
        wait_diff_header_contains(tui, "a.txt (HEAD)", "编辑器焦点下 F2 再返回 a.txt")

        # 4. 侧栏焦点下 F3 切换后焦点仍在侧栏：按 Esc 应切回 Explorer。
        #    点击 SOURCE CONTROL 标题文字（避开标题上的按钮）把焦点放回侧栏。
        sc_col, sc_row = find_cell(tui, "SOURCE CONTROL", row0=1)
        left_click(tui, sc_col + 2, sc_row, settle=0.35)
        tui.send(F3_SS3, settle=0.45)
        wait_diff_header_contains(tui, "b.txt (HEAD)", "侧栏焦点下 F3 打开 b.txt")
        tui.send(b"\x1b", settle=0.45)
        wait_for(tui, lambda s: "SOURCE CONTROL" not in s, "侧栏焦点切回 Explorer")
        # Explorer 视图下按 F3 不再切换 CHANGES 文件（仍为 b.txt）。
        tui.send(F3_SS3, settle=0.4)
        assert_header_order(tui, "b.txt (HEAD)", "b.txt", "Explorer 视图下 F3 不切换")

        # 重新进入 Source Control 回到工作区视图。
        tui.send(CTRL_SHIFT_S, settle=0.6)
        tui.wait_contains("SOURCE CONTROL", timeout=5.0)
        wait_diff_header_contains(tui, "b.txt (HEAD)", "回到 Source Control 后仍为 b.txt")

        # 5. 隐藏侧栏（Ctrl+B）时 F3 不切换 CHANGES 文件。
        tui.send(CTRL_B, settle=0.45)
        wait_for(tui, lambda s: "SOURCE CONTROL" not in s, "Ctrl+B 隐藏侧栏")
        tui.send(F3_SS3, settle=0.4)
        assert_header_order(tui, "b.txt (HEAD)", "b.txt", "隐藏侧栏时 F3 不切换")
        tui.send(CTRL_B, settle=0.45)
        wait_for(tui, lambda s: "SOURCE CONTROL" in s, "Ctrl+B 重新显示侧栏")

        # 6. 工作区没有 CHANGES 文件时 F3 不接管：还原工作区文件并刷新。
        Path(info["a"]).write_text("alpha\n")
        Path(info["b"]).write_text("bravo\nthird-b\n")
        notes.write_text("alpha\nbeta\nsecond\nthird\n")
        # 点击侧栏刷新按钮（SOURCE CONTROL 标题的 ↻）立即刷新状态。
        refresh_col, refresh_row = find_cell(tui, "\u21bb", row0=1)
        left_click(tui, refresh_col, refresh_row, settle=0.6)
        wait_for(
            tui,
            lambda s: "No changes" in sidebar_text(tui),
            "工作区还原后 CHANGES 清空",
            timeout=6.0,
        )
        editor_focus_click(tui)
        tui.send(F3_SS3, settle=0.4)
        assert_header_order(tui, "b.txt (HEAD)", "b.txt", "无 CHANGES 文件时 F3 不切换")

        print("场景 A 通过")
    finally:
        tui.close()


def open_compare_detail(tui: vt.RealCroftPty, anchor: str, peer: str, expected_range: str) -> None:
    cc.right_click_commit(tui, anchor)
    cc.click_menu_label(tui, "Select for Compare")
    tui.pump(0.3)
    cc.right_click_commit(tui, peer)
    cc.click_menu_label(tui, "Compare with Selected")
    wait_status_contains(tui, f"Showing changes {expected_range}", f"进入比较详情 {expected_range}")


def run_detail_tips_swap_scenario(croft_bin: str, ws: Path) -> None:
    print("场景 B：commit 比较时间排序 / 详情导航 / commit 悬停 tips / ↔ 交换...")
    info = make_repo(ws)
    notes = Path(info["notes"])
    s1, s2, s3 = info["s1"], info["s2"], info["s3"]
    ts1, ts2, ts3 = int(info["ts1"]), int(info["ts2"]), int(info["ts3"])
    tip1 = beijing_detail_time(ts1)
    tip2 = beijing_detail_time(ts2)
    tip3 = beijing_detail_time(ts3)
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=notes,
        config={"vim_mode": True, "suppress_terminal_warning": True},
        rows=50,
        cols=200,
        zen=False,
    )
    try:
        open_source_control(tui, notes)

        # 1. 反向点击顺序比较（先选较新 third，再比较较老 second）：结果仍
        #    按提交时间老→新：s2 在左、s3 在右。
        open_compare_detail(tui, "third commit", "second commit", f"{s2}..{s3}")
        msg_box, changes_box = cc.detail_parts(tui)
        assert s2 in msg_box and s3 in msg_box and msg_box.index(s2) < msg_box.index(s3), (
            f"比较详情 COMMIT 应按时间老→新排列：\n{msg_box}"
        )
        assert "second commit" in msg_box, msg_box
        assert "b.txt" in changes_box and "notes.txt" in changes_box, changes_box
        # 比较详情的只读框受布局可用空间限制，第二条消息正文可能需滚动查看。
        y, x = cc.sidebar_click_col(tui, "second body")
        cc.left_click(tui, x + 2, y + 1)
        tui.send(b"\x1b[6~", settle=0.35)
        wait_for(
            tui,
            lambda s: "third commit" in s and "third body" in s,
            "滚动 COMMIT 只读框显示较新 commit 的消息正文",
        )

        # 2. 比较详情的 CHANGES 有 b.txt 与 notes.txt 两个文件：标题行有 ↑/↓
        #    箭头，点击与 F2/F3 在两个文件间切换，首尾不回绕。
        order = detail_change_order(tui, ["b.txt", "notes.txt"])
        first, second = order[0], order[1]
        arrow_y0, up_col, down_col = changes_header_arrows(tui)
        arrow_y = arrow_y0 + 1
        left_click(tui, down_col, arrow_y)
        wait_status_contains(tui, f"Showing {first} @ {s2}..{s3}", f"比较详情点击 ↓ 打开 {first}")
        _, up_col, down_col = changes_header_arrows(tui)
        arrow_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, down_col, arrow_y)
        wait_status_contains(tui, f"Showing {second} @ {s2}..{s3}", f"比较详情点击 ↓ 打开 {second}")
        _, up_col, down_col = changes_header_arrows(tui)
        arrow_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, down_col, arrow_y, settle=0.35)
        assert_status_text(tui, f"Showing {second} @ {s2}..{s3}", "比较详情末尾 ↓ 不回绕")
        _, up_col, down_col = changes_header_arrows(tui)
        arrow_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, up_col, arrow_y)
        wait_status_contains(tui, f"Showing {first} @ {s2}..{s3}", f"比较详情点击 ↑ 返回 {first}")
        _, up_col, down_col = changes_header_arrows(tui)
        arrow_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, up_col, arrow_y, settle=0.35)
        assert_status_text(tui, f"Showing {first} @ {s2}..{s3}", "比较详情开头 ↑ 不回绕")

        # 比较详情 F3/F2 切换文件并保持焦点：F3 到第二个、再 F3 停留，F2 回
        # 第一个、再 F2 停留。
        tui.send(F3_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing {second} @ {s2}..{s3}", "比较详情 F3 打开下一个文件")
        tui.send(F3_SS3, settle=0.4)
        assert_status_text(tui, f"Showing {second} @ {s2}..{s3}", "比较详情末尾 F3 停留")
        tui.send(F2_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing {first} @ {s2}..{s3}", "比较详情 F2 打开上一个文件")
        tui.send(F2_SS3, settle=0.4)
        assert_status_text(tui, f"Showing {first} @ {s2}..{s3}", "比较详情开头 F2 停留")

        # 编辑器焦点下 F3 切换后仍保持编辑器焦点（只读 diff 拒绝 i）。
        editor_focus_click(tui)
        tui.send(F3_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing {second} @ {s2}..{s3}", "编辑器焦点比较详情 F3 切换")
        assert_read_only_focus(tui)
        tui.send(F2_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing {first} @ {s2}..{s3}", "编辑器焦点比较详情 F2 返回")

        # 3. 点击 notes.txt 打开比较单文件 diff：左老右新。
        cc.click_detail_change(tui, "notes.txt")
        wait_status_contains(tui, f"Showing notes.txt @ {s2}..{s3}", "打开比较 notes.txt diff")
        assert_tab_contains(
            tui, f"notes.txt @ {s2} {SWAP} notes.txt @ {s3}", "比较 diff 标签左老右新"
        )
        assert_header_order(tui, f"notes.txt @ {s2}", f"notes.txt @ {s3}", "比较标题左老右新")
        screen = tui.screen_text()
        assert "+ third" in screen, f"比较 diff 应显示新增行 + third：\n{screen}"

        # 4. commit 短号 hover tips：标题栏左 s2、右 s3。
        left_col, left_row = find_cell(tui, s2, row0=2)
        assert_commit_tip(
            tui,
            left_col,
            left_row,
            ["second commit", "second body"],
            "Bob",
            tip2,
            "比较标题左短号 hover tips",
            forbidden=["Author: Carol"],
        )
        right_hits = find_cells(tui, s3, row0=2)
        assert right_hits, f"标题栏找不到右侧短号 {s3}：\n{diff_header(tui)}"
        right_col, right_row = right_hits[-1]
        assert_commit_tip(
            tui,
            right_col,
            right_row,
            ["third commit", "third body"],
            "Carol",
            tip3,
            "比较标题右短号 hover tips",
            forbidden=["Author: Bob"],
        )
        # 标签栏短号 hover tips（同一 tab 内从文件名滑到左/右短号）。
        assert_tab_commit_tip(
            tui,
            s2,
            ["second commit", "second body"],
            "Bob",
            tip2,
            "标签栏左短号 hover tips（同 tab 内从文件名滑入）",
        )
        assert_tab_commit_tip(
            tui,
            s3,
            ["third commit", "third body"],
            "Carol",
            tip3,
            "标签栏右短号 hover tips（同 tab 内从左向右滑入）",
        )

        # 5. 点击标题中间的 ↔ 交换左右：标题、内容、标签栏互换，再点恢复。
        swap_col, swap_row = find_cell(tui, SWAP, row0=2)
        hover_cell(tui, swap_col, swap_row)
        assert_tooltip(tui, "Swap left and right", "↔ 交换按钮 hover tip")
        swap_col, swap_row = find_cell(tui, SWAP, row0=2)
        left_click(tui, swap_col, swap_row, settle=0.5)
        wait_status_contains(tui, "Swapped diff left and right", "点击 ↔ 交换左右")
        assert_header_order(tui, f"notes.txt @ {s3}", f"notes.txt @ {s2}", "交换后标题左新右老")
        assert_tab_contains(
            tui, f"notes.txt @ {s3} {SWAP} notes.txt @ {s2}", "交换后标签左右互换"
        )
        assert "- third" in tui.screen_text(), (
            f"交换后左侧应显示被移除行 - third：\n{tui.screen_text()}"
        )
        # 交换后 hover tips 仍对应各自 commit。
        new_left = find_cells(tui, s3, row0=2)[0]
        assert_commit_tip(
            tui,
            new_left[0],
            new_left[1],
            ["third commit", "third body"],
            "Carol",
            tip3,
            "交换后标题左（s3）hover tips",
            forbidden=["Author: Bob"],
        )
        new_right = find_cells(tui, s2, row0=2)[-1]
        assert_commit_tip(
            tui,
            new_right[0],
            new_right[1],
            ["second commit", "second body"],
            "Bob",
            tip2,
            "交换后标题右（s2）hover tips",
            forbidden=["Author: Carol"],
        )
        # 再点恢复。
        swap_col, swap_row = find_cell(tui, SWAP, row0=2)
        left_click(tui, swap_col, swap_row, settle=0.5)
        wait_status_contains(tui, "Diff sides restored", "再次点击 ↔ 恢复左右")
        assert_header_order(tui, f"notes.txt @ {s2}", f"notes.txt @ {s3}", "恢复后标题左老右新")
        assert_tab_contains(
            tui, f"notes.txt @ {s2} {SWAP} notes.txt @ {s3}", "恢复后标签左老右新"
        )
        assert "+ third" in tui.screen_text(), (
            f"恢复后右侧应重新显示 + third：\n{tui.screen_text()}"
        )

        # 6. 关闭比较详情，进入单 commit 详情：CHANGES 箭头/F2/F3 与标题 tips。
        close_detail(tui)
        cc.click_commit(tui, "third commit")
        wait_status_contains(tui, f"Showing commit {s3}", "点击 third commit 进入单 commit 详情")
        _, msg_box, changes_box = cd.detail_parts(tui)
        assert "third commit" in msg_box and "third body" in msg_box, msg_box
        assert "b.txt" in changes_box and "notes.txt" in changes_box, changes_box
        arrow_y0, up_col, down_col = changes_header_arrows(tui)
        arrow_y = arrow_y0 + 1
        left_click(tui, down_col, arrow_y)
        wait_status_contains(tui, f"Showing b.txt @ {s3}", "单 commit 详情点击 ↓ 打开首个文件")
        _, up_col, down_col = changes_header_arrows(tui)
        arrow_y = changes_header_arrows(tui)[0] + 1
        left_click(tui, up_col, arrow_y, settle=0.35)
        assert_status_text(tui, f"Showing b.txt @ {s3}", "单 commit 详情开头 ↑ 不回绕")
        tui.send(F3_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing notes.txt @ {s3}", "单 commit 详情 F3 打开下一个文件")
        tui.send(F3_SS3, settle=0.4)
        assert_status_text(tui, f"Showing notes.txt @ {s3}", "单 commit 详情末尾 F3 停留")
        tui.send(F2_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing b.txt @ {s3}", "单 commit 详情 F2 返回上一个文件")

        # 打开 notes.txt：标题左父提交 s2、右当前提交 s3，hover 各自 tips。
        cc.click_detail_change(tui, "notes.txt")
        wait_status_contains(tui, f"Showing notes.txt @ {s3}", "单 commit 详情打开 notes.txt diff")
        assert_tab_contains(
            tui, f"notes.txt @ {s2} {SWAP} notes.txt @ {s3}", "单 commit diff 标签父→当前"
        )
        left_col, left_row = find_cell(tui, s2, row0=2)
        assert_commit_tip(
            tui,
            left_col,
            left_row,
            ["second commit", "second body"],
            "Bob",
            tip2,
            "单 commit 标题左（父提交）hover tips",
        )
        right_col, right_row = find_cells(tui, s3, row0=2)[-1]
        assert_commit_tip(
            tui,
            right_col,
            right_row,
            ["third commit", "third body"],
            "Carol",
            tip3,
            "单 commit 标题右（当前提交）hover tips",
        )
        # 单 commit diff 中编辑器焦点下 F3/F2 切换：当前打开的是列表末尾
        # notes.txt，按 F2 切到 b.txt 并保持编辑器焦点，再按 F3 返回。
        editor_focus_click(tui)
        tui.send(F2_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing b.txt @ {s3}", "单 commit 编辑器焦点 F2 切换到 b.txt")
        assert_read_only_focus(tui)
        tui.send(F3_SS3, settle=0.5)
        wait_status_contains(tui, f"Showing notes.txt @ {s3}", "单 commit 编辑器焦点 F3 返回 notes.txt")

        # 7. Compare with Working Tree：左 commit 短号 tips、working tree 无 tips。
        close_detail(tui)
        cc.right_click_commit(tui, "third commit")
        cc.click_menu_label(tui, "Compare with Working Tree")
        wait_status_contains(tui, f"Showing changes {s3}..working tree", "进入 Compare with Working Tree")
        cc.click_detail_change(tui, "notes.txt")
        wait_status_contains(tui, f"Showing notes.txt @ {s3}..working tree", "打开 working tree 对比 diff")
        assert_tab_contains(
            tui, f"notes.txt @ {s3} {SWAP} notes.txt @ working tree", "working tree 对比标签"
        )
        left_col, left_row = find_cell(tui, s3, row0=2)
        assert_commit_tip(
            tui,
            left_col,
            left_row,
            ["third commit", "third body"],
            "Carol",
            tip3,
            "Compare with Working Tree 左短号 hover tips",
        )
        # 右侧 working tree 没有 commit 短号：hover 右侧不应弹出 commit tips。
        clear_tooltip(tui)
        wt_hits = find_cells(tui, "working tree", row0=2)
        assert wt_hits, f"标题栏找不到 working tree 标签：\n{diff_header(tui)}"
        hover_cell(tui, wt_hits[-1][0], wt_hits[-1][1])
        screen = tui.screen_text()
        assert "Author:" not in screen and "Date:" not in screen, (
            f"working tree 侧不应显示 commit tips：\n{screen}"
        )
        close_detail(tui)

        print("场景 B 通过")
    finally:
        tui.close()


def assert_status_text(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    screen = tui.screen_text()
    assert needle in screen, f"{what} 失败：状态栏缺少 {needle!r}\n当前屏幕：\n{screen}"


def sidebar_text(tui: vt.RealCroftPty) -> str:
    lines = rows_text(tui)
    left, right = cc.sidebar_bounds(lines)
    return "\n".join(line[left : right + 1] for line in lines)


def run_working_diff_swap_scenario(croft_bin: str, ws: Path) -> None:
    print("场景 C：工作区 diff 交换 / 写回保护 / 刷新保持方向...")
    info = make_repo(ws)
    notes = Path(info["notes"])
    a = Path(info["a"])
    tui = vt.RealCroftPty(
        croft_bin,
        ws,
        open_file=notes,
        config={"vim_mode": True, "suppress_terminal_warning": True},
        rows=46,
        cols=170,
        zen=False,
    )
    try:
        open_source_control(tui, notes)

        # 打开工作区 a.txt diff：左 HEAD、右工作文件。
        cc.click_detail_change(tui, "a.txt")
        wait_diff_header_contains(tui, "a.txt (HEAD)", "打开工作区 a.txt diff")
        assert_header_order(tui, "a.txt (HEAD)", "a.txt", "工作区 diff 初始左 HEAD 右工作文件")
        screen = tui.screen_text()
        assert "+ working-a" in screen, f"工作区 diff 初始应显示 + working-a：\n{screen}"

        # 点击 ↔ 交换：左工作文件、右 HEAD，增删方向反转。
        swap_col, swap_row = find_cell(tui, SWAP, row0=2)
        left_click(tui, swap_col, swap_row, settle=0.5)
        wait_status_contains(tui, "Swapped diff left and right", "工作区 diff 点击 ↔ 交换")
        assert_header_order(tui, "a.txt", "a.txt (HEAD)", "工作区 diff 交换后左工作文件右 HEAD")
        screen = tui.screen_text()
        assert "- working-a" in screen, f"交换后应显示被移除行 - working-a：\n{screen}"

        # 交换后写回保护：按 R 被拒绝并提示先交换回来，磁盘文件不变。
        editor_focus_click(tui)
        tui.send(b"R", settle=0.4)
        wait_status_contains(
            tui,
            "Swap the diff sides back before applying hunk actions",
            "交换后 R 被拒绝并提示先交换回来",
        )
        assert a.read_text() == "alpha\nworking-a\n", f"交换后 R 不应改写磁盘：{a.read_text()!r}"

        # 交换状态下外部修改工作文件触发刷新：方向保持且显示新内容。
        a.write_text("alpha\nworking-a\nlive-refresh\n")
        wait_for(
            tui,
            lambda s: "live-refresh" in s and len(s.splitlines()) > 2,
            "交换状态下刷新 diff 显示新内容 live-refresh",
            timeout=8.0,
        )
        assert_header_order(tui, "a.txt", "a.txt (HEAD)", "刷新后保持交换方向")
        assert "- working-a" in tui.screen_text(), (
            f"刷新后仍应按交换后的方向显示：\n{tui.screen_text()}"
        )

        # 再次点击 ↔ 恢复：左 HEAD、右工作文件，显示刷新后的新增行。
        swap_col, swap_row = find_cell(tui, SWAP, row0=2)
        left_click(tui, swap_col, swap_row, settle=0.5)
        wait_status_contains(tui, "Diff sides restored", "工作区 diff 再次点击 ↔ 恢复")
        assert_header_order(tui, "a.txt (HEAD)", "a.txt", "恢复后左 HEAD 右工作文件")
        screen = tui.screen_text()
        assert "+ working-a" in screen and "+ live-refresh" in screen, (
            f"恢复后应显示新增行 + working-a / + live-refresh：\n{screen}"
        )

        # 工作区还原为 HEAD 后 CHANGES 清空，F3 不再切换。
        a.write_text("alpha\n")
        Path(info["b"]).write_text("bravo\nthird-b\n")
        notes.write_text("alpha\nbeta\nsecond\nthird\n")
        refresh_col, refresh_row = find_cell(tui, "\u21bb", row0=1)
        left_click(tui, refresh_col, refresh_row, settle=0.6)
        wait_for(
            tui,
            lambda s: "No changes" in sidebar_text(tui),
            "还原工作区后 CHANGES 清空",
            timeout=6.0,
        )
        editor_focus_click(tui)
        tui.send(F3_SS3, settle=0.4)
        assert_header_order(tui, "a.txt (HEAD)", "a.txt", "无 CHANGES 文件时 F3 不切换")

        print("场景 C 通过")
    finally:
        tui.close()


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control CHANGES 切换 / diff 交换 / commit 悬停 tips 真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-scm-nav-swap-pty-") as ws_str:
        ws = Path(ws_str)
        run_workspace_nav_scenario(croft_bin, ws)
    with tempfile.TemporaryDirectory(prefix="croft-scm-detail-tips-pty-") as ws_str:
        ws = Path(ws_str)
        run_detail_tips_swap_scenario(croft_bin, ws)
    with tempfile.TemporaryDirectory(prefix="croft-working-swap-pty-") as ws_str:
        ws = Path(ws_str)
        run_working_diff_swap_scenario(croft_bin, ws)
    print("真实 PTY 测试通过：CHANGES 箭头/F2/F3、commit 比较按时间排序、↔ 交换左右、commit 悬停 tips")


if __name__ == "__main__":
    run()
