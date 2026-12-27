#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for the settings gear menu's Help row.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (the same
RealCroftPty harness as docs/vim_pty_test.py), opens the settings menu with a
real xterm SGR mouse click on the activity bar's gear glyph, checks the rows
(including the new `Help  F1` row), and opens the Keyboard Shortcuts modal from
it. It also verifies the modal matches F1's modal: opened from the menu by
mouse and by keyboard, and opened/closed with real F1 bytes.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/settings_menu_help_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/SETTINGS_MENU.md.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

GEAR_FALLBACK = "*"             # icon_render fallback for ACTIVITY_SETTINGS
F1 = b"\x1bOP"                  # xterm F1
DOWN = b"\x1b[B"
ENTER = b"\r"
SHORTCUTS_TITLE = "Shortcuts \u2014 / to search"
SHORTCUTS_STATUS = "Shortcuts: Esc to close"


def wait_absent(tui: vt.RealCroftPty, needle: str, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if needle not in last:
            return
    raise AssertionError(f"{needle!r} still on screen; tail:\n{last[-800:]}")


def find_gear(screen: str) -> tuple[int, int]:
    """1-based (col, row) of the bottom-anchored gear fallback glyph.

    A terminal without an inline-image protocol sees icon_render's non-PUA
    fallback for the settings gear: `*` in the far-left activity-bar column.
    """
    lines = screen.splitlines()
    for row in range(len(lines) - 1, -1, -1):
        col = lines[row].find(GEAR_FALLBACK)
        if 0 <= col < 4:
            return col + 1, row + 1
    raise AssertionError(f"gear glyph not found:\n{screen}")


def find_menu_row(screen: str, label: str, hint: str) -> tuple[int, int]:
    """1-based (col, row) of the menu row containing `label` and `hint`."""
    for row, line in enumerate(screen.splitlines(), start=1):
        if label in line and hint in line:
            col = line.find(label)
            return col + 1, row
    raise AssertionError(f"menu row {label!r} with {hint!r} not found:\n{screen}")


def sgr_left_click(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Real xterm SGR mouse left press + release at 1-based (col, row)."""
    tui.send(f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m", settle=0.35)


def open_gear_menu(tui: vt.RealCroftPty) -> str:
    gear_col, gear_row = find_gear(tui.screen_text())
    sgr_left_click(tui, gear_col, gear_row)
    screen = tui.wait_contains("Help", timeout=3.0)
    # The menu rows must be in the documented order: Color Theme, Customize
    # Layout, Show GitLens, Command Palette, Help, Update. The shortcut hints
    # are drawn as keycap chips (`Ctrl + K   Ctrl + T`), so match labels plus
    # Help's `F1` hint rather than exact hint spacing.
    labels = (
        "Color Theme",
        "Customize Layout",
        "Show GitLens: on",
        "Command Palette",
        "Help",
        "Update",
    )
    rows: list[tuple[int, str]] = []
    for label in labels:
        for row, line in enumerate(screen.splitlines(), start=1):
            if label not in line:
                continue
            if label == "Help" and "F1" not in line:
                continue
            rows.append((row, label))
            break
        else:
            raise AssertionError(f"gear menu row {label!r} not found:\n{screen}")
    assert [row for row, _ in rows] == sorted(row for row, _ in rows), (
        f"gear menu rows out of order: {rows}\n{screen}"
    )
    assert rows[-1][1] == "Update", f"Update must be the last row: {rows}"
    return screen


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Settings menu Help Real PTY test...")

    with tempfile.TemporaryDirectory(prefix="croft-settings-help-pty-") as ws_str:
        ws = Path(ws_str)
        root_file = ws / "root.txt"
        root_file.write_text("settings-help-file\n")

        # zen=False keeps the activity bar with the gear on screen; 40 rows
        # leaves room for the bottom-anchored gear and icon gaps.
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=root_file,
            zen=False,
            rows=40,
            cols=120,
            env_overrides={"CROFT_UPDATE_URL": "http://127.0.0.1:1/croft"},
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("settings-help-file", timeout=5.0)
            tui.wait_contains(GEAR_FALLBACK, timeout=5.0)

            # 1) Open the gear menu by a real click on the gear glyph; verify
            #    the rows' order and Help's F1 hint.
            screen = open_gear_menu(tui)
            help_col, help_row = find_menu_row(screen, "Help", "F1")

            # 2) Click the Help row: the menu closes and the same Keyboard
            #    Shortcuts modal as F1 appears.
            sgr_left_click(tui, help_col, help_row)
            screen = tui.wait_contains(SHORTCUTS_TITLE, timeout=4.0)
            wait_absent(tui, "Customize Layout", timeout=3.0)
            assert SHORTCUTS_STATUS in screen, f"status missing:\n{screen}"

            # Esc closes the modal and returns to the editor.
            tui.send(b"\x1b", settle=0.20)
            wait_absent(tui, SHORTCUTS_TITLE, timeout=3.0)

            # 3) Open the same modal from the gear menu by keyboard: four
            #    Down presses reach the Help row, Enter selects it.
            open_gear_menu(tui)
            for _ in range(4):
                tui.send(DOWN, settle=0.12)
            tui.send(ENTER, settle=0.35)
            screen = tui.wait_contains(SHORTCUTS_TITLE, timeout=4.0)
            assert SHORTCUTS_STATUS in screen, f"status missing:\n{screen}"
            tui.send(b"\x1b", settle=0.20)
            wait_absent(tui, SHORTCUTS_TITLE, timeout=3.0)

            # 4) Real F1 opens the exact same modal; F1 closes it again.
            tui.send(F1, settle=0.35)
            screen = tui.wait_contains(SHORTCUTS_TITLE, timeout=4.0)
            assert SHORTCUTS_STATUS in screen, f"status missing:\n{screen}"
            tui.send(F1, settle=0.25)
            wait_absent(tui, SHORTCUTS_TITLE, timeout=3.0)

            # 5) Click Update row -> triggers manual remote check toast (Update Check Failed
            #    against unreachable loopback URL) and closes by clicking its Ignore button.
            screen = open_gear_menu(tui)
            upd_col, upd_row = find_menu_row(screen, "Update", "")
            sgr_left_click(tui, upd_col, upd_row)
            wait_absent(tui, "Customize Layout", timeout=3.0)
            screen = tui.wait_contains("Update Check Failed", timeout=6.0)
            ign_col, ign_row = find_menu_row(screen, "Ignore", "")
            sgr_left_click(tui, ign_col, ign_row)
            wait_absent(tui, "Update Check Failed", timeout=3.0)

            assert root_file.read_text() == "settings-help-file\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

    print("SETTINGS MENU HELP REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    main()
