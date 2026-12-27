#!/usr/bin/env python3
"""
Real-environment PTY test for Ctrl+J/K and Ctrl+F/B navigation in the
picker windows beyond Quick Open / Command Palette.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives
it with real key bytes:

  * Go to Symbol in Editor (opened with `@` in Go to File): Ctrl+J moves to
    the next symbol, Ctrl+K back, Ctrl+F pages down selecting the new page's
    first symbol at the top of the list, Ctrl+B pages back up, and the ends
    stay put;
  * the Checkout / Create Branch picker (opened with the palette command
    `Git: Checkout to…`): the same row and page navigation works on the
    rendered branch list;
  * a grouped ListPicker (Preferences: Color Theme) and a plain ListPicker
    (Git: View Stash…): Ctrl+F reaches the last page without sticking;
  * the Open File path picker: Ctrl+F reaches the final window under the
    Current folder header instead of stopping one row above it;
  * the editor context menu (Shift+F10, vim off): Ctrl+J/K move its row and
    Ctrl+K does not arm the global chord leader.

Both the default Croft Loch (surfaces) and the boxed Croft Black layout are
exercised because they paint the selected picker row differently.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/picker_nav_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/QUICK_INPUT_NAVIGATION.md.
"""

from __future__ import annotations

import os
import re
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_B = b"\x02"
CTRL_F = b"\x06"
CTRL_J = b"\x0a"
CTRL_K = b"\x0b"
CTRL_P = b"\x10"
ESC = b"\x1b"
ENTER = b"\r"
SHIFT_F10 = b"\x1b[21;2~"
ROW_BAR = "\u258e"
SYMBOL_TITLE = "Go to Symbol \u2014"
BRANCH_TITLE = "Checkout / Create Branch \u2014"


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def selected_row(
    tui: vt.RealCroftPty, boxed: bool, title_marker: str
) -> tuple[int, str]:
    """(y, line) of the selected list row of an open boxed picker."""
    lines = tui.screen_text().splitlines()
    if boxed:
        title_y = next(
            (i for i, line in enumerate(lines) if title_marker in line), None
        )
        if title_y is None:
            raise AssertionError(
                f"no boxed title {title_marker!r}:\n{tui.screen_text()}"
            )
        for y in range(title_y + 1, len(lines)):
            line = lines[y]
            start = line.find("\u2502> ")
            if start >= 0:
                right = line.find("\u2502", start + 2)
                if right < 0:
                    right = len(line) - 1
                row = line[start : right + 1]
                # Skip an empty query prompt row that also starts with `│> `.
                if row.strip("\u2502> "):
                    return y, row
        raise AssertionError(f"no boxed selected row:\n{tui.screen_text()}")
    for y, line in enumerate(lines):
        start = line.find(ROW_BAR)
        if start >= 0:
            # Slice out the popup row only: the editor remains visible to
            # the left and right of the overlay, and its text may also
            # mention symNN.
            right = line.rfind("\u2595")
            if right < start:
                right = len(line) - 1
            return y, line[start : right + 1]
    raise AssertionError(f"no surfaces selected row:\n{tui.screen_text()}")


def wait_selected_row(
    tui: vt.RealCroftPty,
    boxed: bool,
    title_marker: str,
    pred,
    what: str,
    timeout: float = 4.0,
) -> tuple[int, str]:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        try:
            row = selected_row(tui, boxed, title_marker)
        except AssertionError:
            last = tui.screen_text()
            continue
        if pred(row):
            return row
        last = tui.screen_text()
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def symbol_number(line: str) -> int:
    match = re.search(r"sym(\d+)", line)
    if not match:
        raise AssertionError(f"no symNN on the selected row: {line!r}")
    return int(match.group(1))


