#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Go to File's prompt glyph and the
Command Palette `>` prefix backspace return.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py) and drives it with real key
bytes:

  * Ctrl+P opens Go to File without a `>` prompt (boxed Croft Black) and
    without a `›` glyph (Croft Loch / surfaces);
  * typing `>` switches to the Command Palette, which shows its `>` prompt;
  * Backspace deletes the `>` prefix and returns to Go to File;
  * typed palette text deletes first, then one more Backspace returns to
    Go to File;
  * the Command Palette opened directly with Ctrl+Shift+P, from the editor's
    right-click menu, or from the settings gear menu also deletes its `>`
    prefix with Backspace and returns to Go to File;
  * `@` (Go to Symbol), `#` (Workspace Symbols) and `:` (Go to Line) also
    delete their text first, then one more Backspace deletes the mode prefix
    and returns to Go to File.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/quick_open_prefix_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/QUICK_OPEN_PREFIX.md.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_P = b"\x10"
CTRL_Q = b"\x11"
CTRL_SHIFT_P = b"\x1b[112;6u"  # CSI-u `p` with Ctrl+Shift (disambiguated keyboard)
BACKSPACE = b"\x7f"
BOXED_GO_TO_FILE = (
    "Go to File \u2014 Esc to close, \u2191/\u2193 or Ctrl+J/K to navigate, Enter to open"
)
BOXED_PALETTE = (
    "Command Palette \u2014 Esc to close, \u2191/\u2193 or Ctrl+J/K to navigate, Enter to run"
)


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 3.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-900:]}")


def make_workspace(ws: Path) -> None:
    (ws / "alpha.txt").write_text("alpha\n")
    (ws / "beta.txt").write_text("beta\n")
    (ws / "gamma.txt").write_text("gamma\n")


def exercise_symbol_prefix_returns(tui: vt.RealCroftPty, boxed: bool, label: str) -> None:
    """From an open, empty Go to File, `@`, `#` and `:` return on Backspace."""

    def at_file_finder(screen: str) -> bool:
        if boxed:
            return BOXED_GO_TO_FILE in screen
        return "Search files by name" in screen

    wait_for(
        tui,
        at_file_finder,
        f"{label}: Go to File is open before the mode checks",
    )

    # `@`: typed symbol text deletes first; one more Backspace deletes the
    # `@` mode prefix and returns to Go to File.
    tui.send("@", settle=0.25)
    wait_for(
        tui,
        lambda s: "Go to Symbol \u2014" in s and not at_file_finder(s),
        f"{label}: `@` opens Go to Symbol",
    )
    tui.send("a", settle=0.20)
    tui.send(BACKSPACE, settle=0.20)
    wait_for(
        tui,
        lambda s: "Go to Symbol \u2014" in s and not at_file_finder(s),
        f"{label}: deleting symbol text keeps Go to Symbol open",
    )
    tui.send(BACKSPACE, settle=0.25)
    wait_for(
        tui,
        lambda s: at_file_finder(s) and "Go to Symbol \u2014" not in s,
        f"{label}: deleting `@` returns to Go to File",
    )

    # `#`: Backspace on the empty workspace-symbols query deletes the `#`
    # prefix and returns to Go to File.
    tui.send("#", settle=0.25)
    wait_for(
        tui,
        lambda s: "Go to Symbol in Workspace" in s and not at_file_finder(s),
        f"{label}: `#` opens Workspace Symbols",
    )
    tui.send(BACKSPACE, settle=0.25)
    wait_for(
        tui,
        lambda s: at_file_finder(s) and "Go to Symbol in Workspace" not in s,
        f"{label}: deleting `#` returns to Go to File",
    )

    # `:`: typed line digits delete first, then deleting the `:` prefix
    # returns to Go to File.
    tui.send(":", settle=0.25)
    tui.wait_contains("Type a line number", timeout=3.0)
    tui.send("1", settle=0.20)
    tui.wait_contains("Go to line 1", timeout=2.0)
    tui.send(BACKSPACE, settle=0.20)
    tui.wait_contains("Type a line number", timeout=2.0)
    tui.send(BACKSPACE, settle=0.25)
    wait_for(
        tui,
        lambda s: at_file_finder(s) and "Type a line number" not in s,
        f"{label}: deleting `:` returns to Go to File",
    )


def finish(tui: vt.RealCroftPty) -> None:
    """Quit cleanly and assert the exit code; `close()` runs in `finally`."""
    rc = tui.quit_and_wait(timeout=5.0)
    assert rc == 0, f"croft exited with {rc}"


