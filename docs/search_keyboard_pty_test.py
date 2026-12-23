#!/usr/bin/env python3
"""Real-PTY regression for the Search side bar's keyboard and Alt+F3 paths.

Covers the interactions that unit tests cannot see end to end:

* Ctrl+Alt+F (CSI-u Ctrl+Alt+f) seeds Search, lands non-editing with the query
  unselected, and ignores typing / Backspace / Ctrl+A / bracketed paste until
  `/`, Tab or a click enters editing.
* Ctrl+W h/l navigates panes from the non-editing Search side bar.
* Alt+J / Alt+K and F3 / Alt+F3 step through search hits in the preview tab
  without leaving Search focused.
* Alt+F3's three terminal encodings: Meta ESC + SS3 F3 (`ESC ESC O R`),
  xterm/kitty modified F3 (`CSI 1;3R`) and kitty CSI-u (`CSI 57366;3u`).
  The Meta form used to leak `O`/`R` into the editor as typed text, and a
  read boundary splitting `ESC ESC` from `O R` must still resolve as Alt+F3.
"""
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from vim_pty_test import RealCroftPty, find_croft_bin

croft_bin = find_croft_bin()
print("Using real croft binary:", croft_bin)


def screen_cell(screen: str, needle: str, within: str | None = None) -> tuple[int, int]:
    """1-based (col, row) of `needle` on the rendered screen."""
    for i, line in enumerate(screen.splitlines()):
        if within is not None and within not in line:
            continue
        pos = line.find(needle)
        if pos >= 0:
            return pos + 1, i + 1
    raise AssertionError(f"{needle!r} not on screen:\n{screen}")