def exercise_symbol(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-pnav-sym-{label}-") as ws_str:
        ws = Path(ws_str)
        body = "".join(f"fn sym{i:02d}() {{}}\n" for i in range(30))
        (ws / "symbols.rs").write_text(body)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "symbols.rs",
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.45)

            # Ctrl+P, then `@`, opens Go to Symbol on the file's outline.
            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains("Go to File \u2014")
            else:
                tui.wait_contains("Search files by name")
            tui.send("@", settle=0.30)
            wait_for(
                tui,
                lambda s: SYMBOL_TITLE in s and "Search files by name" not in s,
                f"{label}: `@` opens Go to Symbol",
            )
            wait_for(
                tui,
                lambda s: "Ctrl+J/K" in s and "Ctrl+F/B page" in s,
                f"{label}: the Go to Symbol title advertises Ctrl+J/K and Ctrl+F/B",
            )

            first = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: "sym00" in row[1],
                f"{label}: the first symbol is selected",
            )
            y0, line0 = first

            # Ctrl+J moves one symbol down; Ctrl+K comes back.
            tui.send(CTRL_J, settle=0.25)
            moved = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 + 1 and "sym01" in row[1],
                f"{label}: Ctrl+J selects the next Go to Symbol row",
            )
            assert moved[0] == y0 + 1, f"{label}: Ctrl+J moves down one row"
            tui.send(CTRL_K, settle=0.25)
            back = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and "sym00" in row[1],
                f"{label}: Ctrl+K selects the previous Go to Symbol row",
            )
            assert back[1] == line0, f"{label}: Ctrl+K restored the first symbol"

            # Ctrl+F pages down, selecting the next page's first symbol at
            # the same top row; a second press reaches the last page, and a
            # third leaves it alone.
            tui.send(CTRL_F, settle=0.30)
            paged = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and symbol_number(row[1]) >= 10,
                f"{label}: Ctrl+F pages down through Go to Symbol",
            )
            assert paged[0] == y0, (
                f"{label}: the new symbol page's first row stays at the top: "
                f"{y0} -> {paged[0]}"
            )
            s1 = symbol_number(paged[1])

            tui.send(CTRL_F, settle=0.30)
            paged2 = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and symbol_number(row[1]) > s1,
                f"{label}: Ctrl+F pages down again in Go to Symbol",
            )
            assert paged2[0] == y0, (
                f"{label}: the second symbol page's first row stays at the top: "
                f"{y0} -> {paged2[0]}"
            )
            s2 = symbol_number(paged2[1])

            tui.send(CTRL_F, settle=0.30)
            still = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and symbol_number(row[1]) == s2,
                f"{label}: Ctrl+F on the last Go to Symbol page leaves it selected",
            )
            assert symbol_number(still[1]) == s2

            tui.send(CTRL_B, settle=0.30)
            back_page = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and symbol_number(row[1]) == s1,
                f"{label}: Ctrl+B pages back up through Go to Symbol",
            )
            assert symbol_number(back_page[1]) == s1

            tui.send(CTRL_B, settle=0.30)
            top = wait_selected_row(
                tui,
                boxed,
                SYMBOL_TITLE,
                lambda row: row[0] == y0 and symbol_number(row[1]) == 0,
                f"{label}: Ctrl+B returns to the first symbol",
            )
            assert top[1] == line0, f"{label}: Ctrl+B restored the first symbol"

            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: SYMBOL_TITLE not in s,
                f"{label}: Esc closes Go to Symbol",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  Go to Symbol ({label}): ok")


def git(ws: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args],
        cwd=ws,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def prepare_git_repo(ws: Path) -> None:
    git(ws, "init", "-q")
    git(ws, "config", "user.email", "test@example.com")
    git(ws, "config", "user.name", "Test")
    (ws / "f.txt").write_text("base\n")
    git(ws, "add", "f.txt")
    git(ws, "commit", "-qm", "init")
    for i in range(1, 31):
        git(ws, "branch", f"branch{i:02d}")


