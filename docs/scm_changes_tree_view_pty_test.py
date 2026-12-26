#!/usr/bin/env python3
"""Source Control CHANGES 平铺 / tree 显示方式切换的真实 PTY 测试。

在真实伪终端中运行最新构建的 croft 二进制，按真实用户操作路径验证：

* CHANGES 标题行右侧追加显示方式切换图标（位于 `↑` / `↓` 左侧；图标表示
  点击后的目标视图：平铺显示 tree 图标 `T`，tree 显示平铺图标 `F`），
  hover 显示 `Switch CHANGES to tree view` / `Switch CHANGES to flat list`；
* 点击图标在平铺与 tree 间切换：平铺每文件一行并带目录后缀；tree 按目录
  嵌套缩进、目录行在前（`docs` → `guide` → `intro.md`，`src` → `app` →
  `main.rs`），文件行不再显示目录后缀；
* tree 下鼠标点击目录行折叠/展开（只影响该 section 的目录），折叠后子树
  组件消失、展开恢复；未跟踪目录条目（`notes/`）在 tree 下显示为 `notes`；
* tree 下键盘 `Up` / `Down` 经过目录与文件行，`Enter` 在目录行折叠/展开、
  在文件行打开 diff，`Left` / `Right` 折叠/展开选中目录；`t` 在列表焦点
  切换显示方式，平铺与 tree 互相折算出选中的文件/目录；折叠整个 section /
  详情 CHANGES 后，隐藏的目录不响应 `Enter`；
* 平铺 ↔ tree 切换后 `F2` / `F3` 按当前显示方式切换 diff：tree 下按目录树
  深度优先显示顺序（`docs/guide/intro.md` → `docs/README.md` →
  `src/app/main.rs` → `root.txt`）而不是平铺路径顺序，反向亦同；
* 历史详情态（点击 COMMITS 中的 commit）的 CHANGES 标题行同样绘制切换
  图标并跟随同一显示方式：tree 下按目录展示，点击可切回平铺、再切回
  tree，目录折叠/展开正常；详情 tree 下 `F2` / `F3` 与跨文件 hunk 跳转
  （`Alt+Down` / `Alt+Up`）也按详情目录树顺序（`intro.md` → `README.md`
  → `main.rs` → `root.txt` 及反向）；退出详情后工作区保持该显示方式；
* 窄侧栏（标题宽度 12..15 列）保留 `↑` / `↓`，不画切换图标；更窄时三个
  按钮都不画（由单元测试覆盖，PTY 覆盖主要用户路径）。

用法（在仓库根目录，先构建最新二进制）：
    cargo build --bin croft
    python3 docs/scm_changes_tree_view_pty_test.py

可用 `CROFT_BIN` 指定二进制。
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402
import commit_compare_pty_test as cc  # noqa: E402

CTRL_SHIFT_S = b"\x1b[115;6u"
F2_SS3 = b"\x1bOQ"
F3_SS3 = b"\x1bOR"
ALT_DOWN = b"\x1b[1;3B"  # xterm Alt+Down（下一个 hunk / 跨文件）
ALT_UP = b"\x1b[1;3A"  # xterm Alt+Up（上一个 hunk / 跨文件）
HOVER_DELAY = 1.0
FLAT_ICON = "F"  # F 表示平铺（Flat；tree 模式下按钮画它，点击切回平铺）
TREE_ICON = "T"  # T 表示 tree（平铺模式下按钮画它，点击切到 tree）
ARROW_UP = "\u2191"
ARROW_DOWN = "\u2193"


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


def make_repo(ws: Path) -> Path:
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    files = {
        "root.txt": "root\n",
        "docs/README.md": "# readme\n",
        "docs/guide/intro.md": "intro\n",
        "src/app/main.rs": "fn main() {}\n",
    }
    for rel, text in files.items():
        p = ws / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    git(ws, "add", "-A")
    git(ws, "commit", "-m", "base commit")
    # Staged：只放一个根文件，方便键盘从第一行开始预期路径。
    (ws / "staged.txt").write_text("staged\n")
    git(ws, "add", "staged.txt")
    # Changes：多级目录修改。
    for rel in ("root.txt", "docs/README.md", "docs/guide/intro.md", "src/app/main.rs"):
        p = ws / rel
        p.write_text(p.read_text() + "working\n")
    # Untracked：一个根文件与一个整目录条目（git 报告 notes/）。
    (ws / "extra.txt").write_text("extra\n")
    (ws / "notes").mkdir()
    (ws / "notes" / "todo.txt").write_text("todo\n")
    return ws / "root.txt"


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 10.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"等待超时：{what}\n当前屏幕：\n{last}")


def lines_rows(tui: vt.RealCroftPty) -> list[str]:
    return tui.screen_text().splitlines()


def sidebar_bounds(tui: vt.RealCroftPty) -> tuple[int, int]:
    return cc.sidebar_bounds(lines_rows(tui))


def row_text(tui: vt.RealCroftPty, y0: int) -> str:
    left, right = sidebar_bounds(tui)
    return tui.screen_text().splitlines()[y0][left : right + 1]


def find_row(
    tui: vt.RealCroftPty,
    needle: str,
    y_start: int = 0,
    y_end: int | None = None,
) -> tuple[int, int] | None:
    """在侧栏范围内找含 needle 的行；返回 0-based (y, 行内列 0-based)。"""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_bounds(tui)
    if y_end is None:
        y_end = len(lines)
    for y in range(max(y_start, 0), min(y_end, len(lines))):
        seg = lines[y][left : right + 1]
        idx = seg.find(needle)
        if idx >= 0:
            return y, idx
    return None


def find_section(tui: vt.RealCroftPty, label: str, exclude: str = "") -> int:
    lines = tui.screen_text().splitlines()
    left, right = sidebar_bounds(tui)
    for y, line in enumerate(lines):
        seg = line[left : right + 1]
        if label in seg and (not exclude or exclude not in seg):
            return y
    raise AssertionError(f"侧栏找不到 {label!r}：\n" + tui.screen_text())


def click_cell(tui: vt.RealCroftPty, col1: int, row1: int, settle: float = 0.45) -> None:
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=settle)


def hover_cell(tui: vt.RealCroftPty, col1: int, row1: int) -> None:
    tui.send(f"\x1b[<35;{col1};{row1}M", settle=0.05)
    time.sleep(HOVER_DELAY)
    tui.pump(0.2)


def clear_tooltip(tui: vt.RealCroftPty) -> None:
    tui.send(f"\x1b[<35;{tui.cols - 12};9M", settle=0.35)


def assert_tooltip(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    screen = wait_for(tui, lambda s: needle in s, what, timeout=4.0)
    assert needle in screen, f"{what} 未出现在屏幕上：\n{screen}"
    clear_tooltip(tui)


def header_row(tui: vt.RealCroftPty) -> int:
    return find_section(tui, "CHANGES", "STAGED")


def header_buttons(tui: vt.RealCroftPty) -> dict[str, tuple[int, int]]:
    """CHANGES 标题行右侧按钮坐标（1-based col、row）与当前图标字符。"""
    y = header_row(tui)
    left, right = sidebar_bounds(tui)
    lines = tui.screen_text().splitlines()
    row = lines[y]
    found: dict[str, tuple[int, int]] = {}
    for glyph, name in ((ARROW_UP, "prev"), (ARROW_DOWN, "next")):
        for x in range(right, left - 1, -1):
            if row[x] == glyph:
                found[name] = (x + 1, y + 1)
                break
    for glyph, name in ((FLAT_ICON, "flat_icon"), (TREE_ICON, "tree_icon")):
        for x in range(right, left - 1, -1):
            if row[x] == glyph:
                # 排除最左侧的 section 折叠箭头（在 x=left+1 附近）
                if x > left + 3:
                    found[name] = (x + 1, y + 1)
                    break
    return found


def header_view_icon(tui: vt.RealCroftPty) -> str:
    y = header_row(tui)
    left, right = sidebar_bounds(tui)
    row = tui.screen_text().splitlines()[y]
    for x in range(right, left + 3, -1):
        if row[x] in (FLAT_ICON, TREE_ICON):
            return row[x]
    raise AssertionError(f"CHANGES 标题行找不到显示方式图标：\n{row}")


def header_toggle_cell(tui: vt.RealCroftPty) -> tuple[int, int]:
    """点击 CHANGES 标题行显示方式切换图标（1-based col, row）。"""
    y = header_row(tui)
    left, right = sidebar_bounds(tui)
    row = tui.screen_text().splitlines()[y]
    for x in range(right, left + 3, -1):
        if row[x] in (FLAT_ICON, TREE_ICON):
            return x + 1, y + 1
    raise AssertionError(f"CHANGES 标题行找不到显示方式图标：\n{row}")


def click_header_toggle(tui: vt.RealCroftPty, settle: float = 0.5) -> None:
    col, row = header_toggle_cell(tui)
    click_cell(tui, col, row, settle=settle)


def click_changes_header_title(tui: vt.RealCroftPty, settle: float = 0.5) -> None:
    """点击 CHANGES 标题行左侧文本（避开右侧按钮），折叠/展开整个 section。"""
    y = header_row(tui)
    left, _ = sidebar_bounds(tui)
    click_cell(tui, left + 3, y + 1, settle=settle)


def wait_flat(tui: vt.RealCroftPty, what: str) -> None:
    # 按钮画的是目标视图：当前平铺时显示 tree 图标 T。
    wait_for(tui, lambda s: header_view_icon(tui) == TREE_ICON, what)


def wait_tree(tui: vt.RealCroftPty, what: str) -> None:
    # 当前 tree 时显示平铺图标 F。
    wait_for(tui, lambda s: header_view_icon(tui) == FLAT_ICON, what)


def in_changes_rows(tui: vt.RealCroftPty) -> tuple[int, int]:
    """CHANGES 区域（标题行之后、下一 section / COMMITS 之前）的 0-based 行区间。"""
    ch = header_row(tui)
    lines = tui.screen_text().splitlines()
    left, right = sidebar_bounds(tui)
    end = len(lines)
    for y in range(ch + 1, len(lines)):
        seg = lines[y][left : right + 1]
        stripped = seg.strip()
        if not stripped:
            continue
        if (
            "UNTRACKED" in seg
            or "STAGED CHANGES" in seg
            or "COMMITS" in seg
        ):
            end = y
            break
    return ch + 1, end


def find_in_changes(tui: vt.RealCroftPty, needle: str) -> tuple[int, int] | None:
    start, end = in_changes_rows(tui)
    return find_row(tui, needle, start, end)


def change_file_cell(tui: vt.RealCroftPty, name: str) -> tuple[int, int]:
    hit = find_in_changes(tui, name)
    assert hit, f"CHANGES 区域找不到文件 {name!r}：\n{tui.screen_text()}"
    y, idx = hit
    left, _ = sidebar_bounds(tui)
    return left + idx + 1, y + 1


def diff_header(tui: vt.RealCroftPty) -> str:
    lines = lines_rows(tui)
    return lines[2] if len(lines) > 2 else ""


def wait_diff_header(tui: vt.RealCroftPty, needle: str, what: str, timeout: float = 8.0) -> str:
    return wait_for(
        tui,
        lambda s: len(s.splitlines()) > 2 and needle in s.splitlines()[2],
        what,
        timeout,
    )


def open_source_control(tui: vt.RealCroftPty) -> None:
    tui.wait_ready("NORMAL", timeout=8.0)
    tui.send(CTRL_SHIFT_S, settle=0.8)
    tui.wait_contains("SOURCE CONTROL", timeout=5.0)
    tui.wait_contains("CHANGES", timeout=8.0)
    tui.wait_contains("staged.txt", timeout=8.0)
    tui.wait_contains("intro.md", timeout=8.0)
    tui.wait_contains("COMMITS", timeout=8.0)
    tui.wait_contains("base commit", timeout=8.0)
    tui.pump(0.4)


def assert_tree_layout(
    tui: vt.RealCroftPty, where: str, check_notes: bool = True
) -> None:
    """断言当前是 tree 布局：目录行 + 文件按层级缩进，无平铺目录后缀。

    历史详情只渲染提交内的文件，没有工作区 UNTRACKED 的 notes 行，
    详情调用时传 check_notes=False。
    """
    docs = find_in_changes(tui, "docs")
    guide = find_in_changes(tui, "guide")
    intro = find_in_changes(tui, "intro.md")
    readme = find_in_changes(tui, "README.md")
    src = find_in_changes(tui, "src")
    app = find_in_changes(tui, "app")
    main = find_in_changes(tui, "main.rs")
    for name, hit in (
        ("docs", docs),
        ("guide", guide),
        ("intro.md", intro),
        ("README.md", readme),
        ("src", src),
        ("app", app),
        ("main.rs", main),
    ):
        assert hit, f"{where}：CHANGES 区域缺少 tree 行 {name!r}：\n{tui.screen_text()}"
    # 目录名在行内、且文件名与同级目录名对齐；子层名字列更靠右。
    yd, xd = docs
    yg, xg = guide
    yi, xi = intro
    yr, xr = readme
    ys, xs = src
    ya, xa = app
    ym, xm = main
    assert xg > xd, f"{where}：guide 应缩进在 docs 内（{xg} <= {xd}）"
    assert xi > xg, f"{where}：intro.md 应缩进在 guide 内（{xi} <= {xg}）"
    assert xr > xd and xr < xi, f"{where}：README.md 缩进应介于 docs 与 intro.md 之间"
    assert xa > xs, f"{where}：app 应缩进在 src 内（{xa} <= {xs}）"
    assert xm > xa, f"{where}：main.rs 应缩进在 app 内（{xm} <= {xa}）"
    # 行顺序：docs 在 guide 上方（此前）... 按屏幕 y 递增。
    assert yd < yg < yi < yr < ys < ya < ym, (
        f"{where}：tree 行顺序异常 docs={yd} guide={yg} intro={yi} "
        f"readme={yr} src={ys} app={ya} main={ym}"
    )
    # tree 文件行只显示文件名，不带平铺的目录后缀。
    intro_row = row_text(tui, yi)
    assert "docs/guide" not in intro_row, f"{where}：tree 文件行不应带目录后缀：{intro_row!r}"
    readme_row = row_text(tui, yr)
    assert "docs/README.md" not in readme_row and "docs" not in readme_row, (
        f"{where}：tree 文件行不应带目录后缀：{readme_row!r}"
    )
    if check_notes:
        # 未跟踪目录条目 notes/ 在 tree 下显示为 notes（无尾部 /）。
        notes = find_row(tui, "notes")
        assert notes is not None, (
            f"{where}：找不到未跟踪目录条目 notes：\n{tui.screen_text()}"
        )
        assert "/" not in row_text(tui, notes[0]), (
            f"{where}：tree 下 notes 目录条目不应带尾部斜杠：{row_text(tui, notes[0])!r}"
        )


def assert_flat_layout(tui: vt.RealCroftPty, where: str) -> None:
    """断言当前是平铺布局：intro.md 与目录后缀 docs/guide 在同一行。"""
    intro = change_file_cell(tui, "intro.md")
    row = row_text(tui, intro[1] - 1)
    assert "docs/guide/intro.md" in row or (
        "intro.md" in row and "docs/guide" in row
    ), f"{where}：平铺行应带目录路径：{row!r}"
    # 没有独立的 docs/guide 目录行（intro.md 行以外没有只含 docs 的行）。
    start, end = in_changes_rows(tui)
    for y in range(start, end):
        seg = row_text(tui, y)
        if "docs" in seg and "intro.md" not in seg and "README.md" not in seg:
            raise AssertionError(f"{where}：平铺模式不应出现目录行：{seg!r}")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control CHANGES 平铺 / tree 显示方式切换真实 PTY 测试...")
    with tempfile.TemporaryDirectory(prefix="croft-changes-tree-pty-") as ws_str:
        ws = Path(ws_str)
        open_file = make_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=open_file,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=48,
            cols=170,
            zen=False,
        )
        try:
            open_source_control(tui)

            # 1. 默认平铺：CHANGES 标题行有三个按钮（T ↑ ↓，按钮指向 tree），
            #    hover 提示切到 tree。
            buttons = header_buttons(tui)
            assert "tree_icon" in buttons, (
                f"默认平铺应在 CHANGES 标题行画 T 图标：\n{tui.screen_text()}"
            )
            assert "prev" in buttons and "next" in buttons, (
                f"CHANGES 标题行应同时画 ↑ ↓：\n{tui.screen_text()}"
            )
            assert (
                buttons["tree_icon"][0] < buttons["prev"][0] < buttons["next"][0]
            ), f"图标应位于 ↑ ↓ 左侧：{buttons}"
            assert_flat_layout(tui, "默认平铺")
            hover_cell(tui, *buttons["tree_icon"])
            assert_tooltip(tui, "Switch CHANGES to tree view", "平铺图标 hover tip")

            # 2. 点击图标切到 tree：图标变平铺图标 F，目录行 + 缩进文件。
            click_header_toggle(tui)
            wait_tree(tui, "点击图标切到 tree")
            assert_tree_layout(tui, "tree 模式")
            toggle = header_toggle_cell(tui)
            hover_cell(tui, *toggle)
            assert_tooltip(tui, "Switch CHANGES to flat list", "tree 图标 hover tip")

            # 3. 鼠标折叠/展开 docs 目录（只影响 CHANGES section，不动 STAGED/UNTRACKED）。
            docs = find_in_changes(tui, "docs")
            assert docs is not None, "tree 模式找不到 docs 目录行"
            left, _ = sidebar_bounds(tui)
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "点击 docs 折叠后 intro.md 隐藏",
            )
            assert find_in_changes(tui, "README.md") is None, "折叠 docs 后 README.md 也应隐藏"
            assert find_in_changes(tui, "main.rs") is not None, "折叠 docs 不应隐藏 src 树"
            assert find_row(tui, "staged.txt", *in_changes_rows(tui)) or "staged.txt" in tui.screen_text()
            docs = find_in_changes(tui, "docs")
            assert docs is not None, "折叠后 docs 目录行仍在"
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "再次点击 docs 展开后 intro.md 重现",
            )
            # 折叠子目录 guide：intro.md 隐藏但 README.md 保留。
            guide = find_in_changes(tui, "guide")
            assert guide is not None, "tree 模式找不到 guide 目录行"
            click_cell(tui, left + guide[1] + 1, guide[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "点击 guide 折叠后 intro.md 隐藏",
            )
            assert find_in_changes(tui, "README.md") is not None, "折叠 guide 不应隐藏 README.md"
            guide = find_in_changes(tui, "guide")
            assert guide is not None
            click_cell(tui, left + guide[1] + 1, guide[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "再次点击 guide 展开后 intro.md 重现",
            )

            # 3b. 选中 docs 目录后折叠整个 CHANGES section：隐藏的目录行
            #     不响应 Enter（不会改变 docs 的折叠状态），展开后仍展开。
            docs = find_in_changes(tui, "docs")
            assert docs is not None
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)  # 选中 docs 并折叠
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "选中 docs 折叠",
            )
            docs = find_in_changes(tui, "docs")
            assert docs is not None
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)  # 再次点击展开（保持选中）
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "再次点击 docs 展开并保持选中",
            )
            click_changes_header_title(tui)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "点击 CHANGES 标题折叠整个 section",
            )
            tui.send(b"\r", settle=0.4)  # 隐藏的目录行按 Enter 不应切换折叠
            click_changes_header_title(tui)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "再次点击 CHANGES 标题展开后 docs 仍展开",
            )

            # 4. 键盘：目录行 Enter 折叠/展开、Right/Left、Down 到文件 Enter 打开 diff。
            docs = find_in_changes(tui, "docs")
            assert docs is not None
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)  # 选中 docs 并折叠
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "鼠标选中 docs 折叠",
            )
            tui.send(b"\r", settle=0.4)  # Enter 展开
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "Enter 展开 docs",
            )
            tui.send(b"\r", settle=0.4)  # 再 Enter 折叠
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "Enter 折叠 docs",
            )
            tui.send(b"\x1b[C", settle=0.4)  # Right 展开
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "Right 展开 docs",
            )
            tui.send(b"\x1b[D", settle=0.4)  # Left 折叠
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "Left 折叠 docs",
            )
            tui.send(b"\x1b[C", settle=0.4)  # Right 展开，保持选中 docs
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "Right 再次展开 docs",
            )
            # Down 到 guide，Enter 折叠子目录（验证上下移动经过目录行）。
            tui.send(b"\x1b[B", settle=0.35)
            tui.send(b"\r", settle=0.4)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None
                and find_in_changes(tui, "README.md") is not None,
                "Down 到 guide 后 Enter 折叠 guide",
            )
            tui.send(b"\x1b[C", settle=0.4)  # 展开 guide
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "Right 展开 guide",
            )
            tui.send(b"\x1b[B", settle=0.35)  # Down 到 intro.md 文件行
            tui.send(b"\r", settle=0.6)  # Enter 打开文件 diff
            wait_diff_header(tui, "intro.md (HEAD)", "tree 文件行 Enter 打开 intro.md diff")
            assert "(HEAD)" in diff_header(tui), diff_header(tui)

            # 5. tree 模式下 F2/F3 按 tree 的显示顺序切换文件：
            #    docs/guide/intro.md -> docs/README.md（同目录文件在子目录之后）
            #    -> src/app/main.rs -> root.txt；不是平铺路径顺序（平铺从
            #    docs/guide/intro.md 会直接跳到 root.txt）。
            tui.send(F3_SS3, settle=0.5)
            wait_diff_header(
                tui,
                "README.md (HEAD)",
                "tree 下 F3 应到 tree 顺序下一个 README.md（不是平铺的 root.txt）",
            )
            tui.send(F3_SS3, settle=0.5)
            wait_diff_header(
                tui,
                "main.rs (HEAD)",
                "tree 下 F3 应到 src/app/main.rs",
            )
            tui.send(F3_SS3, settle=0.5)
            wait_diff_header(tui, "root.txt (HEAD)", "tree 下 F3 应到 root.txt")
            tui.send(F2_SS3, settle=0.5)
            wait_diff_header(tui, "main.rs (HEAD)", "tree 下 F2 回到 main.rs")
            tui.send(F2_SS3, settle=0.5)
            wait_diff_header(tui, "README.md (HEAD)", "tree 下 F2 回到 README.md")
            tui.send(F2_SS3, settle=0.5)
            wait_diff_header(tui, "intro.md (HEAD)", "tree 下 F2 回到 intro.md")

            # 6. 列表焦点按 `t` 切换：先点目录行把焦点放回列表并选中 docs。
            tui.send(b"\x1b", settle=0.2)  # 若在只读 diff 中无副作用
            docs = find_in_changes(tui, "docs")
            assert docs is not None
            click_cell(tui, left + docs[1] + 1, docs[0] + 1)  # 折叠 docs 并选中
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "选中 docs 折叠",
            )
            tui.send(b"t", settle=0.5)
            wait_flat(tui, "列表焦点按 t 切回平铺")
            assert_flat_layout(tui, "t 切回平铺")
            # 选中的目录折算为目录下第一个文件（docs/README.md），Enter 打开它。
            tui.send(b"\r", settle=0.6)
            wait_diff_header(tui, "README.md (HEAD)", "目录折算选中文件后 Enter 打开 diff")
            # 再点 SOURCE CONTROL 标题回到侧栏，按 t 切回 tree。
            hit = find_row(tui, "SOURCE CONTROL", 0, 8)
            assert hit is not None
            click_cell(tui, left + hit[1] + 2, hit[0] + 1, settle=0.4)
            # 点击 docs 行已设 keys=List；打开 README diff 与点击 SOURCE
            # CONTROL 标题都不会改回 Message，直接按 t 即可（不能先 Tab，
            # 否则焦点会从 List 跳到 Commits，t 不生效）。
            tui.send(b"t", settle=0.5)
            wait_tree(tui, "列表焦点按 t 切到 tree")
            assert_tree_layout(tui, "t 切到 tree")

            # 7. 历史详情：tree 模式跟随到详情 CHANGES；图标切换、F2/F3 与
            #    跨文件 hunk 顺序、目录折叠均可用。
            base_hit = find_row(tui, "base commit", 0, len(lines_rows(tui)))
            assert base_hit is not None, "找不到 COMMITS 中的 base commit 行"
            click_cell(tui, left + base_hit[1] + 2, base_hit[0] + 1, settle=0.8)
            wait_for(
                tui,
                lambda s: find_row(tui, "staged.txt") is None
                and find_row(tui, "intro.md") is not None,
                "点击 base commit 进入历史详情",
            )
            wait_for(
                tui,
                lambda s: header_view_icon(tui) == FLAT_ICON,
                "历史详情 CHANGES 保持 tree 模式",
            )
            assert_tree_layout(tui, "历史详情 tree", check_notes=False)
            click_header_toggle(tui)
            wait_flat(tui, "详情点击图标切回平铺")
            assert_flat_layout(tui, "历史详情平铺")
            click_header_toggle(tui)
            wait_tree(tui, "详情再次点击切回 tree")
            assert_tree_layout(tui, "历史详情 tree 恢复", check_notes=False)

            # 7b. 详情 tree 下 F2/F3 按详情目录树顺序切换文件：
            #     intro.md -> README.md -> main.rs -> root.txt 及反向。
            intro_cell = change_file_cell(tui, "intro.md")
            click_cell(tui, *intro_cell, settle=0.8)
            wait_diff_header(tui, "intro.md @", "详情 tree 点击 intro.md 打开只读 diff")
            for expected, what in (
                ("README.md @", "详情 F3 应到 tree 顺序下一个 README.md（不是平铺 root.txt）"),
                ("main.rs @", "详情 F3 应到 main.rs"),
                ("root.txt @", "详情 F3 应到 root.txt"),
            ):
                tui.send(F3_SS3, settle=0.6)
                wait_diff_header(tui, expected, what)
            for expected, what in (
                ("main.rs @", "详情 F2 回到 main.rs"),
                ("README.md @", "详情 F2 回到 README.md"),
                ("intro.md @", "详情 F2 回到 intro.md"),
            ):
                tui.send(F2_SS3, settle=0.6)
                wait_diff_header(tui, expected, what)

            # 7c. 跨文件 hunk 跳转：intro.md 只有 1 个 hunk，Alt+Down 越过
            #     末尾应到 tree 顺序下一个 README.md（平铺顺序会是 root.txt）。
            #     首次按键可能只把当前未定位的 diff 定位到首个 hunk，最多
            #     按 3 次；任何一次出现 root.txt 都说明用了平铺顺序。
            reached = False
            for _ in range(3):
                tui.send(ALT_DOWN, settle=0.6)
                hdr = diff_header(tui)
                assert "root.txt @" not in hdr, (
                    f"详情 tree 跨文件 hunk 跳转按平铺顺序到了 root.txt：{hdr!r}"
                )
                if "README.md @" in hdr:
                    reached = True
                    break
            assert reached, (
                f"详情 tree 跨文件 hunk 跳转未到达 README.md：{diff_header(tui)!r}"
            )
            reached = False
            for _ in range(3):
                tui.send(ALT_UP, settle=0.6)
                hdr = diff_header(tui)
                assert "root.txt @" not in hdr, (
                    f"详情 tree 跨文件 hunk 反向跳转不应出现 root.txt：{hdr!r}"
                )
                if "intro.md @" in hdr:
                    reached = True
                    break
            assert reached, (
                f"详情 tree 跨文件 hunk 反向跳转未回到 intro.md：{diff_header(tui)!r}"
            )

            # 7d. 详情 tree 目录折叠：选中 docs 折叠/展开，再折叠整个
            #     CHANGES 区域验证隐藏目录不响应 Enter。
            ddocs = find_in_changes(tui, "docs")
            assert ddocs is not None
            click_cell(tui, left + ddocs[1] + 1, ddocs[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "详情 tree 点击 docs 折叠",
            )
            assert find_in_changes(tui, "README.md") is None
            assert find_in_changes(tui, "main.rs") is not None
            ddocs = find_in_changes(tui, "docs")
            assert ddocs is not None
            click_cell(tui, left + ddocs[1] + 1, ddocs[0] + 1)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "详情 tree 再次点击 docs 展开",
            )
            click_changes_header_title(tui)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is None,
                "详情点击 CHANGES 标题折叠整个区域",
            )
            tui.send(b"\r", settle=0.4)  # 隐藏的目录行按 Enter 不应切换折叠
            click_changes_header_title(tui)
            wait_for(
                tui,
                lambda s: find_in_changes(tui, "intro.md") is not None,
                "详情再次点击 CHANGES 标题展开后 docs 仍展开",
            )

            # Esc 退出详情，工作区保持 tree。
            tui.send(b"\x1b", settle=0.5)
            wait_for(
                tui,
                lambda s: find_row(tui, "staged.txt") is not None,
                "Esc 退出历史详情回到工作区 CHANGES",
            )
            assert header_view_icon(tui) == FLAT_ICON, "退出详情后应保持 tree 显示方式"

            print("PASS: CHANGES 平铺 / tree 切换真实 PTY 测试")
        finally:
            tui.close()


if __name__ == "__main__":
    run()
