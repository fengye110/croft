#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Source Control's resizable areas.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py), opens a repository with
committed history and pending changes, jumps to Source Control with a real
Ctrl+Shift+S key sequence, and checks:

  * the branch row sits right under the SOURCE CONTROL header, the commit
    message box right under the branch row with no blank spacer rows between
    them, and a fresh message box is three text rows tall (five rows with
    its edges), not one squeezed line;
  * dragging the divider under the message box (real SGR mouse press, motion
    and release bytes) grows the message box past the old six-row cap into
    the available list space and shrinks it down to one, the Commit button,
    CHANGES header and change list moving with it while keeping room for the
    Commit button and change rows;
  * dragging the top edge of the COMMITS graph resizes COMMITS (the change
    list above it changes height in step), clamps with the Source Control
    strip keeping its minimum height, and clamps at the graph's own two-row
    header floor;
  * folded sections dock at the bottom of the side bar: a folded COMMITS
    header sits on the side bar's last row, folding CHANGES pins its header
    to the list's bottom row right above COMMITS without resizing or moving
    COMMITS, and with both folded the two headers stack at the bottom (the
    released rows stay above, with COMMIT); folding/unfolding the COMMIT
    composer moves the list without resizing COMMITS, and `B` in Source
    Control's lists toggles the composer like its header click.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/source_control_resize_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

# Ctrl+Shift+S in the kitty CSI-u encoding croft decodes: codepoint 's'
# (115) with the Shift+Ctrl modifier (6).
CTRL_SHIFT_S = b"\x1b[115;6u"

MSG_TOP_EDGE = "\u2581"  # ▁
SPLITTER_GLYPH = "\u2581"  # ▁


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
    """A repo with commits and four modified files, so CHANGES has rows."""
    (ws / ".home").mkdir()
    git(ws, "init", "-b", "main")
    notes = ws / "notes.txt"
    notes.write_text("alpha\n")
    git(ws, "add", "notes.txt")
    git(ws, "commit", "-m", "first commit")
    for i in range(2, 8):
        notes.write_text(f"alpha\nline {i}\n")
        git(ws, "add", "notes.txt")
        git(ws, "commit", "-m", f"commit number {i}")
    extras = [ws / name for name in ("one.txt", "two.txt", "three.txt")]
    for i, path in enumerate(extras, 1):
        path.write_text(f"extra {i}\n")
    git(ws, "add", "one.txt", "two.txt", "three.txt")
    git(ws, "commit", "-m", "extra files")
    notes.write_text("alpha\nline 99\nchanged\n")
    for i, path in enumerate(extras, 1):
        path.write_text(f"extra {i}\nchanged\n")
    return notes


def sidebar_bounds(lines: list[str]) -> tuple[int, int]:
    """0-based character columns of the Source Control panel's side borders."""
    for line in lines:
        if "SOURCE CONTROL" in line:
            left = line.index("\u258f")  # ▏
            right = line.index("\u2595", left + 1)  # ▕
            if right - left > 8:
                return left, right
    raise AssertionError(f"SOURCE CONTROL panel border not found:\n{lines}")


def geometry(tui: vt.RealCroftPty) -> dict:
    """Rows (0-based) of the panel's parts, read from the drawn screen."""
    lines = tui.screen_text().splitlines()
    left, right = sidebar_bounds(lines)
    inner = [line[left + 1 : right] for line in lines]

    def find(needle: str, after: int = 0) -> int | None:
        for i in range(after, len(inner)):
            if needle in inner[i]:
                return i
        return None

    header = find("SOURCE CONTROL")
    assert header is not None, f"SOURCE CONTROL not in the side bar:\n" + "\n".join(inner)
    branch = find("main", after=header + 1)
    commit_header = None
    if branch is not None:
        for i in range(branch + 1, len(inner)):
            if "COMMIT" in inner[i] and "COMMITS" not in inner[i]:
                commit_header = i
                break
    # With the composer open, the message box's first text row is two rows
    # under the branch: the COMMIT section header, then the box's top
    # hairline, then the first text row. Completed text replaces the
    # "Message" placeholder, so find it by that structure.
    msg = None
    if branch is not None and branch + 3 < len(inner):
        top = inner[branch + 2].strip()
        if top and set(top) == {MSG_TOP_EDGE}:
            msg = branch + 3
    commit = None
    if msg is not None:
        for i in range(msg, len(inner)):
            if "Commit" in inner[i]:
                commit = i
                break
    divider = commit + 1 if commit is not None else None
    changes = find("CHANGES")
    commits = find("COMMITS")
    # The side bar's last drawable row: the row above the status bar's text
    # row (the status bar's top rule shares that row with the side bar's
    # bottom row, so a folded bar lands on the side bar's last row there).
    bottom = len(lines) - 2 if lines else None
    return {
        "lines": lines,
        "inner": inner,
        "left": left,
        "right": right,
        "bottom": bottom,
        "header": header,
        "branch": branch,
        "commit_header": commit_header,
        "msg": msg,
        "commit": commit,
        "divider": divider,
        "changes": changes,
        "commits": commits,
    }