def exercise_branch(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-pnav-branch-{label}-") as ws_str:
        ws = Path(ws_str)
        prepare_git_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            # Let the startup git status probe settle so the palette command
            # is not refused while a repository operation reports busy.
            tui.pump(0.80)

            # Command Palette -> Git: Checkout to… opens the branch picker.
            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains("Go to File \u2014")
            else:
                tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            if boxed:
                tui.wait_contains("Command Palette \u2014")
            else:
                tui.wait_contains("Type a command")
            tui.send("checkout to", settle=0.30)
            wait_for(
                tui,
                lambda s: "Git: Checkout to" in s,
                f"{label}: the palette lists Git: Checkout to",
            )
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: BRANCH_TITLE in s,
                f"{label}: Git: Checkout to opens the branch picker",
            )
            wait_for(
                tui,
                lambda s: "Ctrl+J/K" in s and "Ctrl+F/B page" in s,
                f"{label}: the branch picker title advertises Ctrl+J/K and Ctrl+F/B",
            )

            first = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: True,
                f"{label}: the first branch row is selected",
            )
            y0, line0 = first

            tui.send(CTRL_J, settle=0.25)
            moved = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 + 1 and row[1] != line0,
                f"{label}: Ctrl+J selects the next branch row",
            )
            tui.send(CTRL_K, settle=0.25)
            back = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] == line0,
                f"{label}: Ctrl+K selects the previous branch row",
            )
            assert back[1] == line0, f"{label}: Ctrl+K restored the first branch"

            # Ctrl+F lands on the next page's first branch at the top row.
            tui.send(CTRL_F, settle=0.30)
            paged = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] != line0,
                f"{label}: Ctrl+F pages down through the branch picker",
            )
            assert paged[0] == y0, (
                f"{label}: the branch page's first row stays at the top: "
                f"{y0} -> {paged[0]}"
            )
            page1 = paged[1]

            tui.send(CTRL_F, settle=0.30)
            paged2 = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] != page1,
                f"{label}: Ctrl+F pages down again in the branch picker",
            )
            assert paged2[0] == y0, (
                f"{label}: the second branch page's first row stays at the top: "
                f"{y0} -> {paged2[0]}"
            )
            page2 = paged2[1]

            tui.send(CTRL_F, settle=0.30)
            still = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] == page2,
                f"{label}: Ctrl+F on the last branch page leaves it selected",
            )
            assert still[1] == page2

            tui.send(CTRL_B, settle=0.30)
            back_page = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] == page1,
                f"{label}: Ctrl+B pages back up through the branch picker",
            )
            assert back_page[1] == page1
            tui.send(CTRL_B, settle=0.30)
            top = wait_selected_row(
                tui,
                boxed,
                BRANCH_TITLE,
                lambda row: row[0] == y0 and row[1] == line0,
                f"{label}: Ctrl+B returns to the first branch",
            )
            assert top[1] == line0

            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: BRANCH_TITLE not in s,
                f"{label}: Esc closes the branch picker",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  Checkout / Create Branch ({label}): ok")


def prepare_stash_repo(ws: Path) -> None:
    git(ws, "init", "-q")
    git(ws, "config", "user.email", "test@example.com")
    git(ws, "config", "user.name", "Test")
    (ws / "f.txt").write_text("base\n")
    git(ws, "add", "f.txt")
    git(ws, "commit", "-qm", "init")
    for i in range(1, 31):
        (ws / "f.txt").write_text(f"change {i}\n")
        git(ws, "stash", "push", "-q", "-m", f"stash{i:02d}")


