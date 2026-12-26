#!/usr/bin/env python3
"""COMMITS 列与按 commit 号/commit message 查找的真实 PTY 回归测试。

用最新构建的 croft 二进制在真实伪终端里运行，按真实鼠标/键盘路径验证：

* COMMITS 每行在摘要与 short commit 号之间显示提交人列，时间列按北京
  时间显示日期（当年 `M/D`，非当年 `YYYY/M/D`），不再显示 `ago`；默认
  32 列侧栏下优先保证摘要 + 提交人 + 短 hash 可读（日期列让位），把侧栏
  拖宽后摘要、提交人、短 hash、日期四列同时显示且顺序正确；
* 标题行最右侧齿轮左边新增查找入口（位于过滤摘要与齿轮之间），悬浮显示
  `Find Commit (Ctrl+F)` tooltip；
* 点击查找入口（或 COMMITS 有焦点时按 `/` / `Ctrl+F`）打开 Find Commit
  弹层：输入框、匹配计数、`↑ Prev` / `↓ Next` 按钮、匹配列表与快捷键提示；
  查找激活时标题行图标蓝底高亮，关闭后恢复；
* 输入短 hash 或完整 40 位 commit hash 后自动跳到匹配提交并垂直居中，
  匹配列表与计数同步；匹配为空时显示 `No matching commits` 且不改变当前
  选中，Backspace/Delete/方向键等编辑行为正确；
* 按 commit message 搜索：不区分大小写的子串与空格分隔的多词（词序无关），
  自动跳到并居中匹配提交；前导 `#` 只按 hash 前缀查找（不命中 message），
  多匹配结果可继续用 Enter 导航；
* 多匹配时支持上一个/下一个循环导航，覆盖真实终端的多种编码：Enter /
  Shift+Enter（kitty CSI-u）、F3（SS3）、Shift+F3（xterm 与 kitty CSI-u）、
  Alt+F3（Meta ESC + SS3、xterm CSI 1;3R、kitty CSI-u）、Ctrl+J/K、
  Ctrl+N/P、方向键、鼠标点击 Prev/Next 按钮、点击匹配列表行与滚轮；
* 点击弹层外关闭；折叠 COMMITS 后点击查找入口会自动展开并显示弹层；
* 关闭弹层后 COMMITS 仍持有键盘焦点，可继续用方向键移动选中；
* Find Commit 弹层打开时，真实 bracketed paste、原始 Ctrl+V 与 CSI-u
  Ctrl+V 只更新查找查询并跳到匹配提交，绝不写入底层的 Source Control
  提交消息框。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/commit_graph_find_pty_test.py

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

CTRL_SHIFT_S = b"\x1b[115;6u"
CTRL_F = b"\x06"
ESC = b"\x1b"
ROWS = 50
COLS = 160


def git(ws: Path, *args: str, env_extra: dict[str, str] | None = None) -> str:
    env = os.environ.copy()
    env["GIT_CONFIG_NOSYSTEM"] = "1"
    env["HOME"] = str(ws / ".home")
    env.update(env_extra or {})
    return subprocess.run(
        ["git", "-c", "user.name=Test", "-c", "user.email=test@example.com", *args],
        cwd=ws,
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout


def commit_at(ws: Path, message: str, days_ago: int) -> str:
    """Create a commit whose commit date sorts deterministically by day."""
    ts = int(time.time()) - days_ago * 86400
    env = {
        "GIT_AUTHOR_DATE": f"{ts} +0000",
        "GIT_COMMITTER_DATE": f"{ts} +0000",
    }
    (ws / "f.txt").write_text(message + "\n")
    git(ws, "add", "f.txt", env_extra=env)
    git(ws, "commit", "-m", message, env_extra=env)
    return git(ws, "rev-parse", "HEAD").strip()


def git_log(ws: Path) -> list[tuple[str, str, str, str, int]]:
    """返回 `main` 上 `(完整 hash, summary, short hash, 作者, 提交时间)`，从新到旧。"""
    out = git(ws, "log", "--topo-order", "--format=%H%x1f%s%x1f%h%x1f%an%x1f%ct", "main")
    return [
        (parts[0], parts[1], parts[2], parts[3], int(parts[4]))
        for line in out.strip().splitlines()
        if line
        for parts in [line.split("\x1f")]
    ]


BEIJING_TZ = timezone(timedelta(hours=8))


def beijing_date_label(timestamp: int, now_timestamp: int) -> str:
    """按北京时间生成 COMMITS 行日期：当年 `M/D`，非当年 `YYYY/M/D`。"""
    then = datetime.fromtimestamp(timestamp, BEIJING_TZ)
    now = datetime.fromtimestamp(now_timestamp, BEIJING_TZ)
    if then.year == now.year:
        return f"{then.month}/{then.day}"
    return f"{then.year}/{then.month}/{then.day}"


def make_repo(ws: Path) -> None:
    """构造超过半屏高度的线性 main 仓库，并保证存在恰好两个同首字符的提交。"""
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    # 一个跨年提交（约 800 天前），用于验证非当年日期格式 `YYYY/M/D`。
    hashes = [commit_at(ws, "OLD_COMMIT", 800)]
    hashes.append(commit_at(ws, "BASE_COMMIT", 80))
    hashes.append(commit_at(ws, "MAIN_ONLY", 79))
    idx = 0
    while idx < 60:
        hashes.append(commit_at(ws, f"FILL_{idx}", 78 - idx))
        counts: dict[str, int] = {}
        for full in hashes:
            counts[full[0]] = counts.get(full[0], 0) + 1
        if idx + 1 >= 20 and any(n == 2 for n in counts.values()):
            return
        idx += 1
    raise AssertionError(f"造不出恰好两个同首字符的提交：{hashes}")


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 8.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def sidebar_geometry(lines: list[str]) -> tuple[int, int]:
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")
            right = line.index("\u2595", left + 1)
            if right - left > 8:
                return left, right
    raise AssertionError("找不到 SOURCE CONTROL 侧栏边界：\n" + "\n".join(lines))


def sidebar_rows(lines: list[str]) -> list[str]:
    left, right = sidebar_geometry(lines)
    return [line[left + 1 : right + 1] for line in lines]


def sidebar_commit_block(screen: str) -> str:
    """侧栏里提交消息框的内容（COMMIT 标题后到 Commit 按钮前）。"""
    rows = sidebar_rows(screen.splitlines())
    start = next(
        i
        for i, row in enumerate(rows)
        if "COMMIT" in row and "COMMITS" not in row and "SOURCE CONTROL" not in row
    )
    end = next(
        (i for i in range(start + 1, len(rows)) if "Commit" in rows[i]),
        len(rows),
    )
    return "\n".join(rows[start + 1 : end])


def message_box_y(tui: vt.RealCroftPty) -> int:
    """提交消息文本首行的屏幕行号（空占位符或已输入 KEEPMSG 均可）。"""
    lines = tui.screen_text().splitlines()
    rows = sidebar_rows(lines)
    for i, row in enumerate(rows):
        if "KEEPMSG" in row:
            return i
    for i, row in enumerate(rows):
        if "COMMIT" in row and "COMMITS" not in row and "SOURCE CONTROL" not in row:
            if i + 2 < len(rows):
                return i + 2
    raise AssertionError("找不到提交消息框：\n" + "\n".join(lines))


def header_info(tui: vt.RealCroftPty) -> tuple[int, int, int, int, str]:
    """返回 COMMITS 标题行 `(行, 过滤图标列, 查找列, 齿轮列, 行文本)`。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next((i for i, row in enumerate(rows) if "COMMITS" in row), None)
    assert header is not None, "找不到 COMMITS 标题：\n" + "\n".join(lines)
    local = rows[header][: right - left - 1]
    filtered = local.find("\u00a5")
    assert filtered >= 0, f"标题行没有过滤图标 `¥`：{local!r}"
    filter_x = left + 1 + filtered
    stripped = local.rstrip()
    gear_x = left + 1 + len(stripped) - 1
    find_x = gear_x - 2
    assert find_x > filter_x, f"查找图标应在过滤图标右侧：{local!r}"
    assert lines[header][find_x] != " ", f"查找入口列为空：{local!r}"
    assert lines[header][gear_x] != " ", f"齿轮列为空：{local!r}"
    return header, filter_x, find_x, gear_x, rows[header]


