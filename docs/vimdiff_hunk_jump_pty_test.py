#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for vimdiff hunk / conflict navigation.

Spawns the actual `croft` binary in a Linux pseudo-terminal (reusing the
`RealCroftPty` harness from docs/vim_pty_test.py) and drives real terminal
bytes to prove:

  * a two-file diff (two multi-line hunks), with Vim off and on:
    `Alt+Down` / `Alt+Up` are the diff view's hunk jump chords in every Vim
    mode (Normal, Command, Search, pending find/count, Visual; a jump drops
    the transient Vim state and Visual does not survive), never wrapping
    inside one file (Alt+Up at the first hunk and Alt+Down at the last stay
    put); xterm, kitty CSI-u, Meta-prefixed, Press/Repeat/split-arrival
    encodings all work while Release and incomplete prefixes do not; the
    retired `F7` / `Shift+F7` / `CSI 31~` / `Ctrl+Alt+arrows` / Ctrl-only
    arrows no longer jump a diff; the footer `: n/m` tracks every jump;
  * the merge editor (a diff3 marker file with two multi-line conflicts):
    `F7` / `Shift+F7` and `Ctrl+Alt+Down` / `Ctrl+Alt+Up` hop conflicts with
    wrap from inside a conflict block (the chords must not fall through to
    bare `Alt+Up/Down` source-pane scrolling); macOS `Cmd+Opt+Up/Down`
    (`CSI 1;11A/B`) hops too; xterm, kitty, Meta, split, Repeat and Release
    encodings behave the same; `Ctrl+Alt+Shift+Down` starts column selection
    rather than hopping, and while Vim's `:`/`/` line or a pending prefix is
    open the chords go to Vim instead of hopping;
  * a plain editor tab with marker-only conflicts: `F7` / `Shift+F7` and
    `Ctrl+Alt+Up/Down` (macOS `Cmd+Opt+Up/Down`) hop conflicts with wrap,
    skipping the block under the caret, across xterm / kitty / Meta / split /
    Repeat encodings (Release ignored); `Ctrl+Alt+Shift+Down` starts column
    selection rather than hopping, and Vim's `:`/`/` line or a pending prefix
    keeps the chords for Vim;
  * the user-reported `Shift+F7` encoding `CSI 31~` is decoded by crossterm
    itself as Shift+F7 (the vendor parser test covers `CSI 29~` staying F14)
    and hops to the previous conflict in the merge editor and a marker-only
    conflict buffer (diff views ignore F7/Shift+F7), including split arrival;
  * the Ctrl-only fallback (`CSI 1;5A/B` / kitty `57419;57420;5u`), sent by
    terminals/SSH clients that drop `Alt` from `Ctrl+Alt+arrows`, hops hunks
    and conflicts the same way in all three views, including Press/Repeat/
    Release, split arrival, and yielding to Vim `:`/`/` lines and pending
    prefixes. While a word-completion popup or live inline ghost text owns
    `Ctrl+Down`, plain `Ctrl+Down` moves the completion selection / accepts
    the next suggested line instead of hopping (both in a conflicted buffer
    and in the merge editor's Result), while `Ctrl+Alt+Down` still hops.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/vimdiff_hunk_jump_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/VIM_TESTING.md.
"""

from __future__ import annotations

import json
import re
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

# F7 / Shift+F7 encodings
F7_XTERM = b"\x1b[18~"
F7_KITTY = b"\x1b[57370u"
F7_XTERM_PRESS = b"\x1b[18;1:1~"
F7_XTERM_REPEAT = b"\x1b[18;1:2~"
F7_XTERM_RELEASE = b"\x1b[18;1:3~"
SHIFT_F7_XTERM = b"\x1b[18;2~"
SHIFT_F7_XTERM_PRESS = b"\x1b[18;2:1~"
SHIFT_F7_XTERM_REPEAT = b"\x1b[18;2:2~"
SHIFT_F7_XTERM_RELEASE = b"\x1b[18;2:3~"
SHIFT_F7_KITTY = b"\x1b[57370;2u"
SHIFT_F7_KITTY_PRESS = b"\x1b[57370;2:1u"
SHIFT_F7_KITTY_REPEAT = b"\x1b[57370;2:2u"
SHIFT_F7_KITTY_RELEASE = b"\x1b[57370;2:3u"
SHIFT_F7_META = b"\x1b\x1b[18;2~"
# Some terminals/SSH clients encode Shift+F7 as CSI 31~ (user-reported
# `cat -v` output `^[[31~`); the patched crossterm parser decodes it directly
# as Shift+F7 (CSI 29~ stays F14).
SHIFT_F7_CSI31 = b"\x1b[31~"

# Ctrl+Alt+Up/Down encodings (and macOS Cmd+Opt = Super+Alt)
CTRL_ALT_UP_XTERM = b"\x1b[1;7A"
CTRL_ALT_DOWN_XTERM = b"\x1b[1;7B"
CTRL_ALT_UP_XTERM_PRESS = b"\x1b[1;7:1A"
CTRL_ALT_DOWN_XTERM_PRESS = b"\x1b[1;7:1B"
CTRL_ALT_UP_XTERM_REPEAT = b"\x1b[1;7:2A"
CTRL_ALT_DOWN_XTERM_REPEAT = b"\x1b[1;7:2B"
CTRL_ALT_UP_XTERM_RELEASE = b"\x1b[1;7:3A"
CTRL_ALT_DOWN_XTERM_RELEASE = b"\x1b[1;7:3B"
CTRL_ALT_UP_KITTY = b"\x1b[57419;7u"
CTRL_ALT_DOWN_KITTY = b"\x1b[57420;7u"
CTRL_ALT_UP_META = b"\x1b\x1b[1;5A"
CTRL_ALT_DOWN_META = b"\x1b\x1b[1;5B"
# Ctrl-only arrows: some terminals/SSH clients drop Alt from Ctrl+Alt+arrows
# and send CSI 1;5A/B (or the kitty CSI-u form with modifier 5) instead.
CTRL_UP_XTERM = b"\x1b[1;5A"
CTRL_DOWN_XTERM = b"\x1b[1;5B"
CTRL_UP_XTERM_PRESS = b"\x1b[1;5:1A"
CTRL_DOWN_XTERM_PRESS = b"\x1b[1;5:1B"
CTRL_UP_XTERM_RELEASE = b"\x1b[1;5:3A"
CTRL_DOWN_XTERM_RELEASE = b"\x1b[1;5:3B"
CTRL_UP_KITTY = b"\x1b[57419;5u"
CTRL_DOWN_KITTY = b"\x1b[57420;5u"
CTRL_DOWN_KITTY_PRESS = b"\x1b[57420;5:1u"
CTRL_UP_KITTY_RELEASE = b"\x1b[57419;5:3u"
CTRL_DOWN_KITTY_RELEASE = b"\x1b[57420;5:3u"
CTRL_SPACE_KITTY = b"\x1b[32;5u"  # word-based completion popup
CMD_OPT_UP_XTERM = b"\x1b[1;11A"
CMD_OPT_DOWN_XTERM = b"\x1b[1;11B"
CMD_OPT_UP_KITTY = b"\x1b[57419;11u"
CMD_OPT_DOWN_KITTY = b"\x1b[57420;11u"
ALT_UP_XTERM = b"\x1b[1;3A"
ALT_DOWN_XTERM = b"\x1b[1;3B"
ALT_UP_XTERM_PRESS = b"\x1b[1;3:1A"
ALT_DOWN_XTERM_PRESS = b"\x1b[1;3:1B"
ALT_UP_XTERM_REPEAT = b"\x1b[1;3:2A"
ALT_DOWN_XTERM_REPEAT = b"\x1b[1;3:2B"
ALT_UP_XTERM_RELEASE = b"\x1b[1;3:3A"
ALT_DOWN_XTERM_RELEASE = b"\x1b[1;3:3B"
ALT_UP_KITTY = b"\x1b[57419;3u"
ALT_DOWN_KITTY = b"\x1b[57420;3u"
ALT_UP_KITTY_PRESS = b"\x1b[57419;3:1u"
ALT_DOWN_KITTY_PRESS = b"\x1b[57420;3:1u"
ALT_UP_KITTY_REPEAT = b"\x1b[57419;3:2u"
ALT_DOWN_KITTY_REPEAT = b"\x1b[57420;3:2u"
ALT_UP_KITTY_RELEASE = b"\x1b[57419;3:3u"
ALT_DOWN_KITTY_RELEASE = b"\x1b[57420;3:3u"
ALT_UP_META = b"\x1b\x1b[A"
ALT_DOWN_META = b"\x1b\x1b[B"

CTRL_SHIFT_P = b"\x1b[112;6u"  # command palette

DIFF3_CONFLICT = (
    "alpha\n"
    "<<<<<<< HEAD\n"
    "main-one\n"
    "||||||| base\n"
    "base-one-a\n"
    "base-one-b\n"
    "=======\n"
    "feature-one\n"
    ">>>>>>> feature\n"
    "middle\n"
    "<<<<<<< HEAD\n"
    "main-two\n"
    "||||||| base\n"
    "base-two-a\n"
    "base-two-b\n"
    "=======\n"
    "feature-two\n"
    ">>>>>>> feature\n"
    "omega\n"
)


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 6.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1400:]}")


def status_line(tui: vt.RealCroftPty) -> str:
    lines = tui.screen_text().splitlines()
    return lines[-1].strip() if lines else ""


def cursor_line(tui: vt.RealCroftPty) -> int | None:
    m = re.search(r"Ln (\d+), Col (\d+)", status_line(tui))
    return int(m.group(1)) if m else None


def diff_footer(tui: vt.RealCroftPty) -> str:
    """The diff footer row ending with the `: n/m` hunk counter."""
    for line in tui.screen_text().splitlines():
        r = line.rstrip()
        if re.search(r":\s*(\d+)/(\d+)\s*$", r) and ("Alt" in r or "next" in r):
            return r
    return ""


def diff_counter(tui: vt.RealCroftPty) -> str | None:
    """The `: n/m` hunk counter at the end of the diff footer."""
    for line in tui.screen_text().splitlines():
        m = re.search(r":\s*(\d+)/(\d+)\s*$", line.rstrip())
        if m and ("Alt" in line or "next" in line):
            return f"{m.group(1)}/{m.group(2)}"
    return None


def wait_counter(tui: vt.RealCroftPty, want: str, what: str) -> None:
    deadline = time.monotonic() + 3.0
    last = None
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = diff_counter(tui)
        if last == want:
            return
    raise AssertionError(f"{what}: expected diff counter : {want}, saw {last}\n{tui.screen_text()[-1400:]}")


def assert_counter_after(tui: vt.RealCroftPty, seq: bytes, want: str, what: str) -> None:
    tui.send(seq, settle=0.45)
    wait_counter(tui, want, what)


def send_chunked(tui: vt.RealCroftPty, prefix: bytes, tail: bytes) -> None:
    tui.send(prefix, settle=0.12)
    tui.pump(0.12)
    tui.send(tail, settle=0.45)


def reset_inside_hunk0(tui: vt.RealCroftPty) -> None:
    """Park the Vim caret on the second row of hunk 0 (inside the block)."""
    tui.send(b"gg", settle=0.25)
    tui.send(b"]c", settle=0.35)
    tui.send(b"j", settle=0.25)
    wait_counter(tui, "1/2", "reset to inside hunk 0")


def run_two_file_diff(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-vimdiff-twofile-") as ws_str:
        ws = Path(ws_str)
        left = ws / "left.txt"
        right = ws / "right.txt"
        left_lines = [f"L{i:02d}" for i in range(90)]
        right_lines = list(left_lines)
        for i in range(20, 23):
            right_lines[i] = f"CHANGE {i}"
        for i in range(40, 42):
            right_lines[i] = f"CHANGE {i}"
        left_text = "\n".join(left_lines) + "\n"
        right_text = "\n".join(right_lines) + "\n"
        left.write_text(left_text)
        right.write_text(right_text)
        tui = None
        try:
            tui = vt.RealCroftPty(
                croft_bin, ws, open_file=left, config={"vim_mode": False}, cols=160, rows=36
            )
            wait_for(tui, lambda s: "L00" in s, "left file open", 8.0)
            tui.pump(0.25)
            # Compare With Selected (Ctrl+K S) on left, then open right via Quick Open.
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("s", settle=0.40)
            wait_for(tui, lambda s: "Selected left.txt for compare" in s, "left selected for compare")
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("right", settle=0.35)
            wait_for(tui, lambda s: "right.txt" in s, "right found in Quick Open")
            tui.send(b"\r", settle=0.70)
            wait_for(tui, lambda s: "L01" in s and "CHANGE 20" in s, "right file open")
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("c", settle=0.50)
            wait_for(
                tui,
                lambda s: "CHANGE 20" in s and diff_counter(tui) == "1/2",
                "two-file diff with two hunks",
            )

            # Vim starts off, yet the Alt chords and their hints are already
            # active (they do not depend on Vim mode).
            ftext = diff_footer(tui)
            compact = re.sub(r"\s+", "", ftext)
            for want in (
                "Alt+\u2193",
                "Alt+\u2191",
                "Alt+\u2192",
                "Alt+\u2190",
                "leftoverright",
                "rightoverleft",
            ):
                assert want in compact, f"Vim-off diff footer must show {want}: {ftext!r}"
            assert "F7" not in compact and "Ctrl+Alt" not in compact, (
                f"the retired F7/Ctrl+Alt hints must be gone: {ftext!r}"
            )

            # With no caret yet, the first Alt+Down anchors on the middle of
            # the initial viewport (hunk 0, counter stays 1/2) or lands on
            # hunk 1 if the view was already centred. Either way park the
            # caret on hunk 0 for the encoding matrix below.
            tui.send(ALT_DOWN_XTERM, settle=0.45)
            if diff_counter(tui) == "2/2":
                wait_counter(tui, "2/2", "first Alt+Down lands on hunk 1")
                tui.send(ALT_UP_XTERM, settle=0.40)
            wait_counter(tui, "1/2", "park on hunk 1 before the encoding matrix")

            # Vim off: xterm, kitty CSI-u, Meta-prefixed, Press and Repeat
            # encodings jump hunks; Release is ignored. Repeat is sent from
            # hunk 1 so it must actually move to hunk 2 (not pass by staying).
            for label, seq, want in [
                ("xterm Alt+Down", ALT_DOWN_XTERM, "2/2"),
                ("xterm Alt+Up", ALT_UP_XTERM, "1/2"),
                ("kitty Alt+Down", ALT_DOWN_KITTY, "2/2"),
                ("kitty Alt+Up", ALT_UP_KITTY, "1/2"),
                ("Meta Alt+Down", ALT_DOWN_META, "2/2"),
                ("Meta Alt+Up", ALT_UP_META, "1/2"),
                ("xterm Alt+Down press", ALT_DOWN_XTERM_PRESS, "2/2"),
                ("xterm Alt+Up", ALT_UP_XTERM, "1/2"),
                ("xterm Alt+Down repeat", ALT_DOWN_XTERM_REPEAT, "2/2"),
                ("kitty Alt+Up", ALT_UP_KITTY, "1/2"),
                ("kitty Alt+Down press", ALT_DOWN_KITTY_PRESS, "2/2"),
                ("kitty Alt+Up", ALT_UP_KITTY, "1/2"),
                ("kitty Alt+Down repeat", ALT_DOWN_KITTY_REPEAT, "2/2"),
            ]:
                tui.send(seq, settle=0.40)
                wait_counter(tui, want, f"Vim off {label}")
            # 不改回绕语义：已停在最后一个 hunk 时 Alt+Down 保持 2/2，回绕
            # 到第一个 hunk 属于旧行为。
            tui.send(ALT_DOWN_XTERM, settle=0.40)
            wait_counter(tui, "2/2", "xterm Alt+Down at the last hunk stays put")
            tui.send(ALT_UP_XTERM, settle=0.40)
            wait_counter(tui, "1/2", "Vim off back to hunk 1 before Release checks")
            for label, seq in [
                ("xterm Alt+Down release", ALT_DOWN_XTERM_RELEASE),
                ("kitty Alt+Down release", ALT_DOWN_KITTY_RELEASE),
            ]:
                tui.send(seq, settle=0.35)
                tui.pump(0.15)
                assert diff_counter(tui) == "1/2", (
                    f"Vim off {label}: Release must not jump; saw {diff_counter(tui)}"
                )
            # Incomplete prefix must not jump; completing it jumps once.
            tui.send(b"\x1b[1;3", settle=0.15)
            tui.pump(0.15)
            assert diff_counter(tui) == "1/2", (
                f"incomplete Alt+Down prefix must not jump; saw {diff_counter(tui)}"
            )
            tui.send(b"B", settle=0.45)
            wait_counter(tui, "2/2", "split Alt+Down completes the jump")
            tui.send(ALT_UP_XTERM, settle=0.40)
            wait_counter(tui, "1/2", "Vim off back to hunk 1")
            tui.send(ALT_DOWN_XTERM, settle=0.40)
            wait_counter(tui, "2/2", "Vim off back to hunk 2 before split Alt+Up")
            tui.send(b"\x1b[57419;3", settle=0.15)
            tui.pump(0.15)
            assert diff_counter(tui) == "2/2", "incomplete kitty Alt+Up must not jump"
            tui.send(b"u", settle=0.45)
            wait_counter(tui, "1/2", "split kitty Alt+Up jumps back to hunk 1")

            # With Vim off the retired diff chords are inert too.
            for label, seq in [
                ("F7", F7_XTERM),
                ("Shift+F7", SHIFT_F7_XTERM),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 CSI 31~", SHIFT_F7_CSI31),
                ("F14 CSI 29~", b"\x1b[29~"),
                ("Ctrl+Alt+Down", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Alt+Up", CTRL_ALT_UP_XTERM),
                ("Ctrl+Down", CTRL_DOWN_XTERM),
                ("Ctrl+Up", CTRL_UP_XTERM),
            ]:
                if diff_counter(tui) != "1/2":
                    tui.send(ALT_UP_XTERM, settle=0.35)
                    wait_counter(tui, "1/2", "park on hunk 1 before retired chord")
                tui.send(seq, settle=0.35)
                tui.pump(0.10)
                assert diff_counter(tui) == "1/2", (
                    f"Vim off {label} must not jump a diff hunk; saw {diff_counter(tui)}"
                )

            # Enable Vim through the Command Palette (the real user path).
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("toggle vim", settle=0.35)
            tui.wait_contains("Toggle Vim Mode")
            tui.send(b"\r", settle=0.60)
            wait_for(tui, lambda s: "NORMAL" in s and diff_counter(tui) == "1/2", "Vim on in diff")

            # --- Vim on: Alt+Down from inside hunk 0 jumps to hunk 1;
            # Alt+Up from inside hunk 1 jumps back to hunk 0. Within one file
            # both chords stop at the ends instead of wrapping. ---------------
            def reset_inside_hunk1(tui: vt.RealCroftPty) -> None:
                reset_inside_hunk0(tui)
                tui.send(ALT_DOWN_XTERM, settle=0.45)
                wait_counter(tui, "2/2", "advance to hunk 1")
                tui.send(b"j", settle=0.25)

            for label, seq in [
                ("Alt+Down xterm", ALT_DOWN_XTERM),
                ("Alt+Down xterm press", ALT_DOWN_XTERM_PRESS),
                ("Alt+Down xterm repeat", ALT_DOWN_XTERM_REPEAT),
                ("Alt+Down kitty", ALT_DOWN_KITTY),
                ("Alt+Down kitty press", ALT_DOWN_KITTY_PRESS),
                ("Alt+Down kitty repeat", ALT_DOWN_KITTY_REPEAT),
                ("Alt+Down meta", ALT_DOWN_META),
            ]:
                reset_inside_hunk0(tui)
                assert_counter_after(tui, seq, "2/2", f"{label} from inside hunk 0")
                assert "NORMAL" in tui.screen_text()

            for label, seq in [
                ("Alt+Up xterm", ALT_UP_XTERM),
                ("Alt+Up xterm press", ALT_UP_XTERM_PRESS),
                ("Alt+Up xterm repeat", ALT_UP_XTERM_REPEAT),
                ("Alt+Up kitty", ALT_UP_KITTY),
                ("Alt+Up kitty press", ALT_UP_KITTY_PRESS),
                ("Alt+Up kitty repeat", ALT_UP_KITTY_REPEAT),
                ("Alt+Up meta", ALT_UP_META),
            ]:
                reset_inside_hunk1(tui)
                assert_counter_after(tui, seq, "1/2", f"{label} from inside hunk 1")
                assert "NORMAL" in tui.screen_text()

            # 首尾不回绕：hunk 0 上 Alt+Up 保持 1/2，hunk 1 上 Alt+Down 保持 2/2。
            reset_inside_hunk0(tui)
            for label, seq in [
                ("Alt+Up xterm", ALT_UP_XTERM),
                ("Alt+Up kitty", ALT_UP_KITTY),
                ("Alt+Up meta", ALT_UP_META),
            ]:
                tui.send(seq, settle=0.40)
                wait_counter(tui, "1/2", f"{label} at hunk 0 stays put (no wrap)")
                assert "NORMAL" in tui.screen_text()
            reset_inside_hunk1(tui)
            for label, seq in [
                ("Alt+Down xterm", ALT_DOWN_XTERM),
                ("Alt+Down kitty", ALT_DOWN_KITTY),
                ("Alt+Down meta", ALT_DOWN_META),
            ]:
                tui.send(seq, settle=0.40)
                wait_counter(tui, "2/2", f"{label} at hunk 1 stays put (no wrap)")
                assert "NORMAL" in tui.screen_text()

            # Release events are ignored on both Alt+Down and Alt+Up; probe
            # Alt+Up from hunk 1 so a wrongly treated Release would be visible.
            for label, seq, setup, want in [
                ("Alt+Down xterm release", ALT_DOWN_XTERM_RELEASE, reset_inside_hunk0, "1/2"),
                ("Alt+Up xterm release", ALT_UP_XTERM_RELEASE, reset_inside_hunk1, "2/2"),
                ("Alt+Down kitty release", ALT_DOWN_KITTY_RELEASE, reset_inside_hunk0, "1/2"),
                ("Alt+Up kitty release", ALT_UP_KITTY_RELEASE, reset_inside_hunk1, "2/2"),
            ]:
                setup(tui)
                tui.send(seq, settle=0.40)
                tui.pump(0.15)
                assert diff_counter(tui) == want, (
                    f"{label}: Release must not jump; saw {diff_counter(tui)}"
                )

            # Split / incomplete sequences: an unfinished prefix must not
            # jump; completing it with the final byte performs the jump once.
            for label, prefix, tail in [
                ("xterm Alt+Down", b"\x1b[1;3", b"B"),
                ("kitty Alt+Down", b"\x1b[57420;3", b"u"),
            ]:
                reset_inside_hunk0(tui)
                tui.send(prefix, settle=0.15)
                tui.pump(0.15)
                assert diff_counter(tui) == "1/2", (
                    f"{label}: incomplete prefix must not jump; saw {diff_counter(tui)}"
                )
                tui.send(tail, settle=0.45)
                wait_counter(tui, "2/2", f"{label}: split arrival jumps")
            for label, prefix, tail in [
                ("xterm Alt+Up", b"\x1b[1;3", b"A"),
                ("kitty Alt+Up", b"\x1b[57419;3", b"u"),
            ]:
                reset_inside_hunk1(tui)
                tui.send(prefix, settle=0.15)
                tui.pump(0.15)
                assert diff_counter(tui) == "2/2", (
                    f"{label}: incomplete prefix must not jump; saw {diff_counter(tui)}"
                )
                tui.send(tail, settle=0.45)
                wait_counter(tui, "1/2", f"{label}: split arrival jumps back")

            # --- Every Vim mode: the Alt chord jumps and clears that state -----
            for label, enter, seq, want in [
                ("command line", b":", ALT_DOWN_XTERM, "2/2"),
                ("command line kitty", b":", ALT_DOWN_KITTY, "2/2"),
                ("search line", b"/", ALT_DOWN_XTERM, "2/2"),
                ("search line kitty", b"/", ALT_DOWN_KITTY, "2/2"),
                ("pending find", b"f", ALT_DOWN_XTERM, "2/2"),
                ("pending operator", b"d", ALT_DOWN_META, "2/2"),
                ("pending count", b"2", ALT_DOWN_XTERM, "2/2"),
                ("Visual char", b"v", ALT_DOWN_XTERM, "2/2"),
                ("Visual line", b"V", ALT_DOWN_XTERM, "2/2"),
            ]:
                reset_inside_hunk0(tui)
                tui.send(enter, settle=0.25)
                tui.send(seq, settle=0.45)
                wait_counter(tui, want, f"{label}: Alt chord jumps")
                scr = wait_for(
                    tui,
                    lambda s: "NORMAL" in s
                    and "V-LINE" not in s
                    and "VISUAL" not in s
                    and "V-BLOCK" not in s,
                    f"{label}: Alt chord leaves clean Normal mode",
                )
                assert not scr.endswith(":"), f"{label}: command line must close"

            # 不回绕后 `2` + Alt+Down 无论是否丢弃 count 都会停在 2/2，无法从
            # counter 区分；pending count 状态由上面的模式矩阵覆盖。

            # The retired diff chords do not jump with Vim on either.
            for label, seq in [
                ("F7", F7_XTERM),
                ("Shift+F7", SHIFT_F7_XTERM),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 CSI 31~", SHIFT_F7_CSI31),
                ("F14 CSI 29~", b"\x1b[29~"),
                ("Ctrl+Alt+Down", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Alt+Up", CTRL_ALT_UP_XTERM),
                ("Ctrl+Down", CTRL_DOWN_XTERM),
                ("Ctrl+Up", CTRL_UP_XTERM),
            ]:
                reset_inside_hunk0(tui)
                tui.send(seq, settle=0.35)
                tui.pump(0.15)
                assert diff_counter(tui) == "1/2", (
                    f"Vim on {label} must not jump a diff hunk; saw {diff_counter(tui)}"
                )
                scr = tui.screen_text()
                assert "NORMAL" in scr, f"Vim on {label} must leave Normal mode"

            # Jumping never rewrites either file.
            assert left.read_text() == left_text, "Alt hunk jumps must not touch left.txt"
            assert right.read_text() == right_text, "Alt hunk jumps must not touch right.txt"

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            if tui is not None:
                tui.close()
    print("  two-file vimdiff hunk navigation ok")


def merge_conflict_number(tui: vt.RealCroftPty) -> int | None:
    m = re.search(r"Conflict (\d+) of 2", status_line(tui))
    return int(m.group(1)) if m else None


def merge_goto_start(tui: vt.RealCroftPty, n: int) -> None:
    """Land the caret on conflict `n`'s tracked start row via repeated F7."""
    want_ln = 2 if n == 1 else 5
    for _ in range(8):
        tui.pump(0.05)
        if merge_conflict_number(tui) == n and cursor_line(tui) == want_ln:
            return
        tui.send(F7_XTERM, settle=0.35)
    raise AssertionError(
        f"could not reach Conflict {n} start (Ln {want_ln}); status: {status_line(tui)}"
    )


def merge_inside(tui: vt.RealCroftPty, n: int) -> None:
    """Put the Vim caret inside the second line of conflict `n`."""
    merge_goto_start(tui, n)
    tui.send(b"j", settle=0.30)
    want_ln = (2 if n == 1 else 5) + 1
    assert cursor_line(tui) == want_ln, (
        f"expected caret inside conflict {n} at Ln {want_ln}; status: {status_line(tui)}"
    )


def assert_merge_after(
    tui: vt.RealCroftPty, seq: bytes, start: int, want: int, what: str
) -> None:
    merge_inside(tui, start)
    tui.send(seq, settle=0.45)
    tui.pump(0.10)
    got_n = merge_conflict_number(tui)
    assert got_n == want, (
        f"{what}: expected Conflict {want} of 2, saw {got_n} ({status_line(tui)})"
    )


def run_merge_editor(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-vimdiff-merge-") as ws_str:
        ws = Path(ws_str)
        conflict = ws / "conflict.txt"
        conflict.write_text(DIFF3_CONFLICT)
        # Vim is on by default in RealCroftPty; the merge editor opens from
        # the Command Palette, as it does for a user.
        tui = vt.RealCroftPty(croft_bin, ws, open_file=conflict, cols=160, rows=40)
        try:
            wait_for(tui, lambda s: "NORMAL" in s and "alpha" in s, "conflict file open", 8.0)
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("merge open", settle=0.35)
            tui.wait_contains("Merge: Open Merge Editor")
            tui.send(b"\r", settle=0.70)
            wait_for(tui, lambda s: "Merge editor:" in s, "merge editor open")

            # --- Previous chords skip the conflict under the caret ---------
            for label, seq in [
                ("Shift+F7 xterm", SHIFT_F7_XTERM),
                ("Shift+F7 xterm press", SHIFT_F7_XTERM_PRESS),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 kitty press", SHIFT_F7_KITTY_PRESS),
                ("Shift+F7 meta", SHIFT_F7_META),
                ("Shift+F7 repeat", SHIFT_F7_XTERM_REPEAT),
                ("Ctrl+Alt+Up xterm", CTRL_ALT_UP_XTERM),
                ("Ctrl+Alt+Up xterm press", CTRL_ALT_UP_XTERM_PRESS),
                ("Ctrl+Alt+Up kitty", CTRL_ALT_UP_KITTY),
                ("Ctrl+Alt+Up meta", CTRL_ALT_UP_META),
                ("Ctrl+Alt+Up repeat", CTRL_ALT_UP_XTERM_REPEAT),
                ("Cmd+Opt+Up xterm", CMD_OPT_UP_XTERM),
                ("Cmd+Opt+Up kitty", CMD_OPT_UP_KITTY),
                ("Ctrl+Up alt dropped xterm", CTRL_UP_XTERM),
                ("Ctrl+Up alt dropped xterm press", CTRL_UP_XTERM_PRESS),
                ("Ctrl+Up alt dropped kitty", CTRL_UP_KITTY),
                ("Shift+F7 CSI 31~ alias", SHIFT_F7_CSI31),
            ]:
                start = 2 if label.startswith("Cmd+Opt+Up") or "CSI 31~" in label else 1
                want = 1 if start == 2 else 2
                assert_merge_after(
                    tui, seq, start, want, f"{label} from inside conflict {start}"
                )

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[18;", b"2~")
            assert merge_conflict_number(tui) == 2, "chunked Shift+F7 from inside conflict 1"

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[3", b"1~")
            assert merge_conflict_number(tui) == 2, "chunked CSI 31~ Shift+F7 from inside conflict 1"

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[1;7", b"A")
            assert merge_conflict_number(tui) == 2, "chunked Ctrl+Alt+Up from inside conflict 1"

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[1;5", b"A")
            assert merge_conflict_number(tui) == 2, "chunked Ctrl+Up from inside conflict 1"

            # --- Next chords advance past the conflict under the caret -----
            for label, seq in [
                ("F7 xterm", F7_XTERM),
                ("F7 kitty", F7_KITTY),
                ("F7 xterm press", F7_XTERM_PRESS),
                ("F7 repeat", F7_XTERM_REPEAT),
                ("Ctrl+Alt+Down xterm", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Alt+Down xterm press", CTRL_ALT_DOWN_XTERM_PRESS),
                ("Ctrl+Alt+Down kitty", CTRL_ALT_DOWN_KITTY),
                ("Ctrl+Alt+Down meta", CTRL_ALT_DOWN_META),
                ("Ctrl+Alt+Down repeat", CTRL_ALT_DOWN_XTERM_REPEAT),
                ("Cmd+Opt+Down xterm", CMD_OPT_DOWN_XTERM),
                ("Cmd+Opt+Down kitty", CMD_OPT_DOWN_KITTY),
                ("Ctrl+Down alt dropped xterm", CTRL_DOWN_XTERM),
                ("Ctrl+Down alt dropped xterm press", CTRL_DOWN_XTERM_PRESS),
                ("Ctrl+Down alt dropped kitty", CTRL_DOWN_KITTY),
                ("Ctrl+Down alt dropped kitty press", CTRL_DOWN_KITTY_PRESS),
            ]:
                assert_merge_after(tui, seq, 1, 2, f"{label} from inside conflict 1")

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[1;7", b"B")
            assert merge_conflict_number(tui) == 2, "chunked Ctrl+Alt+Down from inside conflict 1"

            merge_inside(tui, 1)
            send_chunked(tui, b"\x1b[1;5", b"B")
            assert merge_conflict_number(tui) == 2, "chunked Ctrl+Down from inside conflict 1"

            # --- Release leaves the conflict and caret alone ----------------
            for label, seq in [
                ("Shift+F7 release", SHIFT_F7_XTERM_RELEASE),
                ("Shift+F7 kitty release", SHIFT_F7_KITTY_RELEASE),
                ("Ctrl+Alt+Up release", CTRL_ALT_UP_XTERM_RELEASE),
                ("Ctrl+Alt+Down release", CTRL_ALT_DOWN_XTERM_RELEASE),
                ("Ctrl+Up release", CTRL_UP_XTERM_RELEASE),
                ("Ctrl+Down release", CTRL_DOWN_XTERM_RELEASE),
                ("F7 release", F7_XTERM_RELEASE),
            ]:
                merge_inside(tui, 1)
                tui.send(seq, settle=0.45)
                tui.pump(0.10)
                assert merge_conflict_number(tui) == 1 and cursor_line(tui) == 3, (
                    f"{label} must not jump; status: {status_line(tui)}"
                )

            # --- Bare Alt+Up/Down still scrolls the source panes, not jump --
            merge_inside(tui, 1)
            for label, seq in [("Alt+Down", ALT_DOWN_XTERM), ("Alt+Up", ALT_UP_XTERM)]:
                tui.send(seq, settle=0.40)
                tui.pump(0.10)
                assert merge_conflict_number(tui) == 1 and cursor_line(tui) == 3, (
                    f"{label} must not hop conflicts; status: {status_line(tui)}"
                )

            # Ctrl+Alt+Shift+Down falls through to column selection (its head
            # moves one row and a second caret appears) instead of hopping
            # conflicts or scrolling the source panes.
            merge_inside(tui, 1)
            tui.send(b"\x1b[1;8B", settle=0.40)
            tui.pump(0.10)
            assert merge_conflict_number(tui) == 1 and cursor_line(tui) == 4, (
                "Ctrl+Alt+Shift+Down must start column selection, not hop: "
                f"{status_line(tui)}"
            )
            tui.send(b"\x1b", settle=0.25)

            # While Vim's `:` / `/` lines or pending prefix own the keyboard,
            # the conflict chords are fed to Vim instead of hopping.
            for label, enter, probe in [
                ("command line", b":", CTRL_ALT_DOWN_XTERM),
                ("command line ctrl-only", b":", CTRL_DOWN_XTERM),
                ("search line", b"/", CTRL_ALT_UP_XTERM),
                ("search line ctrl-only", b"/", CTRL_UP_XTERM),
            ]:
                merge_inside(tui, 1)
                tui.send(enter, settle=0.25)
                tui.send(probe, settle=0.35)
                tui.send(b"\x1b", settle=0.25)
                assert cursor_line(tui) == 3, (
                    f"{label}: conflict chord must not hop conflicts; "
                    f"status: {status_line(tui)}"
                )

            for label, seq in [
                ("Ctrl+Alt+Down", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Down", CTRL_DOWN_XTERM),
                ("Ctrl+Up", CTRL_UP_XTERM),
            ]:
                merge_inside(tui, 1)
                tui.send(b"f", settle=0.20)
                tui.send(seq, settle=0.35)
                assert cursor_line(tui) == 3 and merge_conflict_number(tui) == 1, (
                    f"pending prefix with {label}: must not hop; status: {status_line(tui)}"
                )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  merge editor conflict navigation ok")


def goto_marker_conflict(tui: vt.RealCroftPty, n: int) -> None:
    want_ln = 2 if n == 1 else 11
    for _ in range(8):
        tui.pump(0.05)
        st = status_line(tui)
        if f"Conflict {n} of 2" in st and cursor_line(tui) == want_ln:
            return
        tui.send(F7_XTERM, settle=0.35)
    raise AssertionError(
        f"could not reach marker conflict {n} (Ln {want_ln}); status: {status_line(tui)}"
    )


def marker_conflict_number(tui: vt.RealCroftPty) -> int | None:
    m = re.search(r"Conflict (\d+) of 2", status_line(tui))
    return int(m.group(1)) if m else None


def marker_inside(tui: vt.RealCroftPty, n: int) -> None:
    """Land the Vim caret inside conflict `n`'s block (second line)."""
    goto_marker_conflict(tui, n)
    tui.send(b"j", settle=0.25)
    want_ln = (2 if n == 1 else 11) + 1
    assert cursor_line(tui) == want_ln, (
        f"expected caret inside conflict {n} at Ln {want_ln}; status: {status_line(tui)}"
    )


def assert_marker_after(
    tui: vt.RealCroftPty, seq: bytes, start: int, want: int, what: str
) -> None:
    marker_inside(tui, start)
    tui.send(seq, settle=0.45)
    tui.pump(0.10)
    want_ln = 2 if want == 1 else 11
    got_n = marker_conflict_number(tui)
    assert got_n == want and cursor_line(tui) == want_ln, (
        f"{what}: expected Conflict {want} of 2 at Ln {want_ln}, "
        f"saw {got_n} at {cursor_line(tui)} ({status_line(tui)})"
    )


def run_marker_conflicts(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-vimdiff-markers-") as ws_str:
        ws = Path(ws_str)
        conflict = ws / "conflict.txt"
        conflict.write_text(DIFF3_CONFLICT)
        tui = vt.RealCroftPty(croft_bin, ws, open_file=conflict, cols=160, rows=40)
        try:
            wait_for(tui, lambda s: "NORMAL" in s and "alpha" in s, "marker file open", 8.0)

            # Ctrl-only fallback (Alt dropped by some terminals) from the top
            # lands on conflict 1, like Ctrl+Alt+Down and F7.
            tui.send(CTRL_DOWN_XTERM, settle=0.45)
            wait_for(
                tui,
                lambda s: marker_conflict_number(tui) == 1 and cursor_line(tui) == 2,
                "Ctrl+Down (Alt dropped) lands on conflict 1",
            )
            tui.send(b"gg", settle=0.25)

            # Ctrl+Alt+Down from the top lands on conflict 1, like F7.
            tui.send(CTRL_ALT_DOWN_XTERM, settle=0.45)
            wait_for(
                tui,
                lambda s: marker_conflict_number(tui) == 1 and cursor_line(tui) == 2,
                "Ctrl+Alt+Down lands on conflict 1",
            )

            # --- Next chords from inside block 1 reach conflict 2 -----------
            for label, seq in [
                ("F7 xterm", F7_XTERM),
                ("F7 kitty", F7_KITTY),
                ("Shift+F7 xterm", SHIFT_F7_XTERM),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 meta", SHIFT_F7_META),
                ("Shift+F7 repeat", SHIFT_F7_XTERM_REPEAT),
                ("Ctrl+Alt+Down xterm", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Alt+Down xterm press", CTRL_ALT_DOWN_XTERM_PRESS),
                ("Ctrl+Alt+Down kitty", CTRL_ALT_DOWN_KITTY),
                ("Ctrl+Alt+Down meta", CTRL_ALT_DOWN_META),
                ("Ctrl+Alt+Down repeat", CTRL_ALT_DOWN_XTERM_REPEAT),
                ("Cmd+Opt+Down xterm", CMD_OPT_DOWN_XTERM),
                ("Cmd+Opt+Down kitty", CMD_OPT_DOWN_KITTY),
                ("Ctrl+Down alt dropped xterm", CTRL_DOWN_XTERM),
                ("Ctrl+Down alt dropped xterm press", CTRL_DOWN_XTERM_PRESS),
                ("Ctrl+Down alt dropped kitty", CTRL_DOWN_KITTY),
                ("Ctrl+Down alt dropped kitty press", CTRL_DOWN_KITTY_PRESS),
            ]:
                assert_marker_after(tui, seq, 1, 2, f"{label} from inside block 1")

            # --- Previous chords from inside block 2 skip it ----------------
            for label, seq in [
                ("Shift+F7 xterm", SHIFT_F7_XTERM),
                ("Shift+F7 xterm press", SHIFT_F7_XTERM_PRESS),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 meta", SHIFT_F7_META),
                ("Shift+F7 repeat", SHIFT_F7_XTERM_REPEAT),
                ("Shift+F7 CSI 31~ alias", SHIFT_F7_CSI31),
                ("Ctrl+Alt+Up xterm", CTRL_ALT_UP_XTERM),
                ("Ctrl+Alt+Up xterm press", CTRL_ALT_UP_XTERM_PRESS),
                ("Ctrl+Alt+Up kitty", CTRL_ALT_UP_KITTY),
                ("Ctrl+Alt+Up meta", CTRL_ALT_UP_META),
                ("Ctrl+Alt+Up repeat", CTRL_ALT_UP_XTERM_REPEAT),
                ("Cmd+Opt+Up xterm", CMD_OPT_UP_XTERM),
                ("Cmd+Opt+Up kitty", CMD_OPT_UP_KITTY),
                ("Ctrl+Up alt dropped xterm", CTRL_UP_XTERM),
                ("Ctrl+Up alt dropped xterm press", CTRL_UP_XTERM_PRESS),
                ("Ctrl+Up alt dropped kitty", CTRL_UP_KITTY),
            ]:
                assert_marker_after(tui, seq, 2, 1, f"{label} from inside block 2")

            # Inside block 1 the previous chords wrap to block 2's header.
            for label, seq in [
                ("Shift+F7", SHIFT_F7_XTERM),
                ("Shift+F7 CSI 31~ alias", SHIFT_F7_CSI31),
                ("Ctrl+Alt+Up", CTRL_ALT_UP_XTERM),
                ("Ctrl+Up alt dropped", CTRL_UP_XTERM),
            ]:
                assert_marker_after(tui, seq, 1, 2, f"{label} from inside block 1 wraps")

            # Split / incomplete chords: the prefix must not hop; completing
            # the sequence performs one jump.
            for label, prefix, tail, what in [
                ("Shift+F7 xterm", b"\x1b[18;", b"2~", "split Shift+F7 from inside block 1"),
                ("Shift+F7 CSI 31~", b"\x1b[3", b"1~", "split CSI 31~ Shift+F7 from inside block 1"),
                ("Ctrl+Alt+Down xterm", b"\x1b[1;7", b"B", "split Ctrl+Alt+Down from inside block 1"),
                ("Ctrl+Alt+Down kitty", b"\x1b[57420;7", b"u", "split kitty Ctrl+Alt+Down from inside block 1"),
                ("Ctrl+Down xterm", b"\x1b[1;5", b"B", "split Ctrl+Down from inside block 1"),
                ("Ctrl+Down kitty", b"\x1b[57420;5", b"u", "split kitty Ctrl+Down from inside block 1"),
            ]:
                marker_inside(tui, 1)
                tui.send(prefix, settle=0.15)
                tui.pump(0.15)
                assert marker_conflict_number(tui) == 1 and cursor_line(tui) == 3, (
                    f"{label}: incomplete prefix must not hop; status: {status_line(tui)}"
                )
                tui.send(tail, settle=0.45)
                wait_for(tui, lambda s: "Conflict 2 of 2" in status_line(tui), what)
                assert cursor_line(tui) == 11

            # Release events are ignored.
            for label, seq in [
                ("Shift+F7 kitty release", SHIFT_F7_KITTY_RELEASE),
                ("Ctrl+Alt+Down release", CTRL_ALT_DOWN_XTERM_RELEASE),
                ("Ctrl+Alt+Up release", CTRL_ALT_UP_XTERM_RELEASE),
                ("Ctrl+Down release", CTRL_DOWN_XTERM_RELEASE),
                ("Ctrl+Up release", CTRL_UP_XTERM_RELEASE),
                ("Ctrl+Down kitty release", CTRL_DOWN_KITTY_RELEASE),
                ("Ctrl+Up kitty release", CTRL_UP_KITTY_RELEASE),
                ("F7 release", F7_XTERM_RELEASE),
            ]:
                marker_inside(tui, 1)
                tui.send(seq, settle=0.45)
                tui.pump(0.10)
                assert marker_conflict_number(tui) == 1 and cursor_line(tui) == 3, (
                    f"{label} must not hop; status: {status_line(tui)}"
                )

            # Ctrl+Alt+Shift+Down stays column selection: the head moves one
            # row instead of hopping to conflict 2.
            goto_marker_conflict(tui, 1)
            tui.send(b"\x1b[1;8B", settle=0.40)
            tui.pump(0.10)
            assert marker_conflict_number(tui) == 1 and cursor_line(tui) == 3, (
                "Ctrl+Alt+Shift+Down must start column selection, not hop: "
                f"{status_line(tui)}"
            )
            tui.send(b"\x1b", settle=0.25)
            tui.send(b"\x1b", settle=0.25)

            # While Vim's `:` / `/` lines or a pending prefix own the
            # keyboard, the chords go to Vim instead of hopping.
            for label, enter, probe in [
                ("command line", b":", CTRL_ALT_DOWN_XTERM),
                ("command line ctrl-down", b":", CTRL_DOWN_XTERM),
                ("command line ctrl-down kitty", b":", CTRL_DOWN_KITTY),
                ("search line", b"/", CTRL_ALT_UP_XTERM),
                ("search line ctrl-up", b"/", CTRL_UP_XTERM),
                ("search line ctrl-up kitty", b"/", CTRL_UP_KITTY),
            ]:
                marker_inside(tui, 1)
                tui.send(enter, settle=0.25)
                tui.send(probe, settle=0.35)
                tui.send(probe, settle=0.35)
                tui.send(b"\x1b", settle=0.25)
                assert cursor_line(tui) == 3 and marker_conflict_number(tui) == 1, (
                    f"{label}: conflict chords must not hop; status: {status_line(tui)}"
                )

            for label, seq in [
                ("F7", F7_XTERM),
                ("Shift+F7", SHIFT_F7_XTERM),
                ("Ctrl+Alt+Down", CTRL_ALT_DOWN_XTERM),
                ("Ctrl+Alt+Up", CTRL_ALT_UP_XTERM),
                ("Ctrl+Down", CTRL_DOWN_XTERM),
                ("Ctrl+Up", CTRL_UP_XTERM),
                ("Ctrl+Down kitty", CTRL_DOWN_KITTY),
                ("Ctrl+Up kitty", CTRL_UP_KITTY),
            ]:
                marker_inside(tui, 1)
                tui.send(b"f", settle=0.20)
                tui.send(seq, settle=0.35)
                tui.send(b"\x1b", settle=0.20)
                assert cursor_line(tui) == 3 and marker_conflict_number(tui) == 1, (
                    f"pending prefix with {label}: must not hop; status: {status_line(tui)}"
                )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  marker-only conflict Shift+F7/Ctrl+Alt navigation ok")


INLINE_MOCK_TEXT = "\nGHOST_LINE_TWO\nGHOST_LINE_THREE"

COMPLETION_CONFLICT = (
    "cat car cap\n"
    "<<<<<<< HEAD\n"
    "main-one\n"
    "||||||| base\n"
    "base-one\n"
    "=======\n"
    "other-main\n"
    ">>>>>>> branch\n"
    "beta\n"
    "<<<<<<< HEAD\n"
    "second-one\n"
    "||||||| base\n"
    "second-base\n"
    "=======\n"
    "second-other\n"
    ">>>>>>> branch\n"
)


class _InlineMockHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("content-length", "0"))
        self.rfile.read(length)
        payload = json.dumps(
            {"content": [{"type": "text", "text": INLINE_MOCK_TEXT}]}
        ).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, fmt, *args):
        pass


def completion_popup_visible(screen: str) -> bool:
    return "· cap" in screen and "· car" in screen and "· cat" in screen


def completion_highlighted(tui: vt.RealCroftPty, word: str) -> bool:
    return any(
        "▎" in line and f"· {word}" in line for line in tui.screen_text().splitlines()
    )


def open_marker_completion_popup(tui: vt.RealCroftPty) -> None:
    tui.send(b"A", settle=0.25)
    tui.send(" ca", settle=0.25)
    tui.send(CTRL_SPACE_KITTY, settle=0.55)
    wait_for(tui, completion_popup_visible, "word completion popup", 4.0)


def run_completion_and_inline_priority(croft_bin: str) -> None:
    """Ctrl-only arrows yield to completions and inline ghost text.

    `Ctrl+Down` is both the terminal's Alt-dropped form of `Ctrl+Alt+Down`
    and the editor's own key for moving through the completion popup /
    accepting the next suggested line. While either popup or a live inline
    suggestion owns the key, the conflict/merge jump must wait; `Ctrl+Alt`
    keeps its existing priority over them.
    """
    server = HTTPServer(("127.0.0.1", 0), _InlineMockHandler)
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with tempfile.TemporaryDirectory(prefix="croft-vimdiff-priority-") as ws_str:
            ws = Path(ws_str)
            conflict = ws / "conflict.txt"
            conflict.write_text(COMPLETION_CONFLICT)
            env = {
                "ANTHROPIC_API_KEY": "test-key",
                "CROFT_COMPLETE_URL": f"http://127.0.0.1:{port}",
                "CROFT_COMPLETE_MODEL": "test-model",
            }
            tui = vt.RealCroftPty(
                croft_bin,
                ws,
                open_file=conflict,
                config={"vim_mode": True},
                cols=160,
                rows=40,
                env_overrides=env,
            )
            try:
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s and "cat car cap" in s,
                    "completion conflict open",
                    8.0,
                )
                tui.send(F7_XTERM, settle=0.45)
                tui.send(b"j", settle=0.25)
                line_before = cursor_line(tui)
                assert line_before == 3, f"expected Ln 3, got {status_line(tui)}"

                # Completion popup open: Ctrl+Down moves the selection instead
                # of hopping to conflict 2; Enter then accepts `car`.
                open_marker_completion_popup(tui)
                assert completion_highlighted(tui, "cap"), (
                    "the completion popup should start on `cap`: "
                    f"{tui.screen_text()[-1200:]}"
                )
                tui.send(CTRL_DOWN_XTERM, settle=0.45)
                tui.pump(0.15)
                assert cursor_line(tui) == line_before, (
                    "Ctrl+Down in an open completion popup must not hop conflicts: "
                    f"{status_line(tui)}"
                )
                assert completion_highlighted(tui, "car"), (
                    "Ctrl+Down should move the completion selection to `car`: "
                    f"{tui.screen_text()[-1200:]}"
                )
                tui.send(b"\r", settle=0.40)
                wait_for(
                    tui,
                    lambda s: "main-one car" in s,
                    "Ctrl+Down + Enter accepted `car`",
                    4.0,
                )
                tui.send(b"\x1b", settle=0.30)
                assert cursor_line(tui) == line_before, (
                    "accepting a completion must leave the conflict caret alone: "
                    f"{status_line(tui)}"
                )

                # Ctrl+Alt+Down keeps its priority over an open completion.
                open_marker_completion_popup(tui)
                tui.send(CTRL_ALT_DOWN_XTERM, settle=0.50)
                wait_for(
                    tui,
                    lambda s: marker_conflict_number(tui) == 2,
                    "Ctrl+Alt+Down hops despite the completion popup",
                    4.0,
                )
                # First Esc closes the completion popup the jump left open,
                # the second leaves Insert mode.
                tui.send(b"\x1b", settle=0.25)
                tui.send(b"\x1b", settle=0.25)
                tui.send(b"gg", settle=0.25)

                # Turn on inline suggestions backed by the local mock model.
                tui.send(CTRL_SHIFT_P, settle=0.35)
                tui.wait_contains("Type a command")
                tui.send("toggle inline suggestions", settle=0.40)
                tui.wait_contains("Editor: Toggle Inline Suggestions")
                tui.send(b"\r", settle=0.60)
                wait_for(
                    tui,
                    lambda s: "Inline suggestions: on" in s,
                    "inline suggestions on",
                    4.0,
                )

                # Live ghost text: Ctrl+Down takes the next suggested line
                # (inserting a row) rather than hopping to conflict 2.
                tui.send(F7_XTERM, settle=0.45)
                tui.send(b"j", settle=0.25)
                assert cursor_line(tui) == line_before, (
                    f"back inside conflict 1: {status_line(tui)}"
                )
                tui.send(b"A", settle=0.25)
                tui.send(b"x", settle=0.25)
                wait_for(
                    tui,
                    lambda s: "GHOST_LINE_TWO" in s,
                    "inline ghost appears",
                    8.0,
                )
                tui.send(CTRL_DOWN_XTERM, settle=0.50)
                tui.pump(0.20)
                assert cursor_line(tui) == line_before + 1, (
                    "Ctrl+Down in live ghost text must accept its next line, "
                    f"not hop conflicts: {status_line(tui)}"
                )
                assert any(
                    "GHOST_LINE_TWO" in line for line in tui.screen_text().splitlines()
                ), "the accepted ghost line should be inserted into the buffer"
                tui.send(b"\x1b", settle=0.30)
                tui.send(CTRL_ALT_DOWN_XTERM, settle=0.50)
                wait_for(
                    tui,
                    lambda s: marker_conflict_number(tui) == 2,
                    "Ctrl+Alt+Down hops despite live ghost text",
                    4.0,
                )
                tui.send(b"\x1b", settle=0.25)
                rc = tui.quit_and_wait()
                assert rc == 0, f"croft exited with {rc}"
            finally:
                tui.close()

            # Merge editor Result: completion popup wins Ctrl+Down over the
            # Result's conflict hop, while Ctrl+Alt+Down still hops.
            merge_file = ws / "merge_conflict.txt"
            merge_file.write_text(COMPLETION_CONFLICT)
            tui = vt.RealCroftPty(
                croft_bin,
                ws,
                open_file=merge_file,
                config={"vim_mode": True},
                cols=160,
                rows=40,
            )
            try:
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s and "cat car cap" in s,
                    "merge conflict open",
                    8.0,
                )
                tui.send(CTRL_SHIFT_P, settle=0.35)
                tui.wait_contains("Type a command")
                tui.send("merge open", settle=0.35)
                tui.wait_contains("Merge: Open Merge Editor")
                tui.send(b"\r", settle=0.70)
                wait_for(tui, lambda s: "Merge editor:" in s, "merge editor open", 8.0)
                merge_inside(tui, 1)
                merge_line_before = cursor_line(tui)
                assert merge_line_before == 3, (
                    f"expected merge Result Ln 3, got {status_line(tui)}"
                )
                open_marker_completion_popup(tui)
                assert completion_highlighted(tui, "cap"), (
                    "merge Result completion should start on `cap`: "
                    f"{tui.screen_text()[-1200:]}"
                )
                tui.send(CTRL_DOWN_XTERM, settle=0.45)
                tui.pump(0.15)
                assert cursor_line(tui) == merge_line_before, (
                    "Ctrl+Down in a merge Result completion popup must not hop "
                    f"conflicts: {status_line(tui)}"
                )
                assert completion_highlighted(tui, "car"), (
                    "Ctrl+Down should move the merge Result completion to `car`"
                )
                tui.send(b"\r", settle=0.40)
                tui.send(b"\x1b", settle=0.30)

                merge_inside(tui, 1)
                open_marker_completion_popup(tui)
                tui.send(CTRL_ALT_DOWN_XTERM, settle=0.50)
                tui.send(b"\x1b", settle=0.30)
                wait_for(
                    tui,
                    lambda s: merge_conflict_number(tui) == 2,
                    "Ctrl+Alt+Down in merge Result hops despite completion popup",
                    4.0,
                )
                rc = tui.quit_and_wait()
                assert rc == 0, f"croft exited with {rc}"
            finally:
                tui.close()
    finally:
        server.shutdown()
        server.server_close()
    print("  completion/inline-suggestion Ctrl-only priority ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    run_two_file_diff(croft_bin)
    run_merge_editor(croft_bin)
    run_marker_conflicts(croft_bin)
    run_completion_and_inline_priority(croft_bin)
    print("VIMDIFF HUNK/CONFLICT NAVIGATION REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