def exercise_list(croft_bin: str, boxed: bool) -> None:
    """A plain ListPicker pages through all 30 stashes and stops at the end.

    The stash picker keeps its own theme (no Color Theme preview repaint),
    so the selected row and page top can be read from both card anatomies.
    """
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-pnav-list-{label}-") as ws_str:
        ws = Path(ws_str)
        prepare_stash_repo(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "f.txt",
            rows=20,
            cols=120,
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.80)

            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains("Go to File \u2014")
            else:
                tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            if boxed:
                tui.wait_contains("Command Palette \u2014")
            else:
                tui.wait_contains("Type a command")
            tui.send("view stash", settle=0.30)
            wait_for(
                tui,
                lambda s: "Git: View Stash" in s,
                f"{label}: the palette lists Git: View Stash",
            )
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "View Stash" in s and "stash@{0}" in s,
                f"{label}: Git: View Stash opens the ListPicker",
            )
            wait_for(
                tui,
                lambda s: "Ctrl+J" in s and "Ctrl+F" in s,
                f"{label}: the ListPicker advertises row and page navigation",
            )

            first = wait_selected_row(
                tui,
                boxed,
                "View Stash",
                lambda row: "stash@{0}" in row[1],
                f"{label}: the first stash is selected",
            )
            y0, line0 = first

            tui.send(CTRL_J, settle=0.25)
            wait_selected_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[0] == y0 + 1 and "stash@{1}" in row[1],
                f"{label}: Ctrl+J selects the next ListPicker row",
            )
            tui.send(CTRL_K, settle=0.25)
            back = wait_selected_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[0] == y0 and "stash@{0}" in row[1],
                f"{label}: Ctrl+K selects the previous ListPicker row",
            )
            assert back[1] == line0

            tui.send(CTRL_F, settle=0.30)
            paged = wait_selected_row(
                tui,
                boxed,
                "View Stash",
                lambda row: row[0] == y0 and row[1] != line0,
                f"{label}: Ctrl+F pages down through the ListPicker",
            )
            assert paged[0] == y0, f"{label}: the new page starts at the top row"
            prev = paged[1]

            reached_end = False
            for _ in range(8):
                tui.send(CTRL_F, settle=0.30)
                screen = tui.screen_text()
                row = selected_row(tui, boxed, "View Stash")
                if row[1] == prev:
                    reached_end = True
                    assert "stash@{29}" in screen, (
                        f"{label}: ListPicker stopped before the last stash was visible:\n"
                        f"{screen}"
                    )
                    break
                assert row[0] == y0, (
                    f"{label}: paged ListPicker selection stays at the top: "
                    f"{y0} -> {row[0]}"
                )
                prev = row[1]
            assert reached_end, f"{label}: Ctrl+F never reached the last ListPicker page"
            tui.send(CTRL_F, settle=0.30)
            assert selected_row(tui, boxed, "View Stash")[1] == prev, (
                f"{label}: Ctrl+F on the last ListPicker page leaves it selected"
            )

            for _ in range(8):
                tui.send(CTRL_B, settle=0.30)
                row = selected_row(tui, boxed, "View Stash")
                if "stash@{0}" in row[1]:
                    break
            else:
                raise AssertionError(f"{label}: Ctrl+B never returned to the first stash")
            assert row[0] == y0

            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: "View Stash" not in s,
                f"{label}: Esc closes the ListPicker",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  ListPicker / View Stash ({label}): ok")


def exercise_theme_list(croft_bin: str) -> None:
    """A grouped ListPicker: Ctrl+F settles on the final page without sticking.

    Color Theme applies the highlighted theme immediately, so this checks the
    list page contents rather than a fixed highlighter glyph.
    """
    with tempfile.TemporaryDirectory(prefix="croft-pnav-theme-") as ws_str:
        ws = Path(ws_str)
        (ws / "a.rs").write_text("fn main() {}\n")
        tui = vt.RealCroftPty(croft_bin, ws, open_file=ws / "a.rs", rows=20, cols=120)
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.40)

            tui.send(CTRL_P, settle=0.30)
            tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            tui.wait_contains("Type a command")
            tui.send("color theme", settle=0.30)
            wait_for(
                tui,
                lambda s: "Preferences: Color Theme" in s,
                "the palette lists Preferences: Color Theme",
            )
            tui.send(ENTER, settle=0.50)
            wait_for(
                tui,
                lambda s: "Select Color Theme" in s,
                "Preferences: Color Theme opens the grouped ListPicker",
            )
            wait_for(
                tui,
                lambda s: "Ctrl+J" in s and "Ctrl+F" in s,
                "the grouped ListPicker advertises navigation",
            )

            prev = tui.screen_text()
            settled = False
            for _ in range(8):
                tui.send(CTRL_F, settle=0.35)
                cur = tui.screen_text()
                if "High Contrast Light" in cur and cur == prev:
                    settled = True
                    break
                prev = cur
            assert settled, (
                "Ctrl+F did not settle on the grouped ListPicker's final page"
            )
            assert "High Contrast Light" in prev
            tui.send(CTRL_F, settle=0.35)
            assert tui.screen_text() == prev, (
                "Ctrl+F on the grouped ListPicker's final page changed it"
            )
            tui.send(CTRL_B, settle=0.35)
            assert tui.screen_text() != prev, "Ctrl+B did not page back up"

            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: "Select Color Theme" not in s,
                "Esc closes the grouped ListPicker",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Grouped ListPicker / Color Theme: ok")


def find_file_icon(screen: str) -> tuple[int, int]:
    """1-based (col, row) of the File activity icon (fallback `·`) above the
    Explorer heading."""
    lines = screen.splitlines()
    for i, line in enumerate(lines):
        if "EXPLORER" not in line:
            continue
        for j in range(i, min(i + 3, len(lines))):
            candidate = lines[j]
            # Only look left of the sidebar border: the same row also carries
            # the editor tab with its own `·` file-type icon to the right.
            border = candidate.find("\u258f")
            limit = border if border >= 0 else len(candidate)
            col = candidate[:limit].find("\u00b7")
            if col >= 0:
                return col + 1, j + 1
    raise AssertionError(f"File activity icon not found:\n{screen}")