def need(g: dict, key: str) -> int:
    """A geometry row the assertion expects to be drawn."""
    value = g[key]
    assert value is not None, f"{key} is not drawn:\n" + "\n".join(g["inner"])
    return value


def drag_rows(tui: vt.RealCroftPty, col1: int, row1: int, target_row1: int) -> None:
    """Real SGR left-button drag vertically from `row1` to `target_row1`.

    `col1` and the row arguments are 1-based cells, as the SGR reports use.
    Cb=32 is motion with the left button held.
    """
    tui.send(f"\x1b[<0;{col1};{row1}M", settle=0.15)
    step = 1 if target_row1 > row1 else -1
    for r in range(row1 + step, target_row1 + step, step):
        tui.send(f"\x1b[<32;{col1};{r}M", settle=0.07)
    tui.send(f"\x1b[<0;{col1};{target_row1}m", settle=0.25)


def left_click(tui: vt.RealCroftPty, col1: int, row1: int) -> None:
    tui.send(f"\x1b[<0;{col1};{row1}M\x1b[<0;{col1};{row1}m", settle=0.2)


def last_content_row(inner: list[str], start: int, end: int) -> int:
    """Last row in [start, end) with text, skipping blank padding and the
    hairline rule (`▔`) that opens the next section."""
    for i in range(end - 1, start - 1, -1):
        text = inner[i].strip()
        if text and set(text) - {"▔", "\u2500"}:
            return i
    raise AssertionError(
        f"no content row in [{start}, {end}):\n" + "\n".join(inner)
    )


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Source Control resize Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-scm-resize-pty-") as ws_str:
        ws = Path(ws_str)
        notes = make_repo(ws)

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=notes,
            config={"vim_mode": True, "suppress_terminal_warning": True},
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("notes.txt", timeout=5.0)
            tui.send(CTRL_SHIFT_S, settle=0.5)  # View: Show Source Control
            tui.wait_contains("SOURCE CONTROL", timeout=5.0)
            tui.wait_contains("CHANGES", timeout=8.0)
            tui.wait_contains("COMMITS", timeout=8.0)
            # 字符回退窄侧栏下带编号的 commit 摘要会因右侧提交人/短 hash 列
            # 被截断；等待最新提交摘要（完整可见）确认图已加载。
            tui.wait_contains("extra files", timeout=8.0)
            tui.pump(0.2)

            g = geometry(tui)
            inner = g["inner"]
            msg = need(g, "msg")
            commit = need(g, "commit")
            divider = need(g, "divider")
            changes = need(g, "changes")
            branch = need(g, "branch")
            commit_header = need(g, "commit_header")
            header = g["header"]

            # Default layout: no wasted blank rows above the message area or
            # around the Commit button, and the message box is three text
            # rows tall plus its edges.
            assert branch == header + 1, (
                "branch row must sit right under the SOURCE CONTROL header:\n"
                + "\n".join(inner)
            )
            assert "main" in inner[branch], f"branch row: {inner[branch]!r}"
            assert commit_header == branch + 1, (
                "the collapsible COMMIT header sits right under the branch row:\n"
                + "\n".join(inner)
            )
            assert "COMMIT" in inner[commit_header], f"COMMIT header: {inner[commit_header]!r}"
            assert msg == branch + 3, (
                "message box sits right under the COMMIT header:\n" + "\n".join(inner)
            )
            assert MSG_TOP_EDGE in inner[msg - 1], (
                f"message box top edge: {inner[msg - 1]!r}"
            )
            assert commit - msg == 4, (
                "fresh message box is 3 text rows + 2 edges with the Commit row "
                f"flush under it, got {commit - msg}:\n" + "\n".join(inner)
            )
            assert commit == msg + 4, (
                "no blank row sits between the message box and Commit:\n"
                + "\n".join(inner)
            )
            assert divider == commit + 1, (
                "divider sits right under the Commit row with no blank row between:\n"
                + "\n".join(inner)
            )
            assert set(inner[divider].strip()) == {SPLITTER_GLYPH}, (
                f"message splitter row: {inner[divider]!r}"
            )
            assert changes == divider + 1, (
                "CHANGES header sits right under the message splitter:\n" + "\n".join(inner)
            )
            assert g["commits"] is not None and g["commits"] > changes, (
                "COMMITS docks below the change list"
            )

            col1 = g["left"] + 6  # 1-based column inside the side bar

            # --- Fold CHANGES by clicking its header: its rows leave the
            # list and the header pins to the bottom of the list area right
            # above COMMITS; COMMITS keeps its height and stays docked. ---
            assert any("notes.txt" in line for line in inner[changes : need(g, "commits")]), (
                "notes.txt is listed under CHANGES:\n" + "\n".join(inner)
            )
            left_click(tui, col1, changes + 1)
            tui.pump(0.2)
            folded = geometry(tui)
            finner = folded["inner"]
            fchanges = need(folded, "changes")
            fcommits = need(folded, "commits")
            assert not any(
                "notes.txt" in line for line in finner[divider + 1 : fcommits]
            ), "a folded section hides its rows:\n" + "\n".join(finner)
            assert fcommits == need(g, "commits"), (
                "folding CHANGES must not resize or move COMMITS:\n"
                + "\n".join(finner)
            )
            assert fchanges == last_content_row(finner, divider + 1, fcommits), (
                "the folded CHANGES header pins to the bottom of the list, right "
                "above COMMITS:\n" + "\n".join(finner)
            )
            assert fchanges > changes, (
                "the folded CHANGES header docks at the bottom instead of "
                "staying under the composer:\n" + "\n".join(finner)
            )
            # Clicking the pinned header again unfolds it: rows return at the
            # top and the header goes back to its open position.
            left_click(tui, col1, fchanges + 1)
            tui.pump(0.2)
            unfolded = geometry(tui)
            assert any(
                "notes.txt" in line
                for line in unfolded["inner"][
                    need(unfolded, "changes") : need(unfolded, "commits")
                ]
            ), "unfolding CHANGES restores its rows:\n" + "\n".join(unfolded["inner"])
            assert need(unfolded, "changes") == changes, (
                "unfolding CHANGES restores the header at the top of its list:\n"
                + "\n".join(unfolded["inner"])
            )
            assert need(unfolded, "commits") == need(g, "commits"), (
                "unfolding CHANGES leaves COMMITS docked:\n"
                + "\n".join(unfolded["inner"])
            )

            # Keyboard: Down from the empty message box selects the first
            # row, Left folds its section (the header docks at the bottom
            # right above COMMITS), Right unfolds it again.
            left_click(tui, col1, msg + 1)
            tui.pump(0.1)
            tui.send(b"\x1b[B", settle=0.2)  # Down enters the list
            tui.send(b"\x1b[D", settle=0.2)  # Left folds CHANGES
            kfold = geometry(tui)
            assert not any(
                "notes.txt" in line for line in kfold["inner"][divider + 1 : need(kfold, "commits")]
            ), "Left folds the selected row's section:\n" + "\n".join(kfold["inner"])
            assert need(kfold, "commits") == need(g, "commits"), (
                "keyboard folding leaves COMMITS docked at its height:\n"
                + "\n".join(kfold["inner"])
            )
            assert need(kfold, "changes") == last_content_row(
                kfold["inner"], divider + 1, need(kfold, "commits")
            ), "the folded header pins above COMMITS:\n" + "\n".join(kfold["inner"])
            # Cmd+S while the selected row is folded away stages nothing.
            tui.send(b"\x1b[115;5u", settle=0.4)  # Ctrl+S (kitty CSI-u)
            after_s = geometry(tui)
            assert not any(
                "STAGED CHANGES" in line for line in after_s["inner"]
            ), "Cmd+S must not stage rows hidden by a folded section:\n" + "\n".join(
                after_s["inner"]
            )
            tui.send(b"\x1b[C", settle=0.2)  # Right unfolds CHANGES
            kunfold = geometry(tui)
            assert any(
                "notes.txt" in line
                for line in kunfold["inner"][
                    need(kunfold, "changes") : need(kunfold, "commits")
                ]
            ), "Right unfolds the selected section:\n" + "\n".join(kunfold["inner"])
            assert need(kunfold, "commits") == need(g, "commits"), (
                "keyboard unfolding leaves COMMITS docked:\n"
                + "\n".join(kunfold["inner"])
            )

            # --- Fold the commit composer by clicking its COMMIT header. ---
            left_click(tui, col1, commit_header + 1)
            tui.pump(0.2)
            cfold = geometry(tui)
            cfinner = cfold["inner"]
            assert need(cfold, "commit_header") == commit_header, (
                "the COMMIT header stays when folded:\n" + "\n".join(cfinner)
            )
            assert cfold["msg"] is None and cfold["commit"] is None, (
                "folding the commit composer hides its message box and Commit row:\n"
                + "\n".join(cfinner)
            )
            assert need(cfold, "changes") == commit_header + 1, (
                "the change list sits right under the folded COMMIT header:\n"
                + "\n".join(cfinner)
            )
            assert need(cfold, "commits") == need(g, "commits"), (
                "folding the commit composer leaves COMMITS docked at its height:\n"
                + "\n".join(cfinner)
            )
            # Clicking the header again unfolds into the message field.
            left_click(tui, col1, commit_header + 1)
            tui.pump(0.2)
            cunfold = geometry(tui)
            assert need(cunfold, "msg") == msg, (
                "unfolding the commit composer restores the message box:\n"
                + "\n".join(cunfold["inner"])
            )
            assert need(cunfold, "commit") == commit, (
                "unfolding restores the Commit row:\n" + "\n".join(cunfold["inner"])
            )
            assert need(cunfold, "changes") == changes, (
                "unfolding restores the change-list row:\n" + "\n".join(cunfold["inner"])
            )
            assert need(cunfold, "commits") == need(g, "commits"), (
                "unfolding leaves COMMITS docked:\n" + "\n".join(cunfold["inner"])
            )

            # --- Fold COMMITS: it becomes a header docked on the side bar's
            # last row; the change list keeps its rows and its top. Then fold
            # CHANGES: the pinned CHANGES header sits directly above the
            # pinned COMMITS header at the bottom, leaving the space above to
            # COMMIT; neither fold resizes or moves the other docked bar. ---
            bottom = need(g, "bottom")
            left_click(tui, col1, need(g, "commits") + 1)
            tui.pump(0.2)
            cgraph = geometry(tui)
            collapsed_commits = need(cgraph, "commits")
            assert collapsed_commits == bottom, (
                "folded COMMITS docks on the side bar's last row:\n"
                + "\n".join(cgraph["inner"])
            )
            assert need(cgraph, "changes") == changes, (
                "folding COMMITS leaves the open CHANGES list in place:\n"
                + "\n".join(cgraph["inner"])
            )
            left_click(tui, col1, changes + 1)
            tui.pump(0.2)
            cfold2 = geometry(tui)
            assert not any(
                "notes.txt" in line
                for line in cfold2["inner"][divider + 1 : need(cfold2, "commits")]
            ), "folding CHANGES under a folded COMMITS hides its rows:\n" + "\n".join(
                cfold2["inner"]
            )
            assert need(cfold2, "commits") == collapsed_commits, (
                "folding CHANGES must not move the folded COMMITS header:\n"
                + "\n".join(cfold2["inner"])
            )
            assert need(cfold2, "changes") == collapsed_commits - 1, (
                "the folded CHANGES header pins directly above COMMITS:\n"
                + "\n".join(cfold2["inner"])
            )
            # Unfolding CHANGES returns the list to the top and leaves the
            # folded COMMITS bar docked at the bottom.
            left_click(tui, col1, need(cfold2, "changes") + 1)
            tui.pump(0.2)
            cunfold2 = geometry(tui)
            assert need(cunfold2, "changes") == changes, (
                "unfolding CHANGES returns the list to the top:\n"
                + "\n".join(cunfold2["inner"])
            )
            assert need(cunfold2, "commits") == collapsed_commits, (
                "the folded COMMITS header stays docked:\n"
                + "\n".join(cunfold2["inner"])
            )
            left_click(tui, col1, collapsed_commits + 1)
            tui.pump(0.2)
            grestored = geometry(tui)
            assert need(grestored, "commits") == need(g, "commits"), (
                "unfolding COMMITS restores the default layout:\n"
                + "\n".join(grestored["inner"])
            )
            assert need(grestored, "changes") == changes, (
                "unfolding COMMITS restores the CHANGES header row:\n"
                + "\n".join(grestored["inner"])
            )

            # Keyboard: B in Source Control's lists folds/unfolds the commit
            # composer like its header click, without resizing COMMITS.
            left_click(tui, col1, msg + 1)
            tui.pump(0.1)
            tui.send(b"\x1b[B", settle=0.2)  # Down enters the change list
            tui.send(b"b", settle=0.2)  # B folds the composer
            bfold = geometry(tui)
            assert bfold["msg"] is None and bfold["commit"] is None, (
                "B in the change list folds the commit composer:\n"
                + "\n".join(bfold["inner"])
            )
            assert need(bfold, "changes") == commit_header + 1, (
                "the list moves up under the folded COMMIT header:\n"
                + "\n".join(bfold["inner"])
            )
            assert need(bfold, "commits") == need(g, "commits"), (
                "B folding COMMIT leaves COMMITS docked:\n"
                + "\n".join(bfold["inner"])
            )
            tui.send(b"b", settle=0.2)  # B unfolds the composer
            bunfold = geometry(tui)
            assert need(bunfold, "msg") == msg, (
                "B again unfolds the commit composer:\n" + "\n".join(bunfold["inner"])
            )
            assert need(bunfold, "commit") == commit, (
                "unfolding restores the Commit row:\n" + "\n".join(bunfold["inner"])
            )
            assert need(bunfold, "changes") == changes, (
                "unfolding restores the change-list row:\n" + "\n".join(bunfold["inner"])
            )
            assert need(bunfold, "commits") == need(g, "commits"), (
                "unfolding leaves COMMITS docked:\n" + "\n".join(bunfold["inner"])
            )
            # Return the keys to the message field (the header clicks left
            # them on the lists) before typing the multi-line message below.
            left_click(tui, col1, msg + 1)
            tui.pump(0.1)

            # --- Multi-line message: auto-grow, then drag from what it shows. ---
            # Type four message lines; with no height pinned the box grows
            # to four text rows (six with its edges).
            for i, text in enumerate(("first line", "second", "third", "fourth")):
                if i:
                    tui.send(b"\x1b[13;2u", settle=0.06)  # Shift+Enter newline
                tui.send(text, settle=0.05)
            tui.pump(0.2)
            typed = geometry(tui)
            assert need(typed, "msg") == msg, (
                "typing does not move the message box top:\n"
                + "\n".join(typed["inner"])
            )
            assert need(typed, "commit") - need(typed, "msg") == 5, (
                "four message lines grow the box to 4 text rows + 2 edges:\n"
                + "\n".join(typed["inner"])
            )
            assert need(typed, "changes") > changes, (
                "CHANGES moves down with the grown message box:\n"
                + "\n".join(typed["inner"])
            )

            # Dragging down one row from the multi-line box follows the
            # pointer immediately: five text rows, not eating the message's
            # line surplus before moving.
            splitter1 = need(typed, "divider") + 1
            drag_rows(tui, col1, splitter1, splitter1 + 1)
            tui.pump(0.15)
            step = geometry(tui)
            assert need(step, "commit") - need(step, "msg") == 6, (
                "a multi-line message box grows on the first dragged row:\n"
                + "\n".join(step["inner"])
            )

            # Drag down past the old six-row cap: the box keeps following the
            # pointer into the free list space (well beyond six text rows),
            # while the Commit button and CHANGES rows stay visible.
            splitter1 = need(step, "divider") + 1
            drag_rows(tui, col1, splitter1, splitter1 + 10)
            tui.pump(0.15)
            grown = geometry(tui)
            grown_rows = need(grown, "commit") - need(grown, "msg")
            assert grown_rows > 7, (
                "message box should grow beyond the old 6-row cap, got "
                f"{grown_rows}:\n" + "\n".join(grown["inner"])
            )
            assert need(grown, "msg") == msg, (
                "message box top stays put when resized:\n" + "\n".join(grown["inner"])
            )
            assert need(grown, "commit") < need(grown, "changes"), (
                "Commit button and CHANGES header stay below the grown box:\n"
                + "\n".join(grown["inner"])
            )

            # Drag up past the top: clamps at one text row, even though the
            # message still has four lines (the box scrolls).
            splitter1 = need(grown, "divider") + 1
            drag_rows(tui, col1, splitter1, 1)
            tui.pump(0.15)
            shrunk = geometry(tui)
            assert need(shrunk, "commit") - need(shrunk, "msg") == 2, (
                "message box shrinks to 1 text row + 2 edges, got "
                f"{need(shrunk, 'commit') - need(shrunk, 'msg')}:\n"
                + "\n".join(shrunk["inner"])
            )
            assert need(shrunk, "changes") < need(typed, "changes"), (
                "CHANGES moves up with the shrunk message box:\n"
                + "\n".join(shrunk["inner"])
            )

            # Drag down one row from the one-row floor: 2 text rows.
            splitter1 = need(shrunk, "divider") + 1
            drag_rows(tui, col1, splitter1, splitter1 + 1)
            tui.pump(0.15)
            one_more = geometry(tui)
            assert need(one_more, "commit") - need(one_more, "msg") == 3, (
                "dragging down one text row from 1 gives 2 text rows:\n"
                + "\n".join(one_more["inner"])
            )

            # --- COMMITS: drag its top edge down 8 rows. ---
            # The graph gives up 8 rows; CHANGES keeps its top row and gains
            # height below it.
            g2 = geometry(tui)
            commits2 = need(g2, "commits")
            want_header = commits2 + 8
            drag_rows(tui, col1, commits2, want_header)
            tui.pump(0.15)
            short = geometry(tui)
            assert need(short, "commits") == want_header, (
                "COMMITS top edge follows the drag:\n" + "\n".join(short["inner"])
            )
            assert need(short, "changes") == need(g2, "changes"), (
                "CHANGES header stays put while COMMITS resizes below it:\n"
                + "\n".join(short["inner"])
            )

            # --- COMMITS: drag far up; the strip above keeps its minimum. ---
            commits2 = need(short, "commits")
            drag_rows(tui, col1, commits2, 1)
            tui.pump(0.15)
            capped = geometry(tui)
            assert need(capped, "commits") == 7, (
                "COMMITS clamps at the Source Control strip minimum (6 rows):\n"
                + "\n".join(capped["inner"])
            )
            assert capped["msg"] is None, (
                "the minimum strip hides the message area below the branch row:\n"
                + "\n".join(capped["inner"])
            )

            # --- COMMITS: drag far down; keeps its 2-row header floor. ---
            commits2 = need(capped, "commits")
            drag_rows(tui, col1, commits2, 40)
            tui.pump(0.15)
            floor = geometry(tui)
            assert need(floor, "commits") == 38, (
                "COMMITS clamps at its 2-row header floor:\n" + "\n".join(floor["inner"])
            )
            assert need(floor, "changes") == need(floor, "divider") + 1, (
                "CHANGES and the message area are back in full view:\n"
                + "\n".join(floor["inner"])
            )

            # Return to the editor with a real click and leave cleanly.
            left_click(tui, 80, 10)
            tui.pump(0.15)
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("SOURCE CONTROL RESIZE REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
