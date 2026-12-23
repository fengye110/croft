#!/usr/bin/env python3
"""Real-environment PTY test for Quick Open (Ctrl+P) navigation and highlight.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives
Go to File with real key bytes:

  * Ctrl+J moves to the next result and Ctrl+K moves to the previous result;
    repeated presses clamp at both ends and never close the finder;
  * the selected result paints a full-width band across the whole card row
    (left accent bar through the right rim, not only the text spans), and
    the band moves with the selection;
  * on a 16-colour terminal (`TERM=xterm`, no COLORTERM) the band is ANSI
    Blue rather than the accent tint that quantizes to the card's ANSI Black,
    and its name/folder inks contrast with it; ordinary rows stay on ANSI
    Black.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/quick_open_nav_highlight_pty_test.py

Set `CROFT_BIN` to test a specific binary.
"""

from __future__ import annotations

import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_P = b"\x10"
CTRL_J = b"\x0a"
CTRL_K = b"\x0b"
ESC = b"\x1b"
ROW_BAR = "\u258e"
CARD_RIGHT = "\u2595"

# xterm's default 16 ANSI slots, matching src/color_depth.rs.
ANSI16 = {
    "ansi0": (0, 0, 0),
    "ansi1": (205, 0, 0),
    "ansi2": (0, 205, 0),
    "ansi3": (205, 205, 0),
    "ansi4": (0, 0, 238),
    "ansi5": (205, 0, 205),
    "ansi6": (0, 205, 205),
    "ansi7": (229, 229, 229),
    "ansi8": (127, 127, 127),
    "ansi9": (255, 0, 0),
    "ansi10": (0, 255, 0),
    "ansi11": (255, 255, 0),
    "ansi12": (92, 92, 255),
    "ansi13": (255, 0, 255),
    "ansi14": (0, 255, 255),
    "ansi15": (255, 255, 255),
}


def make_workspace(ws: Path) -> None:
    (ws / "src").mkdir()
    for name, body in [
        ("alpha.rs", "alpha\n"),
        ("bravo.rs", "bravo\n"),
        ("charlie.rs", "charlie\n"),
        ("delta.rs", "delta\n"),
    ]:
        (ws / "src" / name).write_text(body)


def contrast_ratio(a: tuple[int, int, int], b: tuple[int, int, int]) -> float:
    def luminance(rgb: tuple[int, int, int]) -> float:
        def channel(v: int) -> float:
            s = v / 255.0
            return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4

        r, g, bl = rgb
        return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(bl)

    la, lb = luminance(a), luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def assert_ansi16_row_inks_readable(
    tui: vt.RealCroftPty,
    row: tuple[int, int, int, str],
    what: str,
) -> None:
    """Every text/icon glyph on the selected row clears 4.5:1 on its band."""
    y, left, right, _line = row
    bg = tui.cell_style(left + 10, y)[1]
    assert bg in ANSI16, f"{what}: band {bg} is not an ANSI slot"
    line = tui.screen_text().splitlines()[y]
    checked = 0
    for x in range(left + 1, right):
        if x >= len(line) or line[x].strip() == "":
            continue
        fg = tui.cell_style(x, y)[0]
        if fg not in ANSI16:
            continue
        ratio = contrast_ratio(ANSI16[fg], ANSI16[bg])
        assert ratio >= 4.5, (
            f"{what}: glyph {line[x]!r} at col {x} has {fg} on {bg}, "
            f"contrast {ratio:.2f}:1"
        )
        checked += 1
    assert checked > 0, f"{what}: no readable glyph checked on {line!r}"


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1000:]}")


def find_selected_row(tui: vt.RealCroftPty) -> tuple[int, int, int, str]:
    """(y, left_x, right_x, line) for the Quick Open row wearing ROW_BAR."""
    lines = tui.screen_text().splitlines()
    for y, line in enumerate(lines):
        left = line.find(ROW_BAR)
        if left < 0:
            continue
        right = line.rfind(CARD_RIGHT)
        if right > left:
            return y, left, right, line
    raise AssertionError(f"no selected Quick Open row:\n{tui.screen_text()}")


def wait_selected_row(
    tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0
) -> tuple[int, int, int, str]:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        try:
            row = find_selected_row(tui)
        except AssertionError:
            last = tui.screen_text()
            continue
        if pred(row):
            return row
        last = tui.screen_text()
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1000:]}")


def assert_full_row_band(
    tui: vt.RealCroftPty,
    row: tuple[int, int, int, str],
    expected_bg: str | None,
    what: str,
) -> str:
    """Assert every cell of the selected row carries one visible band."""
    y, left, right, _line = row
    band = tui.cell_style(left + 10, y)[1]
    if expected_bg is not None:
        assert band == expected_bg, f"{what}: row bg {band}, expected {expected_bg}"
    else:
        assert band.startswith("#"), f"{what}: truecolor band expected, got {band}"
    assert band not in ("default", ""), f"{what}: selected row has no band"
    for x in range(left, right + 1):
        got = tui.cell_style(x, y)[1]
        assert got == band, (
            f"{what}: column {x} on row {y} has bg {got}, expected {band}; "
            f"row={row[3]!r}\n{tui.screen_text()}"
        )
    assert tui.cell_style(left, y)[0] != band, (
        f"{what}: the accent bar must stand off the band"
    )
    return band