def path_popup_bounds(screen: str) -> tuple[int, int, int]:
    """(title_y, footer_y, popup_left_x) of the open PathPicker.

    Anchored on the footer, which stays on screen even when the Current folder
    header has scrolled off the top in the final window.
    """
    lines = screen.splitlines()
    footer = next(
        (
            i
            for i, line in enumerate(lines)
            if "Ctrl+J/K" in line and "Ctrl+F/B" in line and "\u258f" in line
        ),
        None,
    )
    if footer is None:
        raise AssertionError(f"PathPicker popup footer not found:\n{screen}")
    left = lines[footer].rfind("\u258f")
    start = next(
        (
            i
            for i in range(footer, -1, -1)
            if "Open File \u2014" in lines[i]
        ),
        max(0, footer - 12),
    )
    return start, footer, left


def path_popup_text(screen: str) -> str:
    """The open PathPicker's popup rows, sliced from its left border so the
    Explorer sidebar's file names and selection bar do not leak in."""
    lines = screen.splitlines()
    start, footer, left = path_popup_bounds(screen)
    out = []
    for line in lines[start : footer + 1]:
        segment = line[left:]
        right = segment.rfind("\u2595")
        if right >= 0:
            segment = segment[:right]
        out.append(segment.rstrip())
    return "\n".join(out)


def path_selected_row(screen: str) -> tuple[int, str]:
    """(y, line) of the PathPicker's selected row inside its popup."""
    lines = screen.splitlines()
    start, footer, left = path_popup_bounds(screen)
    for y in range(start, footer + 1):
        segment = lines[y][left:]
        if ROW_BAR in segment:
            return y, segment
    for y in range(start, footer + 1):
        if "│> " in lines[y]:
            return y, lines[y]
    raise AssertionError(f"no selected PathPicker row:\n{screen}")


def wait_path_selected(tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0) -> tuple[int, str]:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        screen = tui.screen_text()
        try:
            row = path_selected_row(screen)
        except AssertionError:
            last = screen
            continue
        if pred(row):
            return row
        last = screen
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def exercise_path_picker(croft_bin: str) -> None:
    """The Current folder header must not trap Ctrl+F on the final window.

    Eight files in a 20-row terminal make the list one row taller than the
    viewport: before the guard, keeping the header above the target pulled
    the page back to scroll 0 and the last file never appeared.
    """
    with tempfile.TemporaryDirectory(prefix="croft-pnav-path-") as ws_str:
        ws = Path(ws_str)
        for i in range(8):
            (ws / f"file{i:02d}.txt").write_text("x\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "file00.txt",
            zen=False,
            rows=20,
            cols=120,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.60)

            col, row = find_file_icon(tui.screen_text())
            tui.send(
                f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m",
                settle=0.40,
            )
            wait_for(
                tui,
                lambda s: "Open File\u2026" in s,
                "the File menu lists Open File…",
            )
            tui.send(ENTER, settle=0.60)
            wait_for(
                tui,
                lambda s: "Current folder" in s and "file00.txt" in s,
                "Open File… opens the path picker",
            )
            wait_for(
                tui,
                lambda s: "Ctrl+J/K" in s and "Ctrl+F/B" in s,
                "the path picker advertises row and page navigation",
            )
            initial = tui.screen_text()
            assert "file07.txt" not in path_popup_text(initial), (
                f"the last file should start below the fold:\n{path_popup_text(initial)}"
            )
            y0, line0 = path_selected_row(initial)
            assert "file00.txt" in line0

            tui.send(CTRL_J, settle=0.25)
            wait_path_selected(
                tui,
                lambda row: row[0] == y0 + 1 and "file01.txt" in row[1],
                "Ctrl+J selects the next path-picker row",
            )
            tui.send(CTRL_K, settle=0.25)
            back = wait_path_selected(
                tui,
                lambda row: row[0] == y0 and "file00.txt" in row[1],
                "Ctrl+K selects the previous path-picker row",
            )
            assert back[1] == line0

            tui.send(CTRL_F, settle=0.35)
            screen = wait_for(
                tui,
                lambda s: "file07.txt" in path_popup_text(s),
                "Ctrl+F reaches the final path-picker window",
            )
            final_popup = path_popup_text(screen)
            selected = path_selected_row(screen)
            assert ".." in selected[1], (
                f"the final window should start at the .. row: {selected[1]!r}"
            )
            assert "file07.txt" in final_popup

            tui.send(CTRL_F, settle=0.35)
            assert path_popup_text(tui.screen_text()) == final_popup, (
                "Ctrl+F on the final path-picker window moved it"
            )
            tui.send(CTRL_B, settle=0.35)
            screen = tui.screen_text()
            top_popup = path_popup_text(screen)
            assert "Current folder" in top_popup
            assert "file07.txt" not in top_popup
            assert ".." in path_selected_row(screen)[1]

            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: "Current folder" not in s,
                "Esc closes the path picker",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Path picker / Open File: ok")