with tempfile.TemporaryDirectory(prefix="croft-search-keys-ws-") as ws_str:
    ws = Path(ws_str)
    f = ws / "a.txt"
    f.write_text("needle one\nneedle two\n")
    (ws / "b.txt").write_text("needle three\n")
    tui = RealCroftPty(croft_bin, ws, f)
    try:
        tui.wait_ready("NORMAL")
        assert tui.wait_status_pos() == (1, 1), "cursor starts on `needle`"

        # Two real Escs followed by a plain key: the parser must emit Esc and
        # keep the `j`, so the cursor moves down one line instead of the Esc
        # lookahead swallowing the key that follows.
        tui.send(b"\x1b\x1bj", settle=0.35)
        assert tui.wait_status_pos() == (2, 1), (
            "Esc Esc j must move down one line:\n" + tui.screen_text()
        )
        tui.send(b"k", settle=0.25)
        assert tui.wait_status_pos() == (1, 1), "k returns to line 1"
        print("Esc Esc keeps the following key (j moved to line 2) OK")

        # Many terminals send Alt+F3 as Meta ESC + SS3 F3 (`ESC ESC O R`).
        # In the editor it must be a key event, never literal `O`/`R` typed
        # into the buffer (which used to enter Insert and insert an R).
        tui.send(b"\x1b\x1bOR", settle=0.35)
        screen = tui.screen_text()
        assert "INSERT" not in screen, f"Meta Alt+F3 must not type or enter Insert:\n{screen}"
        assert "NORMAL" in screen, f"editor must stay in Normal mode:\n{screen}"
        assert tui.wait_status_pos() == (1, 1), "Meta Alt+F3 must not insert or move the caret"
        assert "ROR" not in screen, f"Meta Alt+F3 leaked text into the screen:\n{screen}"
        print("Meta-prefixed Alt+F3 (ESC ESC O R) is a key, not typed R text OK")

        # Ctrl+Alt+F (CSI-u Ctrl+Alt+f) runs Find in Files on the word under
        # the caret.
        tui.send(b"\x1b[102;7u", settle=0.15)
        screen = tui.wait_contains("3 results in 2 files", timeout=5.0)
        assert "SEARCH" in screen, f"Search side bar must open:\n{screen}"
        query_line = next((l for l in screen.splitlines() if "? needle" in l), "")
        assert query_line, f"query must be `needle`:\n{screen}"
        print("Ctrl+Alt+F opened Search on `needle` OK")

        # Vim pane navigation works from the idle Search side bar:
        # Ctrl+W l crosses to the editor (typing `i` there enters Insert),
        # Ctrl+W h returns to Search (typing `i` there is ignored).
        tui.send(b"\x17", settle=0.10)
        tui.send(b"l", settle=0.25)
        tui.send(b"i", settle=0.20)
        screen = tui.screen_text()
        assert "INSERT" in screen, f"Ctrl+W l must reach the editor:\n{screen}"
        tui.send(b"\x1b", settle=0.15)
        assert "NORMAL" in tui.screen_text()
        tui.send(b"\x17", settle=0.10)
        tui.send(b"h", settle=0.25)
        screen = tui.screen_text()
        assert "? needle" in screen, f"Ctrl+W h must return to Search:\n{screen}"
        tui.send(b"i", settle=0.20)
        screen = tui.screen_text()
        assert "INSERT" not in screen, f"idle Search must not take typed text:\n{screen}"
        print("Ctrl+W h/l navigates panes from the Search side bar OK")

        query_line = next((l for l in screen.splitlines() if "? needle" in l), "")
        assert query_line, f"query must still show `needle`:\n{screen}"
        qcol, qrow = screen_cell(screen, "needle", within="? needle")
        idle_styles = [tui.cell_style(qcol - 1 + i, qrow - 1) for i in range(6)]

        # Non-editing: typing, Backspace, Ctrl+A and a bracketed paste leave
        # the query alone and never paint its text as selected.
        tui.send("x", settle=0.15)
        tui.send(b"\x7f", settle=0.15)
        tui.send(b"\x01", settle=0.15)
        tui.send(b"\x1b[200~XYZ\x1b[201~", settle=0.20)
        screen = tui.screen_text()
        assert "? needle" in screen, f"idle query changed:\n{screen}"
        assert "needlex" not in screen and "needleXYZ" not in screen, screen
        assert "3 results in 2 files" in screen, f"search must remain:\n{screen}"
        after_styles = [tui.cell_style(qcol - 1 + i, qrow - 1) for i in range(6)]
        assert idle_styles == after_styles, (
            f"idle query must not show a selection: {idle_styles} vs {after_styles}"
        )
        print("idle panel ignores typing/Backspace/Ctrl+A/paste and selects nothing OK")

        # Alt+J (CSI-u Alt+j) steps to the next search hit and opens it in the
        # preview tab while focus stays in Search. Consecutive presses prove
        # the editor never took the keys: there they would switch tabs.
        tui.send(b"\x1b[106;3u", settle=0.25)
        tui.wait_contains("Opened a.txt at line 2", timeout=3.0)
        assert "SEARCH" in tui.screen_text()
        assert "? needle" in tui.screen_text(), "Alt+J must not edit the query"
        tui.send(b"\x1b[106;3u", settle=0.25)
        tui.wait_contains("Opened b.txt at line 1", timeout=3.0)
        assert "needle three" in tui.screen_text(), "preview must show b.txt content"
        tui.send(b"\x1b[106;3u", settle=0.25)
        tui.wait_contains("Opened a.txt at line 1", timeout=3.0)
        # Alt+K goes back (wrapping from the first hit to the last).
        tui.send(b"\x1b[107;3u", settle=0.25)
        tui.wait_contains("Opened b.txt at line 1", timeout=3.0)
        screen = tui.screen_text()
        assert "SEARCH" in screen, f"Search must keep focus/visibility:\n{screen}"
        assert "? needle" in screen, f"query must stay untouched:\n{screen}"
        print("Alt+J/Alt+K step results and preview while Search keeps focus OK")

        # Every terminal encoding of Alt+F3 steps back one hit from the last
        # hit and keeps Search focused without leaking O/R text.
        for seq, want in [
            (b"\x1b\x1bOR", "Opened a.txt at line 2"),  # Meta ESC + SS3 F3
            (b"\x1b[1;3R", "Opened a.txt at line 1"),  # xterm/kitty modified F3
            (b"\x1b[57366;3u", "Opened b.txt at line 1"),  # kitty CSI-u F3 + Alt
        ]:
            tui.send(seq, settle=0.30)
            screen = tui.wait_contains(want, timeout=3.0)
            assert "SEARCH" in screen and "? needle" in screen, screen
            assert "INSERT" not in screen, f"Alt+F3 typed into the editor:\n{screen}"
        print("Alt+F3 Meta / CSI 1;3R / kitty CSI-u encodings step back OK")

        # F3 (SS3 R) steps forward from the last hit and wraps to the first.
        tui.send(b"\x1bOR", settle=0.25)
        tui.wait_contains("Opened a.txt at line 1", timeout=3.0)
        assert "SEARCH" in tui.screen_text()
        print("F3 steps forward and wraps while Search keeps focus OK")

        # Meta Alt+F3 split across two writes (a read boundary between the
        # ESC ESC prefix and its O R tail) must resolve to one Alt+F3, not an
        # Esc that clears the query plus typed O/R characters.
        tui.send(b"\x1b\x1b", settle=0.01)
        tui.send(b"OR", settle=0.30)
        screen = tui.wait_contains("Opened b.txt at line 1", timeout=3.0)
        assert "SEARCH" in screen and "? needle" in screen, screen
        assert "INSERT" not in screen, f"split Meta Alt+F3 typed into the editor:\n{screen}"
        print("split-write Meta-prefixed Alt+F3 steps back and keeps Search OK")

        # `/` enters editing without selecting the query: the query cells still
        # look like an unselected field, while an explicit Ctrl+A paints a
        # different selection background; typing then appends to `needle`
        # instead of replacing it.
        tui.send("/", settle=0.15)
        tui.send(b"\x01", settle=0.15)  # Ctrl+A in editing does select all
        selected_styles = [tui.cell_style(qcol - 1 + i, qrow - 1) for i in range(6)]
        selection_bg = selected_styles[0][1]
        assert selection_bg != idle_styles[0][1], (
            f"Ctrl+A must paint a selection distinct from the idle field: "
            f"{idle_styles} vs {selected_styles}"
        )
        tui.send(b"\x1b[C", settle=0.15)  # Right drops the selection at the end
        unselected_styles = [tui.cell_style(qcol - 1 + i, qrow - 1) for i in range(6)]
        assert unselected_styles[0][1] != selection_bg, (
            "dropping the selection must restore the unselected field"
        )
        tui.send("x", settle=0.25)
        screen = tui.wait_contains("? needlex", timeout=2.0)
        assert "? x" not in screen, "entering editing must not select all the text"
        print("`/` enters editing with the query unselected (append `needlex`) OK")

        # Focus is still in the Search side bar: F6 returns to the editor so
        # `:qa!` reaches vim's command line and the process exits cleanly.
        tui.send(b"\x1b[17~", settle=0.20)
        assert tui.quit_and_wait() == 0
        assert f.read_text() == "needle one\nneedle two\n", "search must not edit files"
        print("SEARCH KEYBOARD REAL PTY TEST PASSED")
    finally:
        tui.close()