def screen_cell(screen: str, needle: str) -> tuple[int, int]:
    """1-based (col, row) of `needle` on the rendered screen."""
    for y, line in enumerate(screen.splitlines(), start=1):
        pos = line.find(needle)
        if pos >= 0:
            return pos + 1, y
    raise AssertionError(f"{needle!r} not on screen:\n{screen}")


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def find_gear(screen: str) -> tuple[int, int]:
    """1-based (col, row) of the settings gear fallback below the heart."""
    lines = screen.splitlines()
    for i, line in enumerate(lines):
        if "\u2665" not in line:
            continue
        for j in range(i + 1, min(i + 4, len(lines))):
            col = lines[j].find("*")
            if col >= 0:
                return col + 1, j + 1
    raise AssertionError(f"settings gear not found:\n{screen}")


def exercise_menu_palettes(croft_bin: str) -> None:
    """Command Palettes opened from the editor menu and settings menu also
    delete their `>` prefix with Backspace and return to Go to File."""
    # Right-click in the editor (non-vim so Ctrl+Q exits cleanly).
    with tempfile.TemporaryDirectory(prefix="croft-qopen-rmenu-") as ws_str:
        ws = Path(ws_str)
        (ws / "alpha.txt").write_text("alpha one\nbeta two\ngamma three\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            rows=40,
            cols=120,
            config={"vim_mode": False},
        )
        try:
            screen = tui.wait_contains("alpha one", timeout=8.0)
            tui.pump(0.40)
            col, row = screen_cell(screen, "alpha one")
            col += 3
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.35)
            screen = wait_for(
                tui,
                lambda s: "Command Palette" in s and "Go to Definition" in s,
                "editor right-click opens the context menu",
            )
            col, row = screen_cell(screen, "Command Palette")
            sgr_left_click(tui, col + 5, row)
            wait_for(
                tui,
                lambda s: "Type a command" in s and "Go to Definition" not in s,
                "the right-click menu opens the Command Palette",
            )
            tui.send(BACKSPACE, settle=0.30)
            wait_for(
                tui,
                lambda s: "Search files by name" in s,
                "Backspace in the right-click palette returns to Go to File",
            )
            tui.send(b"\x1b", settle=0.25)
            tui.send(CTRL_Q, settle=0.10)
            rc = tui.wait_exit(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  Right-click Command Palette: ok")

    # Settings gear menu -> Command Palette.
    with tempfile.TemporaryDirectory(prefix="croft-qopen-gmenu-") as ws_str:
        ws = Path(ws_str)
        (ws / "alpha.txt").write_text("alpha one\n")
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            rows=40,
            cols=120,
            zen=False,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.pump(0.50)
            gear_col, gear_row = find_gear(tui.screen_text())
            sgr_left_click(tui, gear_col, gear_row)
            screen = wait_for(
                tui,
                lambda s: "Color Theme" in s and "Command Palette" in s,
                "the settings gear opens the settings menu",
            )
            col, row = screen_cell(screen, "Command Palette")
            sgr_left_click(tui, col + 5, row)
            wait_for(
                tui,
                lambda s: "Type a command" in s and "Color Theme" not in s,
                "the settings menu opens the Command Palette",
            )
            tui.send(BACKSPACE, settle=0.30)
            wait_for(
                tui,
                lambda s: "Search files by name" in s,
                "Backspace in the settings-menu palette returns to Go to File",
            )
            tui.send(b"\x1b", settle=0.25)
            finish(tui)
        finally:
            tui.close()
    print("  Settings menu Command Palette: ok")


def run_boxed(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-qopen-boxed-") as ws_str:
        ws = Path(ws_str)
        make_workspace(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "alpha.txt",
            config={"theme": "black"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)

            # Ctrl+P: Go to File must not draw a `>` prompt in its input row.
            tui.send(CTRL_P, settle=0.30)
            screen = tui.wait_contains(BOXED_GO_TO_FILE)
            assert "Go to File:" in screen, f"Go to File status missing:\n{screen}"
            lines = screen.splitlines()
            title_y = next(i for i, line in enumerate(lines) if BOXED_GO_TO_FILE in line)
            input_row = lines[title_y + 1]
            assert "\u2502>" not in input_row, (
                f"Go to File input row must not draw a `>` prompt: {input_row!r}\n{screen}"
            )
            assert "\u2502>" in lines[title_y + 3], (
                "the selected file row keeps its `> ` marker:\n" + screen
            )

            # Typing `>` switches to the Command Palette, which keeps its `>` prompt.
            tui.send(">", settle=0.30)
            screen = tui.wait_contains(BOXED_PALETTE)
            lines = screen.splitlines()
            title_y = next(i for i, line in enumerate(lines) if BOXED_PALETTE in line)
            assert "\u2502>" in lines[title_y + 1], (
                "the Command Palette keeps its `>` prompt:\n" + screen
            )

            # Backspace deletes the painted `>` and returns to Go to File.
            tui.send(BACKSPACE, settle=0.30)
            screen = tui.wait_contains(BOXED_GO_TO_FILE)
            assert "Go to File:" in screen, f"back in Go to File:\n{screen}"
            lines = screen.splitlines()
            title_y = next(i for i, line in enumerate(lines) if BOXED_GO_TO_FILE in line)
            assert "\u2502>" not in lines[title_y + 1], (
                "back in Go to File the `>` prompt is gone:\n" + screen
            )

            # Palette query text deletes first; once empty, one more Backspace
            # deletes the `>` prefix and returns to Go to File.
            tui.send(">", settle=0.30)
            tui.wait_contains(BOXED_PALETTE)
            tui.send("gamma", settle=0.25)
            tui.wait_contains("> gamma")
            for _ in range(5):
                tui.send(BACKSPACE, settle=0.12)
            wait_for(
                tui,
                lambda s: BOXED_PALETTE in s and "> gamma" not in s,
                "the palette query to delete to empty",
            )
            tui.send(BACKSPACE, settle=0.30)
            screen = tui.wait_contains(BOXED_GO_TO_FILE)
            lines = screen.splitlines()
            title_y = next(i for i, line in enumerate(lines) if BOXED_GO_TO_FILE in line)
            assert "\u2502>" not in lines[title_y + 1], (
                "after deleting the prefix, Go to File has no `>` prompt:\n" + screen
            )
            exercise_symbol_prefix_returns(tui, True, "boxed")

            # Ctrl+Shift+P opens the Command Palette directly; its `>` prompt
            # is still deletable and Backspace returns to Go to File.
            tui.send(b"\x1b", settle=0.25)
            tui.send(CTRL_SHIFT_P, settle=0.30)
            tui.wait_contains(BOXED_PALETTE)
            tui.send(BACKSPACE, settle=0.30)
            screen = tui.wait_contains(BOXED_GO_TO_FILE)
            assert "Command Palette:" not in screen
            finish(tui)
        finally:
            tui.close()
    print("  boxed theme (Croft Black): ok")


def run_surfaces(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-qopen-loch-") as ws_str:
        ws = Path(ws_str)
        make_workspace(ws)
        # No `theme` override: Croft Loch is the default (surfaces) theme.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=ws / "alpha.txt")
        try:
            tui.wait_ready("NORMAL", timeout=8.0)

            tui.send(CTRL_P, settle=0.30)
            screen = tui.wait_contains("Search files by name")
            input_row = next(
                (line for line in screen.splitlines() if "Search files by name" in line),
                "",
            )
            assert "\u203a" not in input_row, (
                f"Go to File input row must not draw a `\u203a` glyph: {input_row!r}\n{screen}"
            )

            # `>` switches to the palette, which shows its `>` glyph.
            tui.send(">", settle=0.30)
            screen = tui.wait_contains("Type a command")
            input_row = next(
                (line for line in screen.splitlines() if "Type a command" in line),
                "",
            )
            assert "> Type a command" in input_row, (
                f"the Command Palette keeps its `>` glyph: {input_row!r}\n{screen}"
            )

            # Backspace deletes the prefix and returns to Go to File.
            tui.send(BACKSPACE, settle=0.30)
            screen = tui.wait_contains("Search files by name")
            input_row = next(
                (line for line in screen.splitlines() if "Search files by name" in line),
                "",
            )
            assert "\u203a" not in input_row, (
                f"back in Go to File the `\u203a` glyph is gone: {input_row!r}\n{screen}"
            )
            exercise_symbol_prefix_returns(tui, False, "surfaces")

            # Ctrl+Shift+P opens the Command Palette directly; Backspace on
            # its empty query deletes the `>` prompt and returns to Go to File.
            tui.send(b"\x1b", settle=0.25)
            tui.send(CTRL_SHIFT_P, settle=0.30)
            screen = tui.wait_contains("Type a command")
            input_row = next(
                (line for line in screen.splitlines() if "Type a command" in line),
                "",
            )
            assert "> Type a command" in input_row, (
                f"Ctrl+Shift+P shows the palette `>` prompt: {input_row!r}\n{screen}"
            )
            tui.send(BACKSPACE, settle=0.30)
            screen = tui.wait_contains("Search files by name")
            assert "Go to File:" in screen
            finish(tui)
        finally:
            tui.close()
    print("  surfaces theme (Croft Loch): ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Go to File prefix / Command Palette backspace Real PTY test...")
    run_boxed(croft_bin)
    run_surfaces(croft_bin)
    exercise_menu_palettes(croft_bin)
    print("QUICK OPEN PREFIX REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