def exercise_menu(croft_bin: str) -> None:
    """Ctrl+J/K drives an open context menu even outside vim mode.

    With vim off and the editor focused, a bare Ctrl+K normally arms the
    Cmd+K chord leader; an open menu must take it as "previous row" instead.
    """
    with tempfile.TemporaryDirectory(prefix="croft-pnav-menu-") as ws_str:
        ws = Path(ws_str)
        (ws / "a.rs").write_text("fn main() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "a.rs",
            config={"vim_mode": False},
        )
        try:
            wait_for(
                tui,
                lambda s: "Ln 1, Col 1" in s,
                "the non-vim editor is ready",
                timeout=8.0,
            )
            tui.pump(0.40)

            tui.send(SHIFT_F10, settle=0.40)
            wait_for(
                tui,
                lambda s: "Go to Definition" in s,
                "Shift+F10 opens the editor context menu",
            )
            first = wait_selected_row(
                tui,
                False,
                "",
                lambda row: True,
                "the first context-menu row is selected",
            )
            y0, line0 = first

            tui.send(CTRL_J, settle=0.25)
            moved = wait_selected_row(
                tui,
                False,
                "",
                lambda row: row[0] == y0 + 1 and row[1] != line0,
                "Ctrl+J selects the next context-menu row",
            )
            assert "Show Definition" in moved[1], (
                f"expected Show Definition selected: {moved[1]!r}"
            )

            tui.send(CTRL_K, settle=0.25)
            back = wait_selected_row(
                tui,
                False,
                "",
                lambda row: row[0] == y0 and row[1] == line0,
                "Ctrl+K selects the previous context-menu row",
            )
            assert back[1] == line0
            assert "Waiting for second key" not in tui.screen_text(), (
                "Ctrl+K inside an open menu must not arm the chord leader"
            )

            tui.send(ESC, settle=0.25)
            wait_for(
                tui,
                lambda s: "Go to Definition" not in s,
                "Esc closes the context menu",
            )
            tui.send(b"\x11", settle=0.10)  # Ctrl+Q: quit outside vim mode
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Editor context menu (vim off): ok")


def exercise_menu_paging(croft_bin: str) -> None:
    """在矮终端下，上下文菜单超过可视高度时支持 Ctrl+F / Ctrl+B 翻页。"""
    with tempfile.TemporaryDirectory(prefix="croft-pnav-menupage-") as ws_str:
        ws = Path(ws_str)
        (ws / "a.rs").write_text("fn main() {}\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "a.rs",
            rows=14,
            cols=100,
            config={"vim_mode": False},
        )
        try:
            wait_for(
                tui,
                lambda s: "Ln 1, Col 1" in s,
                "矮终端非 Vim 编辑器就绪",
                timeout=8.0,
            )
            tui.pump(0.35)
            tui.send(SHIFT_F10, settle=0.35)
            wait_for(
                tui,
                lambda s: "Find in Files" in s or "Show Definition" in s or "Go to Definition" in s,
                "Shift+F10 打开矮终端编辑器右键菜单",
            )
            first = wait_selected_row(
                tui,
                False,
                "",
                lambda row: True,
                "菜单首项已选中",
            )
            tui.send(CTRL_F, settle=0.35)
            paged = wait_selected_row(
                tui,
                False,
                "",
                lambda row: row[1] != first[1],
                "Ctrl+F 向下翻页选中后续菜单项",
            )
            assert paged[1] != first[1]
            tui.send(CTRL_B, settle=0.35)
            back = wait_selected_row(
                tui,
                False,
                "",
                lambda row: row[1] == first[1],
                "Ctrl+B 向上翻页回到首页菜单项",
            )
            assert back[1] == first[1]
            tui.send(ESC, settle=0.20)
            tui.send(b"\x11", settle=0.10)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Context menu Ctrl+F/B paging (short terminal): ok")