def click_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.35) -> None:
    tui.send(
        f"\x1b[<0;{col0 + 1};{row0 + 1}M\x1b[<0;{col0 + 1};{row0 + 1}m",
        settle=settle,
    )


def hover_cell(tui: vt.RealCroftPty, col0: int, row0: int, settle: float = 0.15) -> None:
    tui.send(f"\x1b[<35;{col0 + 1};{row0 + 1}M", settle=settle)


def wheel_cell(
    tui: vt.RealCroftPty, col0: int, row0: int, up: bool, settle: float = 0.3
) -> None:
    button = 64 if up else 65
    tui.send(f"\x1b[<{button};{col0 + 1};{row0 + 1}M", settle=settle)


def selected_graph_row(screen: str) -> str:
    """返回当前 COMMITS 选中行的侧栏文本（左侧边框被 `▎` 覆盖的行）。"""
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    for line in lines:
        if len(line) > left and line[left] == "\u258e":
            return line[left + 1 : right + 1]
    raise AssertionError("COMMITS 中找不到选中行（▎）：\n" + "\n".join(lines))


def selected_graph_y(screen: str) -> int:
    lines = screen.splitlines()
    left, _right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        if len(line) > left and line[left] == "\u258e":
            return y
    raise AssertionError("COMMITS 中找不到选中行（▎）：\n" + "\n".join(lines))


