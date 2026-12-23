#!/usr/bin/env python3
"""Real-environment PTY test for Quick Open / Command Palette navigation.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives
both surfaces (Croft Loch) and boxed (Croft Black) themes with real keys:

  * Go to File (``Search files by name``): Ctrl+F moves down one page of
    results and selects the new page's first row at the top of the list,
    Ctrl+B moves back up to the previous page's first row;
  * Command Palette: Ctrl+J moves down one row, Ctrl+K moves up one row,
    Ctrl+F/Ctrl+B page down/up and select the new page's first row;
  * the surfaces Command Palette footer advertises Ctrl+J/Ctrl+K row
    navigation and Ctrl+F/Ctrl+B page movement, and the boxed title carries
    the Ctrl+J/K navigation hint.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/quick_input_nav_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import re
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
ROW_BAR = "\u258e"
CARD_RIGHT = "\u2595"
BOXED_GO_TO_FILE = (
    "Go to File \u2014 Esc to close, \u2191/\u2193 or Ctrl+J/K to navigate, Enter to open"
)
BOXED_PALETTE = (
    "Command Palette \u2014 Esc to close, \u2191/\u2193 or Ctrl+J/K to navigate, Enter to run"
)


def make_workspace(ws: Path) -> None:
    for i in range(1, 31):
        (ws / f"file{i:02}.rs").write_text(f"// {i}\n")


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
    """(y, line) of the selected list row in the open quick-input card."""
    lines = tui.screen_text().splitlines()
    if boxed:
        title_y = next(
            (i for i, line in enumerate(lines) if title_marker in line), None
        )
        if title_y is None:
            raise AssertionError(
                f"no boxed title {title_marker!r}:\n{tui.screen_text()}"
            )
        for y in range(title_y + 2, len(lines)):
            if "\u2502> " in lines[y]:
                return y, lines[y]
        raise AssertionError(f"no boxed `> ` row:\n{tui.screen_text()}")
    for y, line in enumerate(lines):
        left = line.find(ROW_BAR)
        if left < 0:
            continue
        right = line.rfind(CARD_RIGHT)
        if right > left:
            return y, line
    raise AssertionError(f"no selected card row:\n{tui.screen_text()}")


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


def file_number(line: str) -> int:
    match = re.search(r"file(\d+)\.rs", line)
    if not match:
        raise AssertionError(f"no fileNN.rs on the selected row: {line!r}")
    return int(match.group(1))


def exercise(croft_bin: str, boxed: bool) -> None:
    label = "boxed" if boxed else "surfaces"
    config = {"theme": "black"} if boxed else None
    with tempfile.TemporaryDirectory(prefix=f"croft-qnav-{label}-") as ws_str:
        ws = Path(ws_str)
        make_workspace(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "file01.rs",
            config=config,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.30)

            # --- Go to File: Ctrl+F pages down, Ctrl+B pages back up. ---
            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains(BOXED_GO_TO_FILE)
            else:
                tui.wait_contains("Search files by name")
                wait_for(
                    tui,
                    lambda s: "Ctrl+J/Ctrl+K navigate" in s,
                    "Go to File footer advertises Ctrl+J/Ctrl+K",
                )
            tui.send("file", settle=0.30)
            if not boxed:
                tui.wait_contains("30 matches", timeout=4.0)
            tui.pump(0.15)

            before = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: "file01.rs" in row[1],
                "the first file result",
            )
            y0, line0 = before

            tui.send(CTRL_F, settle=0.30)
            paged = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and file_number(row[1]) >= 10,
                "Ctrl+F to page down through the file results",
            )
            y1, line1 = paged
            f1 = file_number(line1)
            assert f1 - file_number(line0) >= 10, (
                f"{label}: Ctrl+F must move a whole page, not one row: "
                f"{line0!r} -> {line1!r}"
            )
            assert y1 == y0, (
                f"{label}: Ctrl+F puts the new page's first row at the top "
                f"of the list: {y0} -> {y1}"
            )
            if boxed:
                assert BOXED_GO_TO_FILE in tui.screen_text(), (
                    f"{label}: paging keeps Go to File open:\n{tui.screen_text()}"
                )
            else:
                assert "30 matches" in tui.screen_text(), (
                    f"{label}: paging keeps Go to File open:\n{tui.screen_text()}"
                )

            # A second Ctrl+F reaches the (partial) last page, still with its
            # first row at the top; a third one leaves that selection alone.
            tui.send(CTRL_F, settle=0.30)
            paged2 = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and file_number(row[1]) > f1,
                "Ctrl+F to page down to the last page of file results",
            )
            f2 = file_number(paged2[1])
            assert paged2[0] == y0, (
                f"{label}: the last page's first row stays at the top: "
                f"{y0} -> {paged2[0]}"
            )
            tui.send(CTRL_F, settle=0.30)
            still_last = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and file_number(row[1]) == f2,
                "Ctrl+F on the last page to leave the first row selected",
            )
            assert file_number(still_last[1]) == f2

            tui.send(CTRL_B, settle=0.30)
            back_page = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and file_number(row[1]) == f1,
                "Ctrl+B to page back up to the previous page's first file",
            )
            assert back_page[1] == line1, (
                f"{label}: Ctrl+B restored the previous page's first result: "
                f"{back_page[1]!r}"
            )

            tui.send(CTRL_B, settle=0.30)
            back = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and "file01.rs" in row[1],
                "Ctrl+B to page back up to the first file",
            )
            assert back[1] == line0, (
                f"{label}: Ctrl+B restored the first result: {back[1]!r}"
            )

            # Ctrl+J moves the selected row deep down the list so the
            # renderer scrolls the viewport; Ctrl+F must page from that
            # scrolled viewport top (the next result after the selection),
            # not from selected / page height.
            for _ in range(20):
                tui.send(CTRL_J, settle=0.05)
            scrolled = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] > y0,
                "Ctrl+J to scroll the selected row down the Go to File list",
            )
            scrolled_file = file_number(scrolled[1])
            assert scrolled[0] > y0, (
                f"{label}: Ctrl+J scrolled the selection below the first row: "
                f"{scrolled[0]}"
            )

            tui.send(CTRL_F, settle=0.30)
            from_scrolled = wait_selected_row(
                tui,
                boxed,
                BOXED_GO_TO_FILE,
                lambda row: row[0] == y0 and file_number(row[1]) == scrolled_file + 1,
                "Ctrl+F to page from the scrolled viewport top",
            )
            assert from_scrolled[0] == y0, (
                f"{label}: Ctrl+F from a scrolled viewport puts its first row "
                f"at the top: {y0} -> {from_scrolled[0]}"
            )
            assert file_number(from_scrolled[1]) == scrolled_file + 1, (
                f"{label}: Ctrl+F advances from the viewport top, not from "
                f"selected / page: file{scrolled_file:02}.rs -> {from_scrolled[1]!r}"
            )

            # Esc closes Go to File, then reopen it and switch to the
            # Command Palette with `>`.
            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: (
                    BOXED_GO_TO_FILE not in s
                    if boxed
                    else "Search files by name" not in s
                    and "30 matches" not in s
                ),
                "Esc to close Go to File",
            )

            tui.send(CTRL_P, settle=0.30)
            if boxed:
                tui.wait_contains(BOXED_GO_TO_FILE)
            else:
                tui.wait_contains("Search files by name")
            tui.send(">", settle=0.30)
            if boxed:
                tui.wait_contains(BOXED_PALETTE, timeout=4.0)
                title_marker = BOXED_PALETTE
            else:
                tui.wait_contains("Type a command", timeout=4.0)
                wait_for(
                    tui,
                    lambda s: (
                        "Ctrl+J/Ctrl+K navigate" in s
                        and "Ctrl+F/Ctrl+B page" in s
                    ),
                    "Command Palette footer advertises Ctrl+J/K and Ctrl+F/B",
                )
                title_marker = ""

            palette_first = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: True,
                "the first selected Command Palette row",
            )
            py0, pline0 = palette_first

            # Ctrl+J moves down one row, Ctrl+K moves back up one row.
            tui.send(CTRL_J, settle=0.25)
            moved = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 + 1 and row[1] != pline0,
                "Ctrl+J to select the next Command Palette row",
            )
            assert moved[0] == py0 + 1, f"{label}: Ctrl+J moves down one row"
            tui.send(CTRL_K, settle=0.25)
            back_row = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 and row[1] == pline0,
                "Ctrl+K to select the previous Command Palette row",
            )
            assert back_row[1] == pline0, (
                f"{label}: Ctrl+K restored the first palette row"
            )

            # Ctrl+F pages down to the next page's first row at the top;
            # Ctrl+B pages back up the same way.
            tui.send(CTRL_F, settle=0.30)
            paged_palette = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 and row[1] != pline0,
                "Ctrl+F to page down through the Command Palette",
            )
            assert paged_palette[0] == py0, (
                f"{label}: the palette page's first row stays at the top: "
                f"{py0} -> {paged_palette[0]}"
            )
            page1_line = paged_palette[1]

            tui.send(CTRL_F, settle=0.30)
            paged_palette2 = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 and row[1] != page1_line,
                "Ctrl+F to page down a second time in the Command Palette",
            )
            assert paged_palette2[0] == py0, (
                f"{label}: the second palette page's first row stays at the top: "
                f"{py0} -> {paged_palette2[0]}"
            )
            page2_line = paged_palette2[1]

            tui.send(CTRL_B, settle=0.30)
            palette_back1 = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 and row[1] == page1_line,
                "Ctrl+B to page back up to the previous palette page",
            )
            assert palette_back1[1] == page1_line, (
                f"{label}: Ctrl+B restored the previous palette page's first row"
            )

            tui.send(CTRL_B, settle=0.30)
            palette_back = wait_selected_row(
                tui,
                boxed,
                title_marker,
                lambda row: row[0] == py0 and row[1] == pline0,
                "Ctrl+B to page back up to the first palette row",
            )
            assert palette_back[1] == pline0, (
                f"{label}: Ctrl+B restored the first palette row"
            )

            tui.send(ESC, settle=0.30)
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  {label} theme: ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Quick Open / Command Palette navigation Real PTY test...")
    exercise(croft_bin, boxed=False)
    exercise(croft_bin, boxed=True)
    print("QUICK INPUT NAVIGATION REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