def exercise_zoxide_jump(croft_bin: str) -> None:
    """使用临时 mock zoxide 实测 ZoxideJump 选择器的 Ctrl+J/K、Ctrl+F/B 与 Alt+N/P。"""
    with tempfile.TemporaryDirectory(prefix="croft-pnav-zoxide-") as root_str:
        root = Path(root_str)
        ws = root / "ws"
        ws.mkdir()
        (ws / "main.rs").write_text("fn main() {}\n")
        dirs = []
        for i in range(25):
            d = root / f"zdir_{i:02d}"
            d.mkdir()
            dirs.append(str(d))
        mock_bin = root / "mock_bin"
        mock_bin.mkdir()
        zoxide_sh = mock_bin / "zoxide"
        zoxide_sh.write_text(
            "#!/bin/sh\n"
            + "".join(f"printf '%s\\n' '{p}'\n" for p in dirs)
        )
        zoxide_sh.chmod(zoxide_sh.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        env_path = f"{mock_bin}:{os.environ.get('PATH', '')}"

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "main.rs",
            rows=24,
            cols=120,
            env_overrides={"PATH": env_path},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.35)
            tui.send(CTRL_P, settle=0.25)
            tui.wait_contains("Search files by name")
            tui.send(">Jump to Directory", settle=0.35)
            wait_for(
                tui,
                lambda s: "Jump to Directory (zoxide)" in s,
                "命令面板显示 Jump to Directory (zoxide)",
            )
            tui.send(ENTER, settle=0.45)
            wait_for(
                tui,
                lambda s: "zdir_00" in s,
                "ZoxideJump 弹窗列出 mock 目录",
            )
            first = wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_00" in row[1],
                "默认选中首项 zdir_00",
            )
            tui.send(CTRL_J, settle=0.25)
            wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_01" in row[1],
                "Ctrl+J 移至 zdir_01",
            )
            tui.send(CTRL_K, settle=0.25)
            wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_00" in row[1],
                "Ctrl+K 回到 zdir_00",
            )
            tui.send(CTRL_F, settle=0.30)
            p2 = wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_00" not in row[1] and "zdir_" in row[1],
                "Ctrl+F 向下翻页",
            )
            m = re.search(r"zdir_(\d{2})", p2[1])
            assert m is not None and int(m.group(1)) >= 4, f"unexpected page2: {p2[1]!r}"
            tui.send(CTRL_B, settle=0.30)
            wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_00" in row[1],
                "Ctrl+B 返回首页 zdir_00",
            )
            # Alt+P 从首项回绕到末项 zdir_24，再 Alt+N 回到首项 zdir_00
            tui.send(b"\x1bp", settle=0.30)
            wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_24" in row[1],
                "Alt+P 从 zdir_00 回绕到末项 zdir_24",
            )
            tui.send(b"\x1bn", settle=0.30)
            wait_selected_row(
                tui,
                False,
                "",
                lambda row: "zdir_00" in row[1],
                "Alt+N 从 zdir_24 回绕到首项 zdir_00",
            )
            tui.send(ESC, settle=0.25)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  ZoxideJump Ctrl+J/K, Ctrl+F/B and Alt+N/P: ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Picker Ctrl+J/K and Ctrl+F/B navigation Real PTY test...")
    for boxed in (False, True):
        exercise_symbol(croft_bin, boxed)
        exercise_branch(croft_bin, boxed)
        exercise_list(croft_bin, boxed)
    exercise_theme_list(croft_bin)
    exercise_path_picker(croft_bin)
    exercise_menu(croft_bin)
    exercise_menu_paging(croft_bin)
    exercise_zoxide_jump(croft_bin)
    print("PICKER NAVIGATION REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