def popup_open(screen: str) -> bool:
    return any(" Find Commit " in line for line in screen.splitlines())


def popup_query(screen: str) -> str:
    """读取查找弹层输入行的查询文本（不含光标与边框）。"""
    lines = screen.splitlines()
    for line in lines:
        if "\u203a" in line:
            right = line.rfind("\u2595")
            body = line[line.index("\u203a") + 1 : right if right > 0 else len(line)]
            return body.strip()
    raise AssertionError("查找弹层中找不到输入行：\n" + screen)


def popup_selected_match(screen: str) -> str:
    """返回弹层匹配列表中带 `▌` 的行（弹层在侧栏右侧）。"""
    lines = screen.splitlines()
    left, right = sidebar_geometry(lines)
    for line in lines:
        suffix = line[right + 1 :] if len(line) > right else ""
        if "\u258c" in suffix:
            return suffix
    raise AssertionError("查找弹层匹配列表中找不到选中行（▌）：\n" + screen)


def wait_selected_short(
    tui: vt.RealCroftPty, short: str, what: str, timeout: float = 8.0
) -> str:
    def pred(screen: str) -> bool:
        try:
            return short in selected_graph_row(screen)
        except AssertionError:
            return False

    return wait_for(tui, pred, f"{what}：选中提交应包含短 hash {short!r}", timeout)


def wait_count(
    tui: vt.RealCroftPty,
    index: int,
    total: int,
    short: str,
    what: str,
    timeout: float = 8.0,
) -> str:
    want = f"{index + 1} / {total} match"

    def pred(screen: str) -> bool:
        if want not in screen:
            return False
        try:
            return short in selected_graph_row(screen)
        except AssertionError:
            return False

    return wait_for(tui, pred, f"{what}：应到第 {index + 1}/{total} 个匹配 ({short})", timeout)


def assert_centered(tui: vt.RealCroftPty, what: str) -> None:
    screen = tui.screen_text()
    lines = screen.splitlines()
    left, _right = sidebar_geometry(lines)
    rows = sidebar_rows(lines)
    header = next(i for i, row in enumerate(rows) if "COMMITS" in row)
    body_top = header + 1
    body_bottom = ROWS - 2
    y = selected_graph_y(screen)
    center = (body_top + body_bottom) / 2
    assert abs(y - center) <= 2, (
        f"{what}：选中行应滚动到 COMMITS 可见区垂直居中，实际 y={y}，"
        f"可见区 {body_top}..{body_bottom}，中心 {center}\n{screen}"
    )