def exercise(croft_bin: str, ansi16: bool) -> None:
    label = "16-colour" if ansi16 else "truecolor"
    env = {"TERM": "xterm", "COLORTERM": None} if ansi16 else None
    expected_band = "ansi4" if ansi16 else None
    with tempfile.TemporaryDirectory(prefix=f"croft-qopen-{label}-") as ws_str:
        ws = Path(ws_str)
        make_workspace(ws)
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "src" / "alpha.rs",
            env_overrides=env,
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)

            # Ctrl+P opens Go to File; all four files match the typed `a`.
            tui.send(CTRL_P, settle=0.35)
            tui.wait_contains("Search files by name", timeout=4.0)
            wait_for(
                tui,
                lambda s: (
                    "Ctrl+J/Ctrl+K navigate" in s
                    and "@ symbol" in s
                    and ("# workspace" in s)
                    and ": line" in s
                    and ("> cmd" in s or "> command" in s)
                ),
                f"{label}: Go to File footer advertises Ctrl+J/Ctrl+K and modes",
            )
            tui.send("a", settle=0.30)
            tui.wait_contains("4 matches", timeout=4.0)
            tui.pump(0.15)

            first = wait_selected_row(
                tui,
                lambda row: True,
                "the first selected Quick Open result",
            )
            y0, left, right, line0 = first
            assert "src" in line0, f"{label}: the selected row should show its folder"
            band0 = assert_full_row_band(tui, first, expected_band, f"{label} first")
            if ansi16:
                assert_ansi16_row_inks_readable(tui, first, f"{label} first")
            below = tui.cell_style(left + 10, y0 + 1)[1]
            if ansi16:
                assert below == "ansi0", (
                    f"{label}: unselected rows keep ANSI black, got {below}"
                )
            assert below != band0, f"{label}: the row below must not wear the band"

            # Ctrl+J: selection moves down one row; the full-row band moves
            # with it and the old row returns to the card body.
            tui.send(CTRL_J, settle=0.30)
            second = wait_selected_row(
                tui,
                lambda row: row[0] == y0 + 1,
                "Ctrl+J to select the next result",
            )
            y1, left1, right1, line1 = second
            band1 = assert_full_row_band(tui, second, expected_band, f"{label} next")
            if ansi16:
                assert_ansi16_row_inks_readable(tui, second, f"{label} next")
            assert line1 != line0, f"{label}: Ctrl+J moved the selection"
            old_bg = tui.cell_style(left + 10, y0)[1]
            assert old_bg != band1, f"{label}: old row lost the band"
            if ansi16:
                assert old_bg == "ansi0", f"{label}: old row bg {old_bg}"
            assert "4 matches" in tui.screen_text(), (
                f"{label}: Ctrl+J must stay in Go to File:\n{tui.screen_text()}"
            )

            # Ctrl+K: selection moves back up to the first result, with the
            # whole row banded again; another Ctrl+K at the top clamps and
            # does not arm the chord leader or close the finder.
            tui.send(CTRL_K, settle=0.30)
            back = wait_selected_row(
                tui,
                lambda row: row[0] == y0 and row[3] == line0,
                "Ctrl+K to select the previous result",
            )
            assert_full_row_band(tui, back, expected_band, f"{label} back")
            tui.send(CTRL_K, settle=0.30)
            tui.pump(0.10)
            top = find_selected_row(tui)
            assert top[0] == y0 and top[3] == line0, (
                f"{label}: Ctrl+K clamps at the first result; got {top!r}"
            )
            assert "4 matches" in tui.screen_text(), (
                f"{label}: Ctrl+K must keep Go to File open:\n{tui.screen_text()}"
            )

            # Ctrl+J walks to the last result and clamps there, still banded.
            y = y0
            for _ in range(8):
                tui.send(CTRL_J, settle=0.22)
                tui.pump(0.06)
                row = find_selected_row(tui)
                if row[0] == y:
                    break
                y = row[0]
            else:
                raise AssertionError(
                    f"{label}: Ctrl+J never reached the last result:\n{tui.screen_text()}"
                )
            last = find_selected_row(tui)
            assert_full_row_band(tui, last, expected_band, f"{label} last")
            if ansi16:
                assert_ansi16_row_inks_readable(tui, last, f"{label} last")
            tui.send(CTRL_J, settle=0.25)
            tui.pump(0.10)
            clamped = find_selected_row(tui)
            assert clamped[0] == last[0], (
                f"{label}: Ctrl+J clamps at the last result; got {clamped!r}"
            )
            assert "4 matches" in tui.screen_text(), (
                f"{label}: Ctrl+J must not toggle the terminal pane:\n{tui.screen_text()}"
            )

            # Esc closes the finder; the binary exits cleanly.
            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda screen: "4 matches" not in screen
                and "Search files by name" not in screen,
                "Esc to close Go to File",
            )
            rc = tui.quit_and_wait(timeout=5.0)
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print(f"  {label}: ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Quick Open navigation and full-row highlight Real PTY test...")
    exercise(croft_bin, ansi16=False)
    exercise(croft_bin, ansi16=True)
    print("QUICK OPEN NAVIGATION/HIGHLIGHT REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