def widen_sidebar(tui: vt.RealCroftPty, target_col1: int = 80) -> int:
    """抓住侧栏右边界拖动到更宽，返回新的侧栏右边界列。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_geometry(lines)
    seam1 = right + 2  # seam 列 0-based = right+1，转成 SGR 1-based
    row1 = 20
    tui.send(f"\x1b[<0;{seam1};{row1}M", settle=0.15)
    cur = seam1
    while cur < target_col1:
        cur = min(cur + 4, target_col1)
        tui.send(f"\x1b[<32;{cur};{row1}M", settle=0.04)
    tui.send(f"\x1b[<0;{target_col1};{row1}m", settle=0.35)
    wait_for(
        tui,
        lambda s: sidebar_geometry(s.splitlines())[1] > right + 10,
        "拖动侧栏右边界变宽",
    )
    return sidebar_geometry(tui.screen_text().splitlines())[1]


def click_popup_button(tui: vt.RealCroftPty, label: str) -> None:
    lines = tui.screen_text().splitlines()
    _left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        x = line.find(label, right + 1)
        if x >= 0:
            click_cell(tui, x + 2, y, settle=0.35)
            return
    raise AssertionError(f"查找弹层中找不到按钮 {label!r}：\n" + tui.screen_text())


def click_popup_match(tui: vt.RealCroftPty, short: str) -> None:
    lines = tui.screen_text().splitlines()
    _left, right = sidebar_geometry(lines)
    for y, line in enumerate(lines):
        x = line.find(short, right + 1)
        if x >= 0:
            click_cell(tui, x + 2, y, settle=0.35)
            return
    raise AssertionError(f"查找弹层中找不到匹配行 {short!r}：\n" + tui.screen_text())


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("COMMITS short hash column & Find Commit (hash/message) Real PTY test...")
    with tempfile.TemporaryDirectory(prefix="croft-commit-find-pty-") as ws_str:
        ws = Path(ws_str)
        make_repo(ws)
        log = git_log(ws)  # [(full, summary, short, author, ts)] 从新到旧
        base_short = next(e[2] for e in log if e[1] == "BASE_COMMIT")
        latest_full, latest_summary, latest_short, latest_author, latest_ts = log[0]
        old_full, old_summary, old_short, old_author, old_ts = next(
            e for e in log if e[1] == "OLD_COMMIT"
        )
        latest_date = beijing_date_label(latest_ts, int(time.time()))
        old_date = beijing_date_label(old_ts, int(time.time()))
        counts: dict[str, list[tuple[str, str, str, str, int]]] = {}
        for entry in log:
            counts.setdefault(entry[0][0], []).append(entry)
        prefix_char, prefix_matches = next(
            (ch, items) for ch, items in counts.items() if len(items) == 2
        )
        assert len(prefix_matches) == 2, prefix_matches
        main_full, _main_summary, main_short, _main_author, _main_ts = next(
            e for e in log if e[1] == "MAIN_ONLY"
        )
        print(
            f"repo: {len(log)} commits, latest={latest_short} ({latest_summary}) "
            f"date={latest_date}, old={old_short} date={old_date}, "
            f"base={base_short}, prefix {prefix_char!r} -> "
            f"{[m[2] for m in prefix_matches]}"
        )

        # 假 wl-paste：让真实 PTY 里的 Ctrl+V / Cmd+V 按键路径从受控剪贴板
        # 读取文本（croft 在 Linux 上依次尝试 wl-paste、xclip、xsel）。
        # 放在仓库之外的临时目录，避免 Git 在 Source Control 里显示未跟踪文件。
        clip_root = tempfile.TemporaryDirectory(prefix="croft-commit-find-clip-")
        clip_bin = Path(clip_root.name)
        clip_file = clip_bin / "clipboard.txt"
        clip_file.write_text("", encoding="utf-8")
        wl_paste = clip_bin / "wl-paste"
        wl_paste.write_text(f"#!/bin/sh\ncat '{clip_file}'\n", encoding="utf-8")
        wl_paste.chmod(0o755)

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config={"suppress_terminal_warning": True},
            env_overrides={"PATH": f"{clip_bin}:{os.environ.get('PATH', '')}"},
            rows=ROWS,
            cols=COLS,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("f.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.8)
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            tui.wait_contains("working tree", timeout=8.0)

            # --- 1) 默认侧栏宽度下每行显示提交人与短 commit 号列 ---
            lines = tui.screen_text().splitlines()
            left, right = sidebar_geometry(lines)
            rows = sidebar_rows(lines)
            header_row = next(i for i, row in enumerate(rows) if "COMMITS" in row)
            latest_row = next(
                row for row in rows[header_row + 1 :] if latest_summary in row
            )
            assert latest_author in latest_row, (
                f"COMMITS 行应显示 latest 的提交人 {latest_author!r}：{latest_row!r}"
            )
            assert latest_short in latest_row, (
                f"COMMITS 行应显示 latest 的短 commit 号 {latest_short!r}：{latest_row!r}"
            )
            assert (
                latest_row.index(latest_summary)
                < latest_row.index(latest_author)
                < latest_row.index(latest_short)
            ), f"默认宽度应显示 摘要 < 提交人 < 短 hash：{latest_row!r}"
            assert latest_date not in latest_row, (
                f"默认 32 列宽度下日期列应让位：{latest_row!r}"
            )
            assert "ago" not in latest_row, f"COMMITS 行不应再显示 ago：{latest_row!r}"
            print("default width shows summary < author < short hash OK")

            initial_header_y, filter_x, find_x, gear_x, header_text = header_info(tui)
            initial_bg = tui.cell_style(find_x, initial_header_y)[1]

            # --- 2) 拖宽侧栏后，摘要、提交人、short hash、日期四列全显示 ---
            widen_sidebar(tui)
            header_y, filter_x, find_x, gear_x, header_text = header_info(tui)
            lines = tui.screen_text().splitlines()
            rows = sidebar_rows(lines)
            header_row = next(i for i, row in enumerate(rows) if "COMMITS" in row)
            latest_row = next(
                row for row in rows[header_row + 1 :] if latest_summary in row
            )
            assert latest_author in latest_row and latest_short in latest_row, latest_row
            assert latest_date in latest_row, (
                f"宽侧栏下应显示北京时间日期 {latest_date!r}：{latest_row!r}"
            )
            assert "ago" not in latest_row, f"宽侧栏也不应显示 ago：{latest_row!r}"
            assert (
                latest_row.index(latest_summary)
                < latest_row.index(latest_author)
                < latest_row.index(latest_short)
                < latest_row.index(latest_date)
            ), (
                "宽侧栏应显示 摘要 < 提交人 < 短 hash < 日期："
                f"{latest_row!r}"
            )
            print("wide sidebar shows summary < author < short hash < date OK")

            # --- 2b) 非当年提交日期为 YYYY/M/D；Find Commit 列表同步日期 ---
            assert old_date.count("/") == 2, f"800 天前的提交应显示年月日：{old_date}"
            click_cell(tui, find_x, header_y, settle=0.45)
            wait_for(tui, popup_open, "打开弹层检查非当年日期")
            tui.send(b"OLD_COMMIT", settle=0.45)
            wait_count(tui, 0, 1, old_short, "查找 OLD_COMMIT")
            wait_for(
                tui,
                lambda s: old_summary in selected_graph_row(s),
                "查找 OLD_COMMIT 后选中旧提交",
            )
            old_row = selected_graph_row(tui.screen_text())
            assert old_author in old_row and old_short in old_row, old_row
            assert old_date in old_row, (
                f"非当年提交应显示日期 {old_date!r}：{old_row!r}"
            )
            assert (
                old_row.index(old_summary)
                < old_row.index(old_author)
                < old_row.index(old_short)
                < old_row.index(old_date)
            ), old_row
            match_row = popup_selected_match(tui.screen_text())
            assert old_short in match_row and old_date in match_row, (
                f"Find Commit 匹配列表应显示日期 {old_date!r}：{match_row!r}"
            )
            print("non-current-year date and Find Commit list date OK")
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭日期检查弹层")

            # --- 3) 查找入口 tooltip 与点击打开 ---
            hover_cell(tui, find_x, header_y)
            wait_for(
                tui,
                lambda s: "Find Commit (Ctrl+F)" in s,
                "悬浮查找入口显示 tooltip",
            )
            header_y, filter_x, find_x, gear_x, _ = header_info(tui)
            click_cell(tui, find_x, header_y, settle=0.45)
            wait_for(
                tui,
                lambda s: popup_open(s) and "Commit hash or message..." in s,
                "点击查找入口打开 Find Commit 弹层",
            )
            assert "↑ Prev" in tui.screen_text() and "↓ Next" in tui.screen_text()
            assert "Type a commit hash or message" in tui.screen_text()
            active_bg = tui.cell_style(find_x, header_y)[1]
            assert active_bg != initial_bg, (
                f"查找激活时标题行图标应蓝底高亮：initial={initial_bg}, active={active_bg}"
            )
            print("find icon tooltip, click-open popup and active highlight OK")

            # --- 4) 输入短 hash 自动跳到并居中匹配提交 ---
            tui.send(base_short.encode(), settle=0.25)
            wait_count(tui, 0, 1, base_short, "输入 BASE 短 hash")
            wait_for(
                tui,
                lambda s: "1 / 1 match" in s and base_short in popup_selected_match(s),
                "匹配列表选中 BASE",
            )
            assert "BASE_COMMIT" in selected_graph_row(tui.screen_text())
            assert_centered(tui, "输入短 hash 跳转 BASE")
            query = popup_query(tui.screen_text())
            assert query.startswith(base_short), (
                f"输入行应显示完整查询 {base_short!r}，实际 {query!r}"
            )
            print("typing short hash jumps to and centers matching commit OK")

            # --- 5) 无匹配不改变选中，编辑键恢复 ---
            for _ in range(len(base_short)):
                tui.send(b"\x7f", settle=0.08)
            wait_for(
                tui,
                lambda s: popup_open(s)
                and "Commit hash or message..." in s
                and "1 / 1 match" not in s,
                "Backspace 清空查询回到占位提示",
            )
            # 清空查询途中前缀收缩会按规则跳到当前前缀的首个匹配；空查询
            # 本身不再跳转，之后保持最后的位置。
            cleared_selection = selected_graph_row(tui.screen_text())
            tui.send(b"\x1b[3~", settle=0.2)  # Delete key (xterm)
            assert "Commit hash or message..." in tui.screen_text()
            assert selected_graph_row(tui.screen_text()) == cleared_selection
            tui.send(b"z", settle=0.25)
            wait_for(
                tui,
                lambda s: "No matching commits" in s and popup_open(s),
                "输入无匹配的 z 显示 No matching commits",
            )
            assert selected_graph_row(tui.screen_text()) == cleared_selection, (
                "无匹配时当前选中不应改变"
            )
            tui.send(b"\x7f", settle=0.3)
            wait_for(
                tui,
                lambda s: popup_open(s) and "Commit hash or message..." in s,
                "Backspace 删除 z 恢复空查询",
            )
            assert selected_graph_row(tui.screen_text()) == cleared_selection
            print("no-match keeps selection and backspace/delete edit query OK")

            # --- 6) 多匹配导航（# 限定仅 hash 前缀；两种真实终端编码）---
            hash_query = "#" + prefix_char
            tui.send(hash_query.encode(), settle=0.3)
            wait_count(
                tui,
                0,
                len(prefix_matches),
                prefix_matches[0][2],
                "输入 # 前缀强制 hash 匹配",
            )
            assert popup_query(tui.screen_text()).startswith(hash_query)
            cur = 0

            def step(seq: bytes, delta: int, label: str) -> None:
                nonlocal cur
                tui.send(seq, settle=0.28)
                cur = (cur + delta) % len(prefix_matches)
                wait_count(
                    tui,
                    cur,
                    len(prefix_matches),
                    prefix_matches[cur][2],
                    label,
                )
                assert prefix_matches[cur][2] in popup_selected_match(
                    tui.screen_text()
                ), f"{label}：弹层匹配列表未同步"

            step(b"\r", +1, "Enter 下一个")
            step(b"\x1b[13;2u", -1, "Shift+Enter（kitty CSI-u）上一个")
            step(b"\x1bOR", +1, "F3（SS3）下一个")
            step(b"\x1b[1;2R", -1, "Shift+F3（xterm CSI 1;2R）上一个")
            step(b"\x1b[57366;2u", -1, "Shift+F3（kitty CSI-u）上一个")
            step(b"\x1b\x1bOR", -1, "Alt+F3（Meta ESC+SS3）上一个")
            step(b"\x1b[1;3R", -1, "Alt+F3（xterm CSI 1;3R）上一个")
            step(b"\x1b[57366;3u", -1, "Alt+F3（kitty CSI-u）上一个")
            step(b"\x0a", +1, "Ctrl+J 下一个")
            step(b"\x0b", -1, "Ctrl+K 上一个")
            step(b"\x0e", +1, "Ctrl+N 下一个")
            step(b"\x10", -1, "Ctrl+P 上一个")
            step(b"\x1b[A", -1, "Up 上一个")
            step(b"\x1b[B", +1, "Down 下一个")
            step(b"\t", +1, "Tab 下一个")
            step(b"\x1b[Z", -1, "Shift+Tab 上一个")
            print("multi-match keyboard navigation across real encodings OK")

            # --- 7) 鼠标按钮、列表行点击与滚轮 ---
            assert popup_open(tui.screen_text())
            # 用一次 Next 按钮把当前位置前移，再验证 Prev/列表点击/滚轮。
            before_cur = cur
            click_popup_button(tui, "↓ Next")
            cur = (cur + 1) % len(prefix_matches)
            assert cur != before_cur
            wait_count(
                tui, cur, len(prefix_matches), prefix_matches[cur][2], "点击 Next 按钮"
            )
            click_popup_button(tui, "↑ Prev")
            cur = (cur - 1) % len(prefix_matches)
            wait_count(tui, cur, len(prefix_matches), prefix_matches[cur][2], "点击 Prev 按钮")
            other = (cur + 1) % len(prefix_matches)
            click_popup_match(tui, prefix_matches[other][2])
            cur = other
            wait_count(
                tui,
                cur,
                len(prefix_matches),
                prefix_matches[cur][2],
                "点击匹配列表行",
            )
            # 滚轮在弹层内切换匹配。
            lines = tui.screen_text().splitlines()
            _left, right = sidebar_geometry(lines)
            popup_line = next(
                i for i, line in enumerate(lines) if "\u258c" in line[right + 1 :]
            )
            wheel_cell(tui, right + 10, popup_line, up=False)
            cur = (cur + 1) % len(prefix_matches)
            wait_count(
                tui,
                cur,
                len(prefix_matches),
                prefix_matches[cur][2],
                "滚轮向下下一个匹配",
            )
            wheel_cell(tui, right + 10, popup_line, up=True)
            cur = (cur - 1) % len(prefix_matches)
            wait_count(
                tui,
                cur,
                len(prefix_matches),
                prefix_matches[cur][2],
                "滚轮向上上一个匹配",
            )
            print("popup Next/Prev buttons, list row click and wheel OK")

            # --- 8) Esc 关闭：图标恢复、COMITS 仍有键盘焦点 ---
            tui.send(ESC, settle=0.35)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭查找弹层")
            hover_cell(tui, 140, 5)
            tui.pump(0.2)
            restored_bg = tui.cell_style(find_x, header_y)[1]
            assert restored_bg == initial_bg, (
                f"关闭查找后图标背景应恢复：initial={initial_bg}, restored={restored_bg}"
            )
            # 焦点仍在 COMMITS：按 Up 移动选中行（从匹配提交移到上一个提交）。
            before_sel = selected_graph_row(tui.screen_text())
            tui.send(b"\x1b[A", settle=0.3)
            after_sel = selected_graph_row(tui.screen_text())
            assert after_sel != before_sel, (
                f"关闭弹层后 COMMITS 应仍持有键盘：前={before_sel!r} 后={after_sel!r}"
            )
            # 方向键移动选中后立即像鼠标点击一样打开该提交详情；后续步骤仍
            # 验证工作区查找/提交消息框，所以先 Esc 退出详情（详情态 Esc 只
            # 退出详情，不切回 Explorer）。
            wait_for(
                tui,
                lambda s: "Showing commit " in s,
                "关闭查找后 Up 移动选中立即打开详情（无需 Enter）",
            )
            tui.send(ESC, settle=0.35)
            wait_for(
                tui,
                lambda s: "Showing commit " not in s and "Showing working changes" in s,
                "Esc 退出方向键打开的详情回到工作区",
            )
            print("Esc closes popup, restores icon and keeps COMMITS keyboard focus OK")

            # --- 9) `/` 与 Ctrl+F 打开；完整 40 位 commit hash 查找 ---
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "按 / 打开查找弹层")
            tui.send(main_full.encode(), settle=0.5)
            wait_count(tui, 0, 1, main_short, "输入完整 40 位 hash")
            assert "MAIN_ONLY" in selected_graph_row(tui.screen_text())
            wait_for(
                tui,
                lambda s: main_short in popup_selected_match(s),
                "完整 hash 匹配列表显示 MAIN_ONLY",
            )
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭完整 hash 查找")
            tui.send(CTRL_F, settle=0.35)
            wait_for(tui, popup_open, "Ctrl+F 打开查找弹层")
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭 Ctrl+F 弹层")
            print("/ and Ctrl+F open, full 40-char hash finds commit OK")

            # --- 9b) 按 commit message 搜索（大小写不敏感、多词、子串）---
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "/ 打开查找弹层准备搜索 commit message")
            tui.send(b"MaIn OnLy", settle=0.5)
            wait_count(tui, 0, 1, main_short, "输入大小写混合的多词 message")
            wait_for(
                tui,
                lambda s: popup_query(s).startswith("MaIn OnLy")
                and "MAIN_ONLY" in selected_graph_row(s),
                "多词 message 搜索命中 MAIN_ONLY",
            )
            assert main_short in popup_selected_match(tui.screen_text())
            assert_centered(tui, "多词 message 搜索跳转 MAIN_ONLY")
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭多词 message 搜索弹层")

            expected_fill = [e for e in log if "fill_1" in e[1].lower()]
            assert len(expected_fill) >= 2, expected_fill
            fill_first = expected_fill[0][2]
            fill_second = expected_fill[1][2]
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "/ 再次打开查找弹层准备子串搜索")
            tui.send(b"fill_1", settle=0.5)
            wait_count(
                tui, 0, len(expected_fill), fill_first, "输入 message 子串 fill_1"
            )
            wait_for(
                tui,
                lambda s: f"1 / {len(expected_fill)} matches" in s
                and popup_query(s).startswith("fill_1"),
                "message 子串搜索计数与查询同步",
            )
            assert fill_first in popup_selected_match(tui.screen_text())
            tui.send(b"\r", settle=0.3)
            wait_count(
                tui,
                1,
                len(expected_fill),
                fill_second,
                "message 子串结果 Enter 下一个",
            )
            assert fill_second in popup_selected_match(tui.screen_text())
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭子串 message 搜索弹层")

            kept_selection = selected_graph_row(tui.screen_text())
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "/ 打开查找弹层准备验证 # 仅查 hash")
            tui.send(b"#main", settle=0.45)
            wait_for(
                tui,
                lambda s: popup_open(s) and "No matching commits" in s,
                "#main 只按 hash 前缀查找，不命中 commit message",
            )
            assert selected_graph_row(tui.screen_text()) == kept_selection, (
                "# 前缀无匹配时当前选中不应改变"
            )
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭 # 前缀验证弹层")
            print(
                "commit message search (case-insensitive, multi-word, substring, # hash-only) OK"
            )

            # --- 10) 点击弹层外关闭 ---
            header_y, _filter_x, find_x, _gear_x, _ = header_info(tui)
            click_cell(tui, find_x, header_y, settle=0.4)
            wait_for(tui, popup_open, "再次点击入口打开弹层")
            click_cell(tui, 150, 5, settle=0.4)
            wait_for(tui, lambda s: not popup_open(s), "点击弹层外关闭")
            print("click outside closes popup OK")

            # --- 11) 折叠 COMMITS 后点击查找入口：自动展开 ---
            header_y, _filter_x, find_x, _gear_x, header_local = header_info(tui)
            lines = tui.screen_text().splitlines()
            left, _right = sidebar_geometry(lines)
            title_x = left + 1 + lines[header_y][left + 1 :].find("COMMITS") + 2
            click_cell(tui, title_x, header_y, settle=0.35)
            wait_for(tui, lambda s: "working tree" not in s, "点击标题折叠 COMMITS")
            header_y, _filter_x, find_x, _gear_x, _ = header_info(tui)
            click_cell(tui, find_x, header_y, settle=0.45)
            wait_for(
                tui,
                lambda s: popup_open(s) and "working tree" in s,
                "折叠态点击查找入口自动展开 COMMITS 并打开弹层",
            )
            tui.send(ESC, settle=0.3)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭自动展开后的弹层")
            print("collapsed COMMITS expands when opening find popup OK")

            # --- 12) 提交消息框保护：bracketed paste 进入查找而非消息框 ---
            lines = tui.screen_text().splitlines()
            left, _right = sidebar_geometry(lines)
            click_cell(tui, left + 3, message_box_y(tui), settle=0.35)
            tui.send(b"KEEPMSG", settle=0.3)
            wait_for(
                tui,
                lambda s: "KEEPMSG" in sidebar_commit_block(s),
                "在提交消息框输入 KEEPMSG",
            )
            header_y, _filter_x, find_x, _gear_x, _ = header_info(tui)
            click_cell(tui, find_x, header_y, settle=0.45)
            wait_for(tui, popup_open, "bracketed paste 前点击查找入口打开弹层")
            tui.send(
                b"\x1b[200~" + base_short.encode("utf-8") + b"\n\t\x1b[201~",
                settle=0.5,
            )
            wait_count(tui, 0, 1, base_short, "bracketed paste 短 hash 跳到 BASE")
            wait_for(
                tui,
                lambda s: popup_query(s).startswith(base_short)
                and "BASE_COMMIT" in selected_graph_row(s),
                "bracketed paste 过滤控制字符后写入查询并跳到 BASE_COMMIT",
            )
            msg_block = sidebar_commit_block(tui.screen_text())
            assert base_short not in msg_block, (
                f"bracketed paste 不应写入提交消息框：{msg_block!r}"
            )
            tui.send(ESC, settle=0.35)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭括弧粘贴查找弹层")
            msg_block = sidebar_commit_block(tui.screen_text())
            assert "KEEPMSG" in msg_block and base_short not in msg_block, (
                f"关闭弹层后提交消息框应保持原内容：{msg_block!r}"
            )
            print(
                "bracketed paste enters Find Commit without touching commit message OK"
            )

            # --- 13) Cmd/Ctrl+V 按键粘贴路径：原始 0x16 与 CSI-u ---
            clip_file.write_text(main_full, encoding="utf-8")
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "/ 打开查找弹层准备原始 Ctrl+V")
            tui.send(b"\x16", settle=0.5)
            wait_count(tui, 0, 1, main_short, "原始 Ctrl+V 粘贴完整 hash 跳到 MAIN")
            wait_for(
                tui,
                lambda s: main_full in popup_query(s)
                and "MAIN_ONLY" in selected_graph_row(s),
                "原始 Ctrl+V 将完整 40 位 hash 写入查询并跳到 MAIN_ONLY",
            )
            msg_block = sidebar_commit_block(tui.screen_text())
            assert main_short not in msg_block, (
                f"原始 Ctrl+V 粘贴不应写入提交消息框：{msg_block!r}"
            )
            tui.send(ESC, settle=0.35)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭 Ctrl+V 查找弹层")

            clip_file.write_text(base_short, encoding="utf-8")
            tui.send(b"/", settle=0.35)
            wait_for(tui, popup_open, "/ 打开查找弹层准备 CSI-u Ctrl+V")
            tui.send(b"\x1b[118;5u", settle=0.5)
            wait_count(tui, 0, 1, base_short, "CSI-u Ctrl+V 粘贴短 hash 跳到 BASE")
            wait_for(
                tui,
                lambda s: popup_query(s).startswith(base_short)
                and "BASE_COMMIT" in selected_graph_row(s),
                "CSI-u Ctrl+V 将短 hash 写入查询并跳到 BASE_COMMIT",
            )
            msg_block = sidebar_commit_block(tui.screen_text())
            assert base_short not in msg_block, (
                f"CSI-u Ctrl+V 粘贴不应写入提交消息框：{msg_block!r}"
            )
            tui.send(ESC, settle=0.35)
            wait_for(tui, lambda s: not popup_open(s), "Esc 关闭 CSI-u 查找弹层")
            msg_block = sidebar_commit_block(tui.screen_text())
            assert "KEEPMSG" in msg_block and main_short not in msg_block, (
                f"按键粘贴后提交消息框应保持 KEEPMSG：{msg_block!r}"
            )
            print(
                "raw Ctrl+V and CSI-u Ctrl+V enter Find Commit without touching "
                "commit message OK"
            )

            print("ALL COMMITS FIND REAL PTY CHECKS PASSED")
        finally:
            tui.close()
            clip_root.cleanup()


if __name__ == "__main__":
    run()
