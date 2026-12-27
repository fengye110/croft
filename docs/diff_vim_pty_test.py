#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test for Vim support in Croft's read-only
diff view.

Spawns the real `croft` binary in a Linux pseudo-terminal (reusing the
`RealCroftPty` harness from docs/vim_pty_test.py), opens a real diff through
the Command Palette's `File: Compare Active File with Saved`, and drives it
with genuine terminal bytes:

  * navigation: `j`, `G`, `gg`, `/pattern`, `?pattern`, incsearch preview +
    Esc restore, `:$`, `:noh`, Visual `:'<,'>noh` (the pre-filled range
    is stripped, the highlight is cleared and Visual exits cleanly), and
    zero-width `/$` repeats with `n`/`N`/wrap (`Ctrl+G` row checks);
  * read-only protection: `i`, `dd`, `x`, `~`, `p`, `J`, `2s`, `:s///`, `r`
    (hunk revert stays a hunk action) leave the editor buffer, the hidden
    text tab and the files on disk untouched; the status bar reports
    `Diff is read-only`;
  * visual yank: charwise `vll`, `vmy`, linewise `Vj y`, `yy`, named
    registers and `i`-mode Ctrl+R paste back in the text tab;
  * tab switching out of Insert on the text tab and out of Visual on the diff
    lands in clean Normal mode without touching the hidden text buffer;
  * `Tab` / `Shift+Tab` switch the active side-by-side column (CSI `\x1b[Z`
    for the real Shift+Tab encoding);
  * `vim.remap` context: a keybindings.json row with `when: vim_normal`
    fires in the diff;
  * `Ctrl+w s` / `v` splits, `Ctrl+w k` / `j` / `h` / `l` / `w` / `W` moves
    focus between groups and `Ctrl+w o` keeps only the diff, always landing in
    clean Normal mode (verified by `i` entering Insert in the text group and
    being refused in the diff);
  * on an empty line in the text tab, `Ctrl+v` stays in V-BLOCK across the
    next motion (the empty-line block has no `editor.selection` yet);
  * an empty-line Visual Block in one text tab does not leak across a direct
    tab jump (`Ctrl+1` / Cmd+1 without `leave_editor_tab`): the next key in
    the other text tab normalizes to Normal and `d` cannot delete its text;
  * `:q` closes the read-only diff tab back to the text tab;
  * a real Source Control HEAD-vs-working diff: the header paints all four
    `↶ ↷ ↑ ↓` buttons; hovering them shows `Undo hunk edit (u)`,
    `Redo hunk edit (Ctrl+U)`, `Previous change (Alt+Up)` and
    `Next change (Alt+Down)`; the retired F7 / Shift+F7 / CSI 31~ /
    Ctrl+Alt+arrows / Ctrl-only chords no longer jump; xterm `CSI 1;3A/B`,
    kitty CSI-u and Meta-prefixed `Alt+Down/Up` jump the two hunks (`Ctrl+G`
    row checks) in every Vim state (`:` / `/` / pending find/operator/count /
    Visual — the chord jumps and returns to clean Normal), and the footer
    shows `: 1/2` / `: 2/2` with Alt jump hints plus the left→right
    overwrite hint only (`Alt+←` refused on this SCM diff). An empty history
    answers `u` / Ctrl+U with `Nothing to undo` / `Nothing to redo` and never
    stages; Command Palette "Git: Unstage Hunk" stays available but no longer
    advertises `U in diff`; the seam `→` button (`Revert hunk (Alt+Right)` on hover)
    immediately reverts only its hunk, then the header `↶` / `↷` buttons and
    `u` / raw + kitty Ctrl+U undo and redo it, xterm/kitty `Alt+Right`
    revert the remaining hunks down to `: 0/0`, and LIFO `u` / Ctrl+U
    round-trip the last revert; Vim's `:` command line and pending find
    prefix keep `u` / Ctrl+U as text input (`:u`, `:where` cleared by raw and
    kitty Ctrl+U, `fu` find target) without touching the file or draining the
    history, and a bare `u` / kitty Ctrl+U afterwards still undo and redo;
    raw xterm `U` and kitty CSI-u Shift+u (`CSI 117;2u`) undo too;
  * a real two-file diff opened with `Cmd+K S` / `Cmd+K C` (Compare with
    Selected): the Alt hints and chords work with Vim off and on; retired
    Ctrl+Alt chords leave the files alone; `u` / raw + kitty Ctrl+U undo and
    redo an xterm `Alt+Right` (right.txt) and kitty `Alt+Left` (left.txt)
    overwrite; a second two-file diff (`z_alpha.txt` ↔ `z_beta.txt`) reports
    `Nothing to undo` / `Nothing to redo` on `u` / Ctrl+U without touching its
    files or discarding the first diff's pending undo entry, and returning to
    the first diff still undoes it to `: 1/6`; with Vim on, `Alt+Down`/`Alt+Up` navigate and the overwrite
    chords also work from the `:` / `/` / pending `f` / Visual states
    (returning to Normal, undone back to the original files); the six real
    encodings — xterm `CSI 1;3C` / `1;3D`, kitty CSI-u `CSI 57418;3u` /
    `57417;3u` and the Meta prefix `ESC` + `CSI C` / `D` — overwrite the
    right file from the left and the left from the right in turn, refreshing
    the diff and its `: n/m` counter down to `: 0/0` with both files equal;
    then `u` / raw Ctrl+U and the header `↶` / `↷` buttons (tooltips checked)
    step across the rebuilt diff, and an externally edited file blocks the
    next undo with `Undo blocked: right.txt changed on disk since that hunk
    edit` without clobbering it; a dirty text tab for right.txt then blocks
    undo with `Undo blocked: right.txt has unsaved changes` (the stack stays
    intact, so after discarding that tab u reports the disk change again),
    and swapping a symlink in for right.txt blocks undo with `Undo blocked:
    right.txt is no longer a regular file` without writing through the link;
  * hunk-to-hunk navigation centres the active change in the diff body: a
    pulled-open Source Control diff on a 90-line file starts with its first
    hunk near the vertical middle (not the old third row), and `Alt+Down` /
    `Alt+Up` centre the second, third and second hunks in turn (screen
    geometry checked against the body's middle); the right-hand overview
    ruler shows one `━` tick per hunk, the current hunk's tick carries the
    accent chip (SGR cell style checked, and it moves from hunk 2 to the
    clicked third tick while old ticks return to normal), hovering a tick
    names `Jump to hunk` with the same chip, and a real mouse click on the
    last tick jumps to the third hunk, centring it with footer `: 3/3`; in an
    80-column PTY the footer keeps
    both `Alt + ↓ next` / `Alt + ↑ prev` hints with no retired F7/Ctrl+Alt
    text and drops the overwrite hint;
  * a real two-file diff whose left side is a writable file paints a `←`
    button in the seam on each hunk row: hovering it names
    `Right over left (Alt+Left)` and a real mouse click copies that clicked
    right hunk onto the left file (and only that hunk); clicking the
    remaining button empties the diff and leaves both files equal, with no
    `←` left in the body; the header `↶` / `↷` buttons and `u` then undo
    and redo the seam overwrites, with the `←` buttons returning when both
    hunks are restored;
  * a real two-file diff's centre seam is dragged with the mouse (real SGR
    press → held-button motion → release) from both cells of its two-cell
    grab zone (the seam and the padding cell left of it): hovering it shows
    `Drag to resize`, dragging moves the header `↔`, the divider and the seam
    hunk buttons together without touching either file, the new `←` button
    still overwrites its hunk and the refreshed diff keeps the dragged width,
    and dragging past either edge clamps so both columns keep a text cell.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/diff_vim_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/VIM_TESTING.md.
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

CTRL_SHIFT_P = b"\x1b[112;6u"  # CSI-u Ctrl+Shift+P (Command Palette)
ESC = b"\x1b"
ALT_K = b"\x1bk"
ALT_J = b"\x1bj"
ALT_W = b"\x1bw"
SHIFT_TAB = b"\x1b[Z"
# New diff-view Alt chords: xterm CSI 1;3X, kitty CSI-u, and Meta-prefixed
# ESC + CSI X.
ALT_UP = b"\x1b[1;3A"
ALT_DOWN = b"\x1b[1;3B"
ALT_RIGHT = b"\x1b[1;3C"
ALT_LEFT = b"\x1b[1;3D"
ALT_UP_KITTY = b"\x1b[57419;3u"
ALT_DOWN_KITTY = b"\x1b[57420;3u"
ALT_RIGHT_KITTY = b"\x1b[57418;3u"
ALT_LEFT_KITTY = b"\x1b[57417;3u"
ALT_UP_META = b"\x1b\x1b[A"
ALT_DOWN_META = b"\x1b\x1b[B"
ALT_RIGHT_META = b"\x1b\x1b[C"
ALT_LEFT_META = b"\x1b\x1b[D"
# u / Ctrl+U diff hunk-edit undo/redo (raw control byte and kitty CSI-u).
KEY_U = b"u"
CTRL_U_RAW = b"\x15"
CTRL_U_KITTY = b"\x1b[117;5u"
# Shift+U is also the diff undo chord: raw xterm uppercase and kitty CSI-u
# lowercase `u` with the Shift modifier (modifier byte 2).
SHIFT_U_RAW = b"U"
SHIFT_U_KITTY = b"\x1b[117;2u"
# Retired diff-view chords (conflict buffers and the merge editor keep them).
F7_XTERM = b"\x1b[18~"
SHIFT_F7_XTERM = b"\x1b[18;2~"
SHIFT_F7_KITTY = b"\x1b[57370;2u"
F14_CSI29 = b"\x1b[29~"
CTRL_ALT_DOWN = b"\x1b[1;7B"  # xterm CSI 1;7B (Ctrl+Alt+Down)
CTRL_ALT_UP = b"\x1b[1;7A"  # xterm CSI 1;7A (Ctrl+Alt+Up)
CTRL_DOWN = b"\x1b[1;5B"  # xterm CSI 1;5B (Ctrl+Down, Alt dropped)
CTRL_UP = b"\x1b[1;5A"  # xterm CSI 1;5A (Ctrl+Up, Alt dropped)
# The user-reported Shift+F7 encoding `CSI 31~` is decoded by the patched
# crossterm parser directly as Shift+F7 (CSI 29~ stays F14).
SHIFT_F7_CSI31 = b"\x1b[31~"
CTRL_ALT_RIGHT = b"\x1b[1;7C"  # retired xterm Ctrl+Alt+Right
CTRL_ALT_LEFT = b"\x1b[1;7D"  # retired xterm Ctrl+Alt+Left
CTRL_ALT_RIGHT_KITTY = b"\x1b[57418;7u"  # retired kitty Ctrl+Alt+Right
CTRL_ALT_LEFT_KITTY = b"\x1b[57417;7u"  # retired kitty Ctrl+Alt+Left
CTRL_ALT_RIGHT_META = b"\x1b\x1b[1;5C"  # retired Meta Ctrl+Alt+Right
CTRL_ALT_LEFT_META = b"\x1b\x1b[1;5D"  # retired Meta Ctrl+Alt+Left


def has_footer(s: str, suffix: str) -> bool:
    """True when a screen row ends with `suffix` (the diff footer's counter)."""
    return any(line.rstrip().endswith(suffix) for line in s.splitlines())


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


def diff_position(tui: vt.RealCroftPty) -> str | None:
    """The `: n/m` hunk counter on the diff footer row, or None."""
    for line in tui.screen_text().splitlines():
        r = line.rstrip()
        m = re.search(r":\s*(\d+)/(\d+)\s*$", r)
        if m and ("Alt" in r or "next" in r):
            return f"{m.group(1)}/{m.group(2)}"
    return None


def wait_file_until(
    tui: vt.RealCroftPty,
    path: Path,
    pred,
    what: str,
    timeout: float = 5.0,
) -> None:
    """Pump the PTY while waiting for `path`'s on-disk text to satisfy `pred`."""
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = path.read_text()
        if pred(last):
            return
    raise AssertionError(f"{what}: {path.name} did not change as expected:\n{last!r}")


def open_compare_diff(tui: vt.RealCroftPty, right_line: str = "OMEGA one") -> str:
    """Open File: Compare Active File with Saved via the Command Palette."""
    tui.send(CTRL_SHIFT_P, settle=0.35)
    tui.wait_contains("Type a command")
    tui.send("compare active", settle=0.35)
    tui.wait_contains("Compare Active File with Saved")
    tui.send(b"\r", settle=0.7)
    return wait_for(
        tui,
        lambda s: right_line in s
        and "alpha one" in s
        and "sample.txt (on disk)" in s
        and "NORMAL" in s,
        "the Compare-with-Saved diff view",
    )


def make_long_sample(ws: Path) -> Path:
    lines = [f"line {i:02}" for i in range(60)]
    lines[0] = "alpha one"
    lines[45] = "needle target"
    f = ws / "sample.txt"
    f.write_text("\n".join(lines) + "\n")
    return f


def edit_first_line_in_buffer(tui: vt.RealCroftPty, append: bool = False) -> None:
    if append:
        # Right side becomes "alpha one OMEGA"; both sides still contain
        # "alpha" so a backward `?alpha` search works on the right column.
        tui.send("ggA", settle=0.15)
        tui.send(" OMEGA", settle=0.10)
    else:
        tui.send("gg0cw", settle=0.15)
        tui.send("OMEGA", settle=0.10)
    tui.send(ESC, settle=0.15)


def run_navigation_search_and_readonly(croft_bin: str) -> None:
    print("[1/7] Diff Vim navigation, search, incsearch, Ex and read-only protection...")
    with tempfile.TemporaryDirectory(prefix="croft-diff-vim-nav-") as ws_str:
        ws = Path(ws_str)
        f = make_long_sample(ws)
        original_text = f.read_text()
        tui = vt.RealCroftPty(croft_bin, ws, f, cols=200, rows=30)
        try:
            tui.wait_ready("NORMAL")
            edit_first_line_in_buffer(tui, append=True)
            open_compare_diff(tui, right_line="alpha one OMEGA")

            # `j`/`k` create and move the Normal cursor without a crash, then
            # `G` scrolls to the bottom and `gg` returns to the top.
            tui.send("jk", settle=0.20)
            tui.send("G", settle=0.35)
            scr = wait_for(tui, lambda s: "line 59" in s, "G to the last diff row")
            assert "NORMAL" in scr and "INSERT" not in scr
            tui.send("gg", settle=0.40)
            wait_for(
                tui,
                lambda s: "alpha one" in s and "line 59" not in s,
                "gg back to the top",
            )

            # Incsearch previews while typing and Esc restores the origin.
            tui.send("/needle", settle=0.40)
            scr = wait_for(tui, lambda s: "needle target" in s, "incsearch preview")
            assert "/needle" in scr, f"search line must show /needle:\n{scr[-500:]}"
            tui.send(ESC, settle=0.40)
            scr = wait_for(
                tui,
                lambda s: "alpha one" in s and "needle target" not in s,
                "Esc restores the incsearch origin",
            )
            assert "/needle" not in scr, f"cancelled search leaves no status:\n{scr[-500:]}"

            # Committed search scrolls to the match; `?` searches backward.
            tui.send("/needle", settle=0.25)
            tui.send(b"\r", settle=0.40)
            scr = wait_for(
                tui,
                lambda s: "needle target" in s and "/needle" in s,
                "forward search",
            )
            assert "NORMAL" in scr
            tui.send("?alpha", settle=0.25)
            tui.send(b"\r", settle=0.40)
            wait_for(
                tui,
                lambda s: "alpha one" in s and "?alpha" in s,
                "backward search",
            )

            # Ex `:$` lands on the last row and scrolls there.
            tui.send(":$", settle=0.25)
            tui.send(b"\r", settle=0.40)
            wait_for(tui, lambda s: "line 59" in s, "Ex :$ jumps to the end")
            tui.send("gg", settle=0.35)

            # `:noh` clears the search highlight.
            tui.send("/needle", settle=0.25)
            tui.send(b"\r", settle=0.35)
            tui.ex("noh", wait=0.35)
            wait_for(
                tui,
                lambda s: "Search highlight cleared" in s,
                ":noh clears the search highlight",
            )

            # Visual `:` prefills a `'<,'>` range. In the read-only diff the
            # range is stripped: `noh` still clears the highlight and Visual
            # is left cleanly.
            tui.send("/needle", settle=0.25)
            tui.send(b"\r", settle=0.35)
            tui.send("vll", settle=0.25)
            wait_for(
                tui,
                lambda s: "VISUAL" in s
                and "V-LINE" not in s
                and "V-BLOCK" not in s,
                "Visual mode before :'<,'>noh",
            )
            tui.send(":", settle=0.25)
            wait_for(
                tui,
                lambda s: "'<,'>" in s,
                "Visual : prefills the '<,'> range on the cmdline",
            )
            tui.send("noh", settle=0.20)
            tui.send(b"\r", settle=0.35)
            scr = wait_for(
                tui,
                lambda s: "Search highlight cleared" in s
                and "NORMAL" in s
                and "VISUAL" not in s
                and "V-LINE" not in s
                and "V-BLOCK" not in s,
                "Visual :'<,'>noh clears search and exits Visual",
            )
            assert "'<,'>" not in scr, f"cmdline closed after :'<,'>noh:\n{scr[-500:]}"
            tui.send("gg", settle=0.35)

            # `/$` is a zero-width line-end match. Repeating with `n` must
            # advance to the next row instead of re-hitting the same clamped
            # cursor position, `N` steps back, and `n` wraps from the last
            # row to the first. Ctrl+G reports `diff row/total col col`.
            tui.send("/$", settle=0.25)
            tui.send(b"\r", settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 1/60 col " in s,
                "/$ lands on row 1 with a zero-width end match",
            )
            tui.send("n", settle=0.25)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 2/60 col " in s,
                "n after /$ advances to row 2",
            )
            tui.send("N", settle=0.25)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 1/60 col " in s,
                "N after /$ steps back to row 1",
            )
            tui.send("G/$", settle=0.30)
            tui.send(b"\r", settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 60/60 col " in s,
                "G/$ lands on the last row's end",
            )
            tui.send("n", settle=0.25)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 1/60 col " in s,
                "n wraps from the last row end to row 1",
            )
            tui.send("gg", settle=0.35)

            # Every editing intent is refused; no INSERT mode appears and the
            # status bar says the diff is read-only.
            for seq in ["i", "dd", "x", "~", "p", "J", "2s"]:
                tui.send(seq, settle=0.30)
                scr = wait_for(
                    tui,
                    lambda s, seq=seq: "read-only" in s and "INSERT" not in s,
                    f"{seq!r} refused as read-only",
                )
                assert "NORMAL" in scr, f"{seq!r} must stay Normal:\n{scr[-500:]}"

            # Bare `s` and `r` stay the existing diff hunk shortcuts (static
            # Compare-with-Saved diffs answer with the hunk-action error);
            # neither edits the buffer or opens a confirm prompt.
            for keyname in ["s", "r"]:
                tui.send(keyname, settle=0.35)
                scr = wait_for(
                    tui,
                    lambda s: "Hunk actions need" in s,
                    f"{keyname!r} goes through the hunk action",
                )
                assert "INSERT" not in scr

            # Ex substitute is refused as read-only.
            tui.send(":s/alpha/OMEGA/", settle=0.30)
            tui.send(b"\r", settle=0.35)
            wait_for(tui, lambda s: "read-only" in s, ":s/// refused as read-only")

            # The hidden text tab and disk were not touched by any of the
            # refused commands. Alt+K returns to the text tab; its buffer only
            # has the intended OMEGA edit.
            tui.send(ALT_K, settle=0.45)
            scr = wait_for(
                tui,
                lambda s: "alpha one OMEGA" in s and "Diff:" not in s,
                "Alt+K returns to the text tab",
            )
            assert "NORMAL" in scr
            tui.send("gg", settle=0.25)
            wait_for(
                tui,
                lambda s: "alpha one OMEGA" in s and "line 01" in s,
                "text top",
            )
            tui.send("G", settle=0.30)
            wait_for(tui, lambda s: "line 59" in s, "text bottom is intact")
            tui.ex("w", wait=0.45)
            tui.pump(0.30)
            saved = f.read_text()
            expected_lines = original_text.splitlines()
            expected_lines[0] = "alpha one OMEGA"
            assert saved == "\n".join(expected_lines) + "\n", (
                "diff Vim commands must not change the text buffer or disk:\n"
                f"{saved}"
            )

            # Insert left on the text tab is left cleanly when Alt+J moves to
            # the diff; the next diff key cannot reach the hidden buffer.
            tui.send("i", settle=0.25)
            wait_for(tui, lambda s: "INSERT" in s, "text tab enters Insert")
            tui.send(ALT_J, settle=0.45)
            scr = wait_for(
                tui,
                lambda s: "sample.txt (on disk)" in s
                and "alpha one OMEGA" in s
                and "NORMAL" in s
                and "INSERT" not in s,
                "Alt+J leaves Insert for the diff",
            )
            tui.send("x", settle=0.35)
            scr = wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "x after switching from Insert is refused",
            )
            assert "NORMAL" in scr
            tui.send(ALT_K, settle=0.45)
            scr = wait_for(
                tui,
                lambda s: "line 59" in s and "Diff:" not in s,
                "Alt+K returns to the text tab after Insert",
            )
            assert "NORMAL" in scr and "INSERT" not in scr
            assert f.read_text() == saved

            # Alt+J returns to the diff; a Visual selection does not leak when
            # Alt+K leaves it, and `:q` closes the diff tab only.
            tui.send(ALT_J, settle=0.45)
            wait_for(
                tui,
                lambda s: "sample.txt (on disk)" in s
                and "alpha one OMEGA" in s,
                "Alt+J returns to the diff tab",
            )
            tui.send("vll", settle=0.30)
            wait_for(tui, lambda s: "VISUAL" in s, "Visual mode in the diff")
            tui.send(ALT_K, settle=0.45)
            scr = wait_for(
                tui,
                lambda s: "line 59" in s and "Diff:" not in s,
                "Alt+K leaves diff Visual",
            )
            assert "VISUAL" not in scr and "NORMAL" in scr
            tui.send(ALT_J, settle=0.45)
            wait_for(
                tui,
                lambda s: "sample.txt (on disk)" in s
                and "alpha one OMEGA" in s,
                "Alt+J returns to the diff after Visual",
            )
            tui.ex("q", wait=0.45)
            scr = wait_for(
                tui,
                lambda s: "Closed tab" in s
                and "sample.txt (on disk)" not in s
                and "Diff:" not in s,
                ":q closes the diff tab",
            )
            assert "NORMAL" in scr
            assert "line 59" in scr, "the text tab stays where it was"
            assert f.read_text() == saved

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
            assert f.read_text() == saved, "quitting must not rewrite the saved file"
        finally:
            tui.close()
    print("  ok")


def run_visual_yank_side_switch_remap_and_windows(croft_bin: str) -> None:
    print("[2/7] Diff Vim visual yank, registers, Tab sides, remap and Ctrl+w groups...")
    with tempfile.TemporaryDirectory(prefix="croft-diff-vim-yank-") as ws_str:
        ws = Path(ws_str)
        lines = [f"line {i:02}" for i in range(30)]
        lines[0] = "alpha one"
        lines[1] = "beta two"
        lines[29] = "last line"
        f = ws / "sample.txt"
        f.write_text("\n".join(lines) + "\n")

        keybindings = [
            {"key": ",", "vim": "G", "when": "vim_normal"},
        ]
        tui = vt.RealCroftPty(
            croft_bin, ws, f, keybindings=keybindings, cols=200, rows=18
        )
        try:
            tui.wait_ready("NORMAL")
            # Buffer differs from disk on lines 1 and 2.
            edit_first_line_in_buffer(tui)
            tui.send("j0cw", settle=0.15)
            tui.send("BETA", settle=0.10)
            tui.send(ESC, settle=0.15)

            # The diff view starts on the first change at the top.
            open_compare_diff(tui)
            wait_for(tui, lambda s: "beta two" in s and "BETA two" in s, "both edits in diff")

            # keybindings.json row with `when: vim_normal` fires in the diff:
            # `,` -> `G` scrolls to the last row.
            tui.send(",", settle=0.40)
            wait_for(tui, lambda s: "last line" in s, "vim_normal remap in diff")
            tui.send("gg", settle=0.35)

            # Linewise Visual yank, then named `"cyy`.
            tui.send("ggVj", settle=0.30)
            assert "V-LINE" in tui.screen_text() or "VISUAL" in tui.screen_text(), (
                f"V must enter Visual Line:\n{tui.screen_text()[-500:]}"
            )
            tui.send("y", settle=0.35)
            wait_for(tui, lambda s: "Yanked 2 line(s)" in s, "Vjy yanks 2 lines")
            tui.send('"cyy', settle=0.35)
            wait_for(tui, lambda s: "Yanked 1 line(s)" in s, '"cyy yanks one line')

            # Right column (default side) named register `"a`: Visual `vl` -> "OM".
            # Vim's register prefix goes after entering Visual: `v l "a y`.
            tui.send("ggv", settle=0.25)
            tui.send("l", settle=0.20)
            tui.send('"ay', settle=0.35)
            wait_for(tui, lambda s: "Yanked 2 chars" in s, 'right column "a yanks "OM"')

            # Tab switches to the Left column: Visual `vll` `"b y` -> "alp".
            tui.send(b"\t", settle=0.35)
            tui.send("ggv", settle=0.25)
            tui.send("ll", settle=0.20)
            tui.send('"by', settle=0.35)
            wait_for(tui, lambda s: "Yanked 3 chars" in s, 'left column "b yanks "alp"')

            # Shift+Tab (xterm CSI \x1b[Z) switches back to the Right column:
            # unnamed Visual yank `vll y` -> "OME".
            tui.send(SHIFT_TAB, settle=0.35)
            tui.send("ggv", settle=0.25)
            tui.send("ll", settle=0.20)
            tui.send("y", settle=0.35)
            wait_for(
                tui,
                lambda s: "Yanked 3 chars" in s,
                "right column visual yank",
            )

            # Back to the text tab: right side is still unmodified by diff
            # commands and the registers hold the expected side text.
            tui.send(ALT_K, settle=0.45)
            wait_for(
                tui,
                lambda s: "OMEGA one" in s and "Diff:" not in s,
                "Alt+K returns to the text tab",
            )
            tui.send("G", settle=0.25)
            tui.send("o", settle=0.20)
            tui.send("A:", settle=0.15)
            tui.send(vt.ctrl("r"), settle=0.12)
            tui.send("a", settle=0.15)
            tui.send(b"\r", settle=0.15)
            tui.send("B:", settle=0.15)
            tui.send(vt.ctrl("r"), settle=0.12)
            tui.send("b", settle=0.15)
            tui.send(b"\r", settle=0.15)
            tui.send("C:", settle=0.15)
            tui.send(vt.ctrl("r"), settle=0.12)
            tui.send("c", settle=0.15)
            tui.send("D:", settle=0.15)
            tui.send(vt.ctrl("r"), settle=0.12)
            tui.send('"', settle=0.15)
            tui.send(ESC, settle=0.20)
            tui.ex("w", wait=0.45)
            tui.pump(0.25)
            saved = f.read_text()
            for expected_line in [
                "A:OM",
                "B:alp",
                "C:BETA two",
                "D:OME",
            ]:
                assert expected_line in saved, (
                    f"pasted register line {expected_line!r} missing:\n{saved}"
                )

            # Back to the diff for `Ctrl+w` group navigation.
            tui.send(ALT_J, settle=0.45)
            wait_for(
                tui,
                lambda s: "sample.txt (on disk)" in s and "OMEGA one" in s,
                "Alt+J returns to the diff tab",
            )

            # Ctrl+w s is a horizontal split even though bare `s` is the
            # stage-hunk shortcut: the pending window prefix owns it. The new
            # focused group above/below is the on-disk text file (`i` inserts).
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("s", settle=0.45)
            tui.send("i", settle=0.35)
            scr = wait_for(tui, lambda s: "INSERT" in s, "Ctrl+w s focuses a text group")
            assert "Hunk actions" not in scr
            tui.send(ESC, settle=0.25)

            # Ctrl+w k goes up to the diff: `i` is refused. Ctrl+w j returns
            # down to the text group: `i` inserts again.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("k", settle=0.40)
            tui.send("i", settle=0.35)
            wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "Ctrl+w k returns to the diff",
            )
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("j", settle=0.40)
            tui.send("i", settle=0.35)
            wait_for(tui, lambda s: "INSERT" in s, "Ctrl+w j returns to the text group")
            tui.send(ESC, settle=0.25)

            # Back up in the diff, Ctrl+w o closes the other group and leaves
            # the diff as the only pane.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("k", settle=0.40)
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("o", settle=0.45)
            tui.send("i", settle=0.35)
            wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "Ctrl+w o keeps only the diff group",
            )

            # Ctrl+w v splits the diff group, opening the on-disk file in the
            # new focused group: `i` must enter Insert there.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("v", settle=0.45)
            tui.send("i", settle=0.35)
            scr = wait_for(tui, lambda s: "INSERT" in s, "Ctrl+w v focuses a text group")
            assert "read-only" not in scr
            tui.send(ESC, settle=0.25)

            # Ctrl+w h goes left to the diff: `i` is refused as read-only.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("h", settle=0.40)
            tui.send("i", settle=0.35)
            scr = wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "Ctrl+w h returns to the diff",
            )
            assert "NORMAL" in scr

            # Ctrl+w l goes right to the text group again.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("l", settle=0.40)
            tui.send("i", settle=0.35)
            wait_for(tui, lambda s: "INSERT" in s, "Ctrl+w l returns to the text group")
            tui.send(ESC, settle=0.25)

            # Ctrl+w w cycles groups; with two groups it lands on the diff.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("w", settle=0.40)
            tui.send("i", settle=0.35)
            wait_for(
                tui,
                lambda s: "read-only" in s and "INSERT" not in s,
                "Ctrl+w w cycles to the diff cleanly",
            )
            # Ctrl+w W cycles back to the text group.
            tui.send(vt.ctrl("w"), settle=0.20)
            tui.send("W", settle=0.40)
            tui.send("i", settle=0.35)
            wait_for(tui, lambda s: "INSERT" in s, "Ctrl+w W cycles to the text group")
            tui.send(ESC, settle=0.25)

            # On an empty line in the text tab, `Ctrl+v` starts a block with
            # `editor.selection` still empty. The next motion must keep
            # V-BLOCK instead of being normalised back to Normal.
            tui.send("gg", settle=0.30)
            tui.send("o", settle=0.20)
            tui.send(ESC, settle=0.25)
            tui.send(vt.ctrl("v"), settle=0.30)
            wait_for(
                tui,
                lambda s: "V-BLOCK" in s,
                "Ctrl+v on an empty line enters Visual Block",
            )
            tui.send("j", settle=0.30)
            scr = wait_for(
                tui,
                lambda s: "V-BLOCK" in s,
                "the key after empty-line Ctrl+v keeps Visual Block",
            )
            assert "NORMAL" not in scr, f"empty-line block must not force Normal:\n{scr[-500:]}"
            tui.send(ESC, settle=0.25)
            wait_for(
                tui,
                lambda s: "NORMAL" in s and "V-BLOCK" not in s,
                "Esc leaves Visual Block",
            )
            # Undo the scratch empty line and save so the text stays `saved`.
            tui.send("u", settle=0.25)
            tui.ex("w", wait=0.45)
            tui.pump(0.25)

            # Cross-tab Visual Block: start an empty-line block in a fresh
            # text tab (`Untitled-1`), then jump straight to the sample tab
            # with Cmd+1 (CSI-u Ctrl+1). The jump does not run
            # `leave_editor_tab`, so the old block anchor survives with the
            # new tab's `editor.selection` empty; `d` must normalize to Normal
            # before it can act and leave the sample text untouched.
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("new untitled", settle=0.35)
            tui.wait_contains("New Untitled Text File")
            tui.send(b"\r", settle=0.50)
            scr = wait_for(
                tui,
                lambda s: "Untitled-1" in s and "NORMAL" in s,
                "New Untitled Text File creates tab 2",
            )
            assert "sample.txt" in scr
            # Two lines with an empty first line: the block starts where
            # `vim_block_select` leaves `editor.selection` empty.
            tui.send("i", settle=0.20)
            tui.send(b"\r", settle=0.15)
            tui.send("SECOND", settle=0.15)
            tui.send(ESC, settle=0.20)
            tui.send("gg", settle=0.25)
            tui.send(vt.ctrl("v"), settle=0.30)
            wait_for(tui, lambda s: "V-BLOCK" in s, "empty-line block in Untitled-1")
            tui.send("j", settle=0.25)
            wait_for(
                tui,
                lambda s: "V-BLOCK" in s and "SECOND" in s,
                "block covers the second untitled row",
            )

            # Cmd+1 / Ctrl+1 (CSI-u `1` with Ctrl) switches back to sample.txt
            # through the host tab jump; `leave_editor_tab` never runs.
            tui.send(b"\x1b[49;5u", settle=0.45)
            scr = wait_for(
                tui,
                lambda s: "Tab 1" in s,
                "Cmd+1 switches back to sample.txt",
            )
            assert "sample.txt" in scr

            # The first key in sample.txt must normalize the stale block
            # before `d` can delete under it. Normal `d` only starts a
            # pending operator; a leaked block would erase column 0 of the
            # sample buffer.
            tui.send("d", settle=0.35)
            wait_for(
                tui,
                lambda s: "NORMAL" in s and "V-BLOCK" not in s,
                "d normalizes the stale block",
            )
            tui.send(ESC, settle=0.20)
            tui.send("gg", settle=0.35)
            scr = wait_for(
                tui,
                lambda s: "Ln 1, Col 1" in s and "sample.txt" in s,
                "gg moves to the top of sample.txt",
            )
            assert "OMEGA one" in scr and "BETA two" in scr, (
                f"the stale block deleted sample.txt text:\n{scr[-800:]}"
            )

            # Cmd+2 switches to Untitled-1 again. Its block selection and
            # extra carets must have been cleared on return, so `i` + `X`
            # changes only the primary caret's row, not the empty first row.
            tui.send(b"\x1b[50;5u", settle=0.45)
            wait_for(
                tui,
                lambda s: "Tab 2" in s and "SECOND" in s,
                "Cmd+2 switches back to Untitled-1",
            )
            tui.send("i", settle=0.20)
            tui.send("X", settle=0.15)
            tui.send(ESC, settle=0.25)
            scr = wait_for(
                tui,
                lambda s: "XSECOND" in s,
                "i + X after returning types once",
            )
            stray_x = [
                ln
                for ln in scr.splitlines()
                if "X" in ln
                and "XSECOND" not in ln
                and not any(c.isalpha() for c in ln.replace("X", ""))
            ]
            assert not stray_x, (
                f"the stale block's extra carets typed into the empty row:\n{scr[-800:]}"
            )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
            assert f.read_text() == saved
        finally:
            tui.close()
    print("  ok")


def cell_of(tui: vt.RealCroftPty, glyph: str, nth: int = 0) -> tuple[int, int]:
    """1-based (col, row) of the nth screen cell holding `glyph`."""
    seen = 0
    for y, row in enumerate(tui.grid):
        for x, cell in enumerate(row):
            if cell == glyph:
                if seen == nth:
                    return x + 1, y + 1
                seen += 1
    raise AssertionError(f"{glyph!r} #{nth} not on screen:\n{tui.screen_text()}")


def header_arrow(tui: vt.RealCroftPty, glyph: str) -> tuple[int, int]:
    """1-based (col, row) of a diff header navigation arrow (not the footer)."""
    for y, row in enumerate(tui.grid):
        line = "".join(row)
        if glyph in line and "sample.txt" in line and "\u2194" in line:
            return row.index(glyph) + 1, y + 1
    raise AssertionError(f"header {glyph!r} not on screen:\n{tui.screen_text()}")


def hover_cell(tui: vt.RealCroftPty, col: int, row: int) -> None:
    """Send a real SGR mouse motion report (Cb=35: motion, no button)."""
    tui.send(f"\x1b[<35;{col};{row}M", settle=0.05)


def drag_cell(
    tui: vt.RealCroftPty, start_col: int, end_col: int, row: int
) -> None:
    """Drag with the left button held from `start_col` to `end_col`.

    SGR `Cb=0` + `M` is a left press, `Cb=32` + `M` is motion with the left
    button held (button number 0 plus the 32 motion bit), and `Cb=0` + `m`
    is the release.
    """
    tui.send(f"\x1b[<0;{start_col};{row}M", settle=0.10)
    mid = (start_col + end_col) // 2
    if mid not in (start_col, end_col):
        tui.send(f"\x1b[<32;{mid};{row}M", settle=0.08)
    tui.send(f"\x1b[<32;{end_col};{row}M", settle=0.12)
    tui.send(f"\x1b[<0;{end_col};{row}m", settle=0.20)


def run_header_shortcuts_and_seam_revert(croft_bin: str) -> None:
    print(
        "[3/7] Diff header ↶/↷/↑/↓ hover, Alt jump/overwrite, undo/redo and seam → revert..."
    )
    with tempfile.TemporaryDirectory(prefix="croft-diff-scm-") as ws_str:
        ws = Path(ws_str)
        f = ws / "sample.txt"
        old_lines = [f"line {i:02d}" for i in range(20)]
        old_lines[2] = "old one"
        old_lines[12] = "old two"
        old_text = "\n".join(old_lines) + "\n"
        f.write_text(old_text)

        def git(*args: str) -> str:
            out = subprocess.run(
                ["git", "-C", str(ws), *args],
                capture_output=True,
                text=True,
            )
            assert out.returncode == 0, out.stderr
            return out.stdout

        git("init", "-q")
        git("config", "user.email", "test@example.com")
        git("config", "user.name", "Test")
        git("add", "sample.txt")
        git("commit", "-q", "-m", "init")
        new_lines = list(old_lines)
        new_lines[2] = "new one"
        new_lines[12] = "new two"
        new_text = "\n".join(new_lines) + "\n"
        f.write_text(new_text)

        tui = vt.RealCroftPty(croft_bin, ws, f, cols=200, rows=40)
        try:
            tui.wait_ready("NORMAL")
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("git open changes", settle=0.35)
            tui.wait_contains("Git: Open Changes")
            tui.send(b"\r", settle=0.8)
            wait_for(
                tui,
                lambda s: "old one" in s
                and "new one" in s
                and "old two" in s
                and "new two" in s,
                "the Source Control HEAD-vs-working diff view",
            )

            # Header now carries ↶ ↷ ↑ ↓ (history pair left of the arrows);
            # the footer shows the Alt jump/overwrite hints and `: 1/2`.
            wait_for(
                tui,
                lambda s: "↶" in s
                and "↷" in s
                and "→" in s
                and has_footer(s, ": 1/2")
                and "Alt + →" in s
                and "Alt + ↓" in s
                and "Alt + ↑" in s
                and "left over right" in s,
                "header ↶ ↷ ↑ ↓, seam → and Alt footer hints",
            )
            footer = next(
                line
                for line in tui.screen_text().splitlines()
                if line.rstrip().endswith(": 1/2") and "Alt" in line
            )
            assert "Alt + ←" not in footer and "right over left" not in footer, (
                f"an SCM diff must not advertise right→left overwrite: {footer!r}"
            )
            assert (
                "F7" not in footer and "Ctrl" not in footer and "Shift" not in footer
            ), f"retired F7/Ctrl+Alt hints must be gone: {footer!r}"

            # The palette command keeps unstage reachable but no longer
            # advertises a diff key: u / U undo hunk edits now.
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("unstage hunk", settle=0.35)
            pal = wait_for(
                tui,
                lambda s: "Git: Unstage Hunk" in s,
                "Command Palette lists Git: Unstage Hunk",
            )
            assert "U in diff" not in pal, (
                f"Git: Unstage Hunk must not advertise the retired diff U key:\n{pal[-800:]}"
            )
            tui.send(ESC, settle=0.35)
            wait_for(
                tui,
                lambda s: "Type a command" not in s and has_footer(s, ": 1/2"),
                "Esc closes the Command Palette back to the diff",
            )

            up_col, up_row = header_arrow(tui, "↑")
            down_col, down_row = header_arrow(tui, "↓")
            undo_col, undo_row = cell_of(tui, "↶")
            redo_col, redo_row = cell_of(tui, "↷")
            hover_cell(tui, up_col, up_row)
            wait_for(
                tui,
                lambda s: "Previous change (Alt+Up)" in s,
                "↑ hover shows Previous change (Alt+Up)",
            )
            hover_cell(tui, down_col, down_row)
            wait_for(
                tui,
                lambda s: "Next change (Alt+Down)" in s,
                "↓ hover shows Next change (Alt+Down)",
            )
            hover_cell(tui, undo_col, undo_row)
            wait_for(
                tui,
                lambda s: "Undo hunk edit (u)" in s,
                "↶ hover shows Undo hunk edit (u)",
            )
            hover_cell(tui, redo_col, redo_row)
            wait_for(
                tui,
                lambda s: "Redo hunk edit (Ctrl+U)" in s,
                "↷ hover shows Redo hunk edit (Ctrl+U)",
            )
            hover_cell(tui, 2, 2)

            # An empty history answers both undo/redo chords with a message
            # and never stages/unstages the hunk (`u` used to unstage).
            for label, seq, want in [
                ("u with empty history", KEY_U, "Nothing to undo"),
                ("raw Ctrl+U with empty history", CTRL_U_RAW, "Nothing to redo"),
                ("kitty Ctrl+U with empty history", CTRL_U_KITTY, "Nothing to redo"),
            ]:
                tui.send(seq, settle=0.40)
                wait_for(
                    tui,
                    lambda s, want=want: want in s,
                    f"{label} reports {want!r}",
                )
                assert diff_position(tui) == "1/2"
            assert git("diff", "--cached", "--name-only").strip() == "", (
                "undo/redo must not stage or unstage anything"
            )
            assert f.read_text() == new_text

            # The retired diff chords (F7, Shift+F7, CSI 31~, F14 CSI 29~,
            # Ctrl+Alt+arrows and the Ctrl-only fallback) no longer jump.
            for label, seq in [
                ("F7", F7_XTERM),
                ("Shift+F7", SHIFT_F7_XTERM),
                ("Shift+F7 kitty", SHIFT_F7_KITTY),
                ("Shift+F7 CSI 31~", SHIFT_F7_CSI31),
                ("F14 CSI 29~", F14_CSI29),
                ("Ctrl+Alt+Down", CTRL_ALT_DOWN),
                ("Ctrl+Alt+Up", CTRL_ALT_UP),
                ("Ctrl+Down", CTRL_DOWN),
                ("Ctrl+Up", CTRL_UP),
            ]:
                tui.send("gg", settle=0.25)
                tui.send(seq, settle=0.35)
                tui.pump(0.10)
                assert diff_position(tui) == "1/2", (
                    f"{label} must not jump a diff hunk; saw {diff_position(tui)}"
                )
                assert "NORMAL" in tui.screen_text()

            def goto_first_hunk(total: int = 2) -> None:
                tui.send("gg", settle=0.25)
                tui.send(ALT_DOWN, settle=0.35)
                want = f"1/{total}"
                wait_for(
                    tui,
                    lambda s: diff_position(tui) == want and "NORMAL" in s,
                    f"reset to hunk 1/{total}",
                )

            # Real xterm Alt+Down / Alt+Up jump hunks; Ctrl+G reports
            # `diff row/total col col`, while the footer follows the caret.
            goto_first_hunk()
            tui.send(ALT_DOWN, settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 13/20 col " in s and has_footer(s, ": 2/2"),
                "Alt+Down jumps to the second hunk and footer : 2/2",
            )
            tui.send(ALT_UP, settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 3/20 col " in s and has_footer(s, ": 1/2"),
                "Alt+Up jumps back to the first hunk and footer : 1/2",
            )

            # kitty CSI-u and Meta-prefixed encodings jump the same hunks.
            goto_first_hunk()
            tui.send(ALT_DOWN_KITTY, settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 13/20 col " in s and has_footer(s, ": 2/2"),
                "kitty Alt+Down jumps to hunk 2",
            )
            tui.send(ALT_UP_META, settle=0.35)
            tui.send(vt.ctrl("g"), settle=0.25)
            wait_for(
                tui,
                lambda s: "diff 3/20 col " in s and has_footer(s, ": 1/2"),
                "Meta Alt+Up jumps back to hunk 1",
            )

            # Every Vim state: `:` command line, `/` search line, pending
            # find/operator/count and Visual: the Alt chord jumps, drops the
            # transient state and lands in clean Normal mode.
            for label, enter, seq in [
                ("command line", b":", ALT_DOWN),
                ("search line", b"/", ALT_DOWN),
                ("pending find", b"f", ALT_DOWN),
                ("pending operator", b"d", ALT_DOWN),
                ("pending count", b"2", ALT_DOWN),
                ("Visual char", b"v", ALT_DOWN),
                ("Visual line", b"V", ALT_DOWN),
            ]:
                goto_first_hunk()
                tui.send(enter, settle=0.25)
                tui.send(seq, settle=0.45)
                wait_for(
                    tui,
                    lambda s: diff_position(tui) == "2/2" and "NORMAL" in s,
                    f"{label} + Alt chord jumps to hunk 2 and returns to Normal",
                )
                scr = tui.screen_text()
                assert (
                    "VISUAL" not in scr
                    and "V-LINE" not in scr
                    and "V-BLOCK" not in scr
                ), f"{label}: stale Visual state after the Alt chord:\n{scr[-600:]}"

            # Right→left overwrite is refused in a Source Control diff: its
            # left side is the HEAD snapshot, not a file on disk.
            goto_first_hunk()
            tui.send(ALT_LEFT, settle=0.40)
            wait_for(
                tui,
                lambda s: "Right-to-left overwrite needs a two-file diff" in s,
                "Alt+Left refused on a Source Control diff",
            )
            assert f.read_text() == new_text, (
                "the refused right→left chord must not touch the working file"
            )
            assert diff_position(tui) == "1/2"

            # Hover the top seam → button, then click it: it reverts that hunk
            # immediately with no confirm dialog, so only the first hunk is
            # overwritten from the left side.
            btn_col, btn_row = cell_of(tui, "→")
            hover_cell(tui, btn_col, btn_row)
            wait_for(
                tui,
                lambda s: "Revert hunk (Alt+Right)" in s,
                "→ hover names the revert block and Alt+Right",
            )
            tui.send(
                f"\x1b[<0;{btn_col};{btn_row}M\x1b[<0;{btn_col};{btn_row}m",
                settle=0.35,
            )
            assert "REVERT HUNK?" not in tui.screen_text(), (
                "the seam button reverts immediately, with no confirm dialog"
            )
            expected = list(old_lines)
            expected[12] = "new two"
            expected_text = "\n".join(expected) + "\n"
            wait_file_until(
                tui,
                f,
                lambda s: s == expected_text,
                "clicking → reverts only the clicked hunk",
            )
            wait_for(
                tui,
                lambda s: "new one" not in s
                and "old one" in s
                and "new two" in s
                and has_footer(s, ": 1/1"),
                "the reverted hunk disappears and footer : 1/1",
            )

            # Header ↶ restores the file, header ↷ redoes the revert; then
            # `u` / kitty Ctrl+U do the same from the keyboard.
            undo_col, undo_row = cell_of(tui, "↶")
            hover_cell(tui, undo_col, undo_row)
            wait_for(
                tui,
                lambda s: "Undo hunk edit (u)" in s,
                "↶ hover still names Undo hunk edit (u)",
            )
            tui.send(
                f"\x1b[<0;{undo_col};{undo_row}M\x1b[<0;{undo_col};{undo_row}m",
                settle=0.35,
            )
            wait_file_until(
                tui, f, lambda s: s == new_text, "clicking ↶ undoes the revert"
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/2") and "Undid:" in s,
                "header ↶ restores two hunks and reports Undid:",
            )
            redo_col, redo_row = cell_of(tui, "↷")
            hover_cell(tui, redo_col, redo_row)
            wait_for(
                tui,
                lambda s: "Redo hunk edit (Ctrl+U)" in s,
                "↷ hover still names Redo hunk edit (Ctrl+U)",
            )
            tui.send(
                f"\x1b[<0;{redo_col};{redo_row}M\x1b[<0;{redo_col};{redo_row}m",
                settle=0.35,
            )
            wait_file_until(
                tui, f, lambda s: s == expected_text, "clicking ↷ redoes the revert"
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1") and "Redid:" in s,
                "header ↷ leaves one hunk and reports Redid:",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(tui, f, lambda s: s == new_text, "u undoes the revert")
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/2") and "Undid:" in s,
                "u restores two hunks and reports Undid:",
            )
            tui.send(CTRL_U_KITTY, settle=0.55)
            wait_file_until(
                tui, f, lambda s: s == expected_text, "kitty Ctrl+U redoes the revert"
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1") and "Redid:" in s,
                "kitty Ctrl+U leaves one hunk and reports Redid:",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui, f, lambda s: s == new_text, "u restores both hunks again"
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/2") and "Undid:" in s,
                "second u restores two hunks",
            )

            # Real xterm Alt+Right and kitty CSI-u Alt+Right revert the
            # remaining hunks: the Source Control diff reuses the left→right
            # overwrite as a revert.
            goto_first_hunk()
            tui.send(ALT_RIGHT, settle=0.55)
            wait_file_until(
                tui, f, lambda s: s == expected_text, "xterm Alt+Right reverts hunk 1"
            )
            wait_for(
                tui,
                lambda s: "Reverted hunk" in s and has_footer(s, ": 1/1"),
                "xterm Alt+Right reports Reverted hunk and refreshes to : 1/1",
            )
            goto_first_hunk(total=1)
            tui.send(ALT_RIGHT_KITTY, settle=0.55)
            wait_file_until(
                tui,
                f,
                lambda s: s == old_text,
                "kitty Alt+Right reverts the last SCM hunk",
            )
            wait_for(
                tui,
                lambda s: "new two" not in s
                and "old two" in s
                and has_footer(s, ": 0/0"),
                "the second hunk disappears and footer : 0/0",
            )

            # LIFO history: `u` restores the last revert, raw Ctrl+U redoes it.
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui,
                f,
                lambda s: s == expected_text,
                "u restores the last SCM revert",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1") and "Undid:" in s,
                "u after both reverts leaves one hunk and reports Undid:",
            )
            tui.send(CTRL_U_RAW, settle=0.60)
            wait_file_until(
                tui, f, lambda s: s == old_text, "raw Ctrl+U redoes the last revert"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "raw Ctrl+U returns to : 0/0",
            )

            # Vim command/search lines and pending prefixes own `u` and
            # Ctrl+U for text input: in `:` `u` types the command and Ctrl+U
            # clears the line instead of undoing/redoing; after pending `f`
            # `u` is the find target. A bare `u` after them still undoes the
            # diff edit, proving the Vim inputs never drained or reordered
            # the history.
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui,
                f,
                lambda s: s == expected_text,
                "u restores the last SCM revert before the Vim-state checks",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1")
                and "NORMAL" in s,
                "one hunk and Normal before the Vim-state checks",
            )

            # Shift+U (`U`) is the same undo chord: the raw xterm uppercase
            # byte and kitty CSI-u Shift+u both undo, with Ctrl+U redoing
            # each in turn.
            for label, undo_seq, redo_seq in [
                ("raw Shift+U", SHIFT_U_RAW, CTRL_U_KITTY),
                ("kitty Shift+U", SHIFT_U_KITTY, CTRL_U_RAW),
            ]:
                tui.send(undo_seq, settle=0.60)
                wait_file_until(
                    tui,
                    f,
                    lambda s: s == new_text,
                    f"{label} undoes the last SCM revert",
                )
                wait_for(
                    tui,
                    lambda s: (diff_position(tui) or "").endswith("/2")
                    and "Undid:" in s,
                    f"{label} restores both SCM hunks and reports Undid:",
                )
                tui.send(redo_seq, settle=0.60)
                wait_file_until(
                    tui,
                    f,
                    lambda s: s == expected_text,
                    f"{label}: Ctrl+U redoes the SCM revert",
                )
                wait_for(
                    tui,
                    lambda s: diff_position(tui) == "1/1" and "Redid:" in s,
                    f"{label}: Ctrl+U returns to one SCM hunk and reports Redid:",
                )

            tui.send(b":", settle=0.25)
            tui.send(KEY_U, settle=0.30)
            wait_for(
                tui,
                lambda s: ":u" in s,
                "u is typed into the Vim command line as :u",
            )
            assert f.read_text() == expected_text, (
                "u in the Vim command line must not undo the last revert"
            )
            assert diff_position(tui) == "1/1", (
                "the diff stays on one hunk while :u is being typed"
            )
            tui.send(b"\x1b", settle=0.30)
            wait_for(
                tui,
                lambda s: "NORMAL" in s and ":u" not in s,
                "Esc cancels :u back to Normal",
            )
            assert f.read_text() == expected_text

            # `:` then text then raw and kitty Ctrl+U: both clear the command
            # line rather than redoing the revert waiting on the redo stack.
            for label, seq in [
                ("raw Ctrl+U", CTRL_U_RAW),
                ("kitty Ctrl+U", CTRL_U_KITTY),
            ]:
                tui.send(b":", settle=0.25)
                tui.send("where", settle=0.25)
                wait_for(
                    tui,
                    lambda s: ":where" in s,
                    f"{label}: typed text on the Vim command line",
                )
                tui.send(seq, settle=0.30)
                wait_for(
                    tui,
                    lambda s: ":where" not in s,
                    f"{label} clears the Vim command line",
                )
                assert f.read_text() == expected_text, (
                    f"{label} in the Vim command line must not redo the last revert"
                )
                assert diff_position(tui) == "1/1"
                tui.send(b"\x1b", settle=0.30)
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s,
                    f"Esc cancels after {label} cleared the line",
                )

            # pending find `f` then `u`: Vim consumes u as the find target,
            # not as the diff undo/redo chord.
            tui.send(b"f", settle=0.25)
            tui.send(KEY_U, settle=0.35)
            assert f.read_text() == expected_text, (
                "u after pending f must be the find target, not diff undo"
            )
            assert diff_position(tui) == "1/1"
            assert "NORMAL" in tui.screen_text()

            # A bare `u` after those still undoes, and kitty Ctrl+U redoes,
            # proving the Vim inputs never drained or reordered the history.
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui,
                f,
                lambda s: s == new_text,
                "a bare u after Vim command/pending input undoes the SCM revert",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/2")
                and "Undid:" in s,
                "bare u restores both SCM hunks and reports Undid:",
            )
            tui.send(CTRL_U_KITTY, settle=0.60)
            wait_file_until(
                tui,
                f,
                lambda s: s == expected_text,
                "kitty Ctrl+U after Vim input redoes the SCM revert",
            )
            wait_for(
                tui,
                lambda s: diff_position(tui) == "1/1" and "Redid:" in s,
                "kitty Ctrl+U returns to one SCM hunk and reports Redid:",
            )

            assert git("diff", "--cached", "--name-only").strip() == "", (
                "SCM reverts and undo/redo must never stage anything"
            )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  ok")


def run_two_file_overwrite_hunks(croft_bin: str) -> None:
    print(
        "[4/7] Two-file diff Alt+Right/Left overwrite, u/Ctrl+U undo/redo, "
        "header ↶/↷ buttons and footer hints..."
    )
    with tempfile.TemporaryDirectory(prefix="croft-diff-twofile-") as ws_str:
        ws = Path(ws_str)
        left = ws / "left.txt"
        right = ws / "right.txt"
        left_lines = [f"L{i:02d}" for i in range(24)]
        right_lines = list(left_lines)
        for idx in (1, 5, 9, 13, 17, 21):
            right_lines[idx] = f"R{idx:02d}"
        left_text = "\n".join(left_lines) + "\n"
        right_text = "\n".join(right_lines) + "\n"
        left.write_text(left_text)
        right.write_text(right_text)
        z_alpha = ws / "z_alpha.txt"
        z_beta = ws / "z_beta.txt"
        z_alpha.write_text("A0\nsame\n")
        z_beta.write_text("B0\nsame\n")

        # Vim starts off: the Alt chords and hints work independently of Vim.
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=left,
            config={"vim_mode": False},
            cols=200,
            rows=40,
        )
        try:
            wait_for(
                tui,
                lambda s: "left.txt" in s and "L00" in s,
                "non-Vim editor with left.txt open",
                timeout=8.0,
            )
            tui.pump(0.25)

            # Cmd+K S keeps left.txt as the compare anchor; Ctrl+P opens
            # right.txt; Cmd+K C diffs left ↔ right as a two-file diff.
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("s", settle=0.40)
            wait_for(
                tui,
                lambda s: "Selected left.txt for compare" in s,
                "Cmd+K S selects left.txt for compare",
            )
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("right", settle=0.35)
            wait_for(tui, lambda s: "right.txt" in s, "Go to File finds right.txt")
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "R01" in s and "left.txt" in s,
                "right.txt opens in its own tab",
            )
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("c", settle=0.50)
            wait_for(
                tui,
                lambda s: "left.txt" in s
                and "right.txt" in s
                and "L01" in s
                and "R01" in s
                and has_footer(s, ": 1/6"),
                "two-file diff left.txt ↔ right.txt with footer : 1/6",
            )

            # With Vim off the footer still advertises both Alt overwrite
            # directions and the Alt jump hints (no F7/Ctrl+Alt any more).
            scr = wait_for(
                tui,
                lambda s: "Alt + \u2192" in s
                and "Alt + \u2190" in s
                and "left over right" in s
                and "right over left" in s
                and "Alt + \u2193" in s
                and "Alt + \u2191" in s
                and has_footer(s, ": 1/6"),
                "non-Vim two-file diff footer Alt hints",
            )
            footer = next(
                line
                for line in scr.splitlines()
                if line.rstrip().endswith(": 1/6") and "Alt" in line
            )
            assert "F7" not in footer and "Ctrl" not in footer and "Shift" not in footer, (
                f"retired F7/Ctrl+Alt hints must be gone: {footer!r}"
            )

            # The retired Ctrl+Alt encodings leave both files alone.
            before = (left.read_text(), right.read_text())
            for chord in (
                CTRL_ALT_RIGHT,
                CTRL_ALT_LEFT,
                CTRL_ALT_RIGHT_KITTY,
                CTRL_ALT_LEFT_KITTY,
                CTRL_ALT_RIGHT_META,
                CTRL_ALT_LEFT_META,
            ):
                tui.send(chord, settle=0.30)
            assert (left.read_text(), right.read_text()) == before, (
                "Ctrl+Alt+Right/Left must not overwrite a diff any more"
            )
            assert "Overwrote" not in tui.screen_text()

            # Empty undo/redo stacks answer with a message and touch nothing.
            for label, seq, want in [
                ("u empty stack", KEY_U, "Nothing to undo"),
                ("raw Ctrl+U empty stack", CTRL_U_RAW, "Nothing to redo"),
                ("kitty Ctrl+U empty stack", CTRL_U_KITTY, "Nothing to redo"),
            ]:
                tui.send(seq, settle=0.40)
                wait_for(
                    tui,
                    lambda s, want=want: want in s,
                    f"Vim off {label} reports {want!r}",
                )
            assert (left.read_text(), right.read_text()) == before

            # Vim off: xterm Alt+Right overwrites right from left, u restores,
            # raw Ctrl+U redoes, u restores again.
            tui.send(ALT_RIGHT, settle=0.55)
            want_right = list(right_lines)
            want_right[1] = "L01"
            want_right_text = "\n".join(want_right) + "\n"
            wait_file_until(
                tui,
                right,
                lambda s: s == want_right_text,
                "Vim off xterm Alt+Right overwrites right.txt hunk 1",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "Vim off Alt+Right refreshes to : 1/5",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui, right, lambda s: s == right_text, "Vim off u restores right.txt"
            )
            wait_for(
                tui, lambda s: has_footer(s, ": 1/6"), "Vim off u refreshes to : 1/6"
            )
            tui.send(CTRL_U_RAW, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == want_right_text,
                "Vim off raw Ctrl+U redoes the overwrite",
            )
            wait_for(
                tui, lambda s: has_footer(s, ": 1/5"), "Vim off raw Ctrl+U refreshes to : 1/5"
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui, right, lambda s: s == right_text, "Vim off u restores right.txt again"
            )
            wait_for(
                tui, lambda s: has_footer(s, ": 1/6"), "Vim off second u refreshes to : 1/6"
            )

            # Vim off: kitty Alt+Left overwrites left from right; u restores,
            # kitty Ctrl+U redoes, u restores again.
            tui.send(ALT_LEFT_KITTY, settle=0.55)
            want_left = list(left_lines)
            want_left[1] = "R01"
            want_left_text = "\n".join(want_left) + "\n"
            wait_file_until(
                tui,
                left,
                lambda s: s == want_left_text,
                "Vim off kitty Alt+Left overwrites left.txt hunk 1",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "Vim off Alt+Left refreshes to : 1/5",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui, left, lambda s: s == left_text, "Vim off u restores left.txt"
            )
            wait_for(
                tui, lambda s: has_footer(s, ": 1/6"), "Vim off u restores : 1/6"
            )
            tui.send(CTRL_U_KITTY, settle=0.55)
            wait_file_until(
                tui,
                left,
                lambda s: s == want_left_text,
                "Vim off kitty Ctrl+U redoes the right→left overwrite",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "Vim off kitty Ctrl+U refreshes to : 1/5",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui, left, lambda s: s == left_text, "Vim off u restores left.txt again"
            )
            wait_for(
                tui, lambda s: has_footer(s, ": 1/6"), "Vim off back to : 1/6"
            )

            # A second diff view has no history of its own: u / Ctrl+U there
            # report the empty stacks and must not discard the first diff's
            # pending edit history, so switching back still undoes it.
            tui.send(ALT_RIGHT, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == want_right_text,
                "Alt+Right before opening a second diff view",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "the first diff view has one pending undo entry",
            )
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("z_alpha", settle=0.35)
            wait_for(
                tui, lambda s: "z_alpha.txt" in s, "Go to File finds z_alpha.txt"
            )
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "z_alpha.txt" in s and "A0" in s,
                "z_alpha.txt opens in its own tab",
            )
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("s", settle=0.40)
            wait_for(
                tui,
                lambda s: "Selected z_alpha.txt for compare" in s,
                "Cmd+K S selects z_alpha.txt for compare",
            )
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("z_beta", settle=0.35)
            wait_for(tui, lambda s: "z_beta.txt" in s, "Go to File finds z_beta.txt")
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "z_beta.txt" in s and "B0" in s,
                "z_beta.txt opens in its own tab",
            )
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("c", settle=0.50)
            wait_for(
                tui,
                lambda s: "z_alpha.txt" in s
                and "z_beta.txt" in s
                and "A0" in s
                and "B0" in s
                and has_footer(s, ": 1/1"),
                "second two-file diff z_alpha.txt \u2194 z_beta.txt with footer : 1/1",
            )
            tui.send(KEY_U, settle=0.40)
            wait_for(
                tui,
                lambda s: "Nothing to undo" in s,
                "u in the second diff view reports Nothing to undo",
            )
            tui.send(CTRL_U_KITTY, settle=0.40)
            wait_for(
                tui,
                lambda s: "Nothing to redo" in s,
                "Ctrl+U in the second diff view reports Nothing to redo",
            )
            assert z_alpha.read_text() == "A0\nsame\n"
            assert z_beta.read_text() == "B0\nsame\n"
            assert right.read_text() == want_right_text, (
                "undo/redo in the second diff view must not touch the first diff's file"
            )
            # Walk the tabs back to the first diff and confirm its history is
            # still intact: u restores right.txt and refreshes to : 1/6.
            found_first = False
            for seq in (ALT_K, ALT_J):
                for _ in range(8):
                    scr = tui.screen_text()
                    if "1\u201324 of 24" in scr and has_footer(scr, ": 1/5"):
                        found_first = True
                        break
                    tui.send(seq, settle=0.30)
                if found_first:
                    break
            assert found_first, (
                "Alt+K / Alt+J could not return to the first diff view:\n"
                + tui.screen_text()[-1200:]
            )
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui,
                right,
                lambda s: s == right_text,
                "u after returning to the first diff undoes its pending overwrite",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/6"),
                "the first diff history survived the second view's u / Ctrl+U",
            )

            # 真实点击标题栏中的 ↔ 交换左右后，TwoFiles 的 undo/redo 栈继续
            # 有效：交换态 u 恢复文件、Ctrl+U 重做，仍保持交换方向；再点 ↔
            # 恢复方向后同一栈仍可撤销。
            def click_header_swap(what: str) -> None:
                header = None
                for y, row in enumerate(tui.grid):
                    line = "".join(row)
                    if (
                        "\u21b6" in line
                        and "\u21b7" in line
                        and "\u2191" in line
                        and "\u2193" in line
                    ):
                        x = next(
                            (i for i, cell in enumerate(row) if cell == "\u2194"),
                            None,
                        )
                        assert x is not None, f"{what}: diff 标题栏没有 ↔：\n{line}"
                        header = (x, y)
                        break
                assert header is not None, (
                    f"{what}: diff 标题栏按钮条不在屏幕上：\n{tui.screen_text()}"
                )
                x, y = header
                tui.send(
                    f"\x1b[<0;{x + 1};{y + 1}M\x1b[<0;{x + 1};{y + 1}m",
                    settle=0.5,
                )

            tui.send(ALT_RIGHT, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == want_right_text,
                "Alt+Right before swapping the two-file diff",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "one pending undo entry before swapping",
            )
            click_header_swap("swap the two-file diff")
            wait_for(
                tui,
                lambda s: "Swapped diff left and right" in s,
                "clicking ↔ swaps the two-file diff",
            )
            wait_for(
                tui,
                lambda s: "right.txt \u2194 left.txt" in s,
                "swapped tab label puts right.txt on the left",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == right_text,
                "u at the swapped two-file diff restores right.txt",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/6"),
                "u at the swapped diff refreshes to : 1/6",
            )
            tui.send(CTRL_U_KITTY, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == want_right_text,
                "Ctrl+U at the swapped diff redoes the overwrite",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "Ctrl+U at the swapped diff refreshes to : 1/5",
            )
            assert "right.txt \u2194 left.txt" in tui.screen_text(), (
                "undo/redo at the swapped diff must keep the swapped direction"
            )
            click_header_swap("restore the two-file diff direction")
            wait_for(
                tui,
                lambda s: "Diff sides restored" in s,
                "clicking ↔ again restores the two-file diff",
            )
            wait_for(
                tui,
                lambda s: "left.txt \u2194 right.txt" in s,
                "restored tab label puts left.txt on the left",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui,
                right,
                lambda s: s == right_text,
                "u after restoring the direction restores right.txt",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/6"),
                "u after restoring the direction refreshes to : 1/6",
            )

            # Turn Vim on in the diff: the footer keeps both Alt overwrite
            # hints and the Alt jump hints.
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("toggle vim", settle=0.35)
            tui.wait_contains("Toggle Vim Mode")
            tui.send(b"\r", settle=0.60)
            wait_for(
                tui,
                lambda s: "NORMAL" in s
                and "Alt + \u2192" in s
                and "Alt + \u2190" in s
                and "left over right" in s
                and "right over left" in s
                and has_footer(s, ": 1/6"),
                "Vim two-file diff footer Alt hints and : 1/6",
            )

            # Navigation chords move the counter along with the caret.
            tui.send("gg", settle=0.30)
            tui.send("j", settle=0.20)
            wait_for(
                tui,
                lambda s: "NORMAL" in s and has_footer(s, ": 1/6"),
                "footer : 1/6 on the first hunk",
            )
            tui.send(ALT_DOWN, settle=0.35)
            wait_for(
                tui,
                lambda s: has_footer(s, ": 2/6"),
                "Alt+Down moves the footer to : 2/6",
            )
            tui.send(ALT_UP, settle=0.35)
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/6"),
                "Alt+Up moves the footer back to : 1/6",
            )

            # With Vim on, the four overwrite chords also work in Vim's
            # Command/Search/pending/Visual states and leave Vim clean; undo
            # restores the untouched files after each.
            for label, enter, chord, target, want_line in [
                ("command line", b":", ALT_RIGHT, right, "L01"),
                ("search line", b"/", ALT_LEFT, left, "R01"),
                ("pending find", b"f", ALT_RIGHT, right, "L01"),
                ("Visual line", b"V", ALT_LEFT, left, "R01"),
            ]:
                tui.send("gg", settle=0.30)
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s and has_footer(s, ": 1/6"),
                    f"{label}: parked at hunk 1",
                )
                tui.send(enter, settle=0.25)
                tui.send(chord, settle=0.50)
                want_text = (
                    right_text.replace("R01", want_line)
                    if target == right
                    else left_text.replace("L01", want_line)
                )
                wait_file_until(
                    tui, target, lambda s, w=want_text: s == w, f"{label} + chord overwrites"
                )
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s
                    and "VISUAL" not in s
                    and "V-LINE" not in s
                    and has_footer(s, ": 1/5"),
                    f"{label} + chord leaves Normal and refreshes to : 1/5",
                )
                tui.send(KEY_U, settle=0.55)
                restored = right_text if target == right else left_text
                wait_file_until(
                    tui, target, lambda s, r=restored: s == r, f"{label} undo restores the file"
                )
                wait_for(
                    tui,
                    lambda s: "NORMAL" in s and has_footer(s, ": 1/6"),
                    f"{label}: undo returns to : 1/6",
                )
            assert (left.read_text(), right.read_text()) == (left_text, right_text)

            expected_left = list(left_lines)
            expected_right = list(right_lines)

            def expect_files(what: str) -> None:
                lwant = "\n".join(expected_left) + "\n"
                rwant = "\n".join(expected_right) + "\n"
                wait_file_until(tui, left, lambda s: s == lwant, f"{what} (left.txt)")
                wait_file_until(tui, right, lambda s: s == rwant, f"{what} (right.txt)")

            # 1. xterm Alt+Right: left overwrites right (hunk 1).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/6"), "footer : 1/6 before hunk 1")
            tui.send(ALT_RIGHT, settle=0.50)
            expected_right[1] = "L01"
            expect_files("xterm Alt+Right left→right hunk 1")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/5"),
                "xterm left→right overwrites right.txt and refreshes to : 1/5",
            )

            # 2. kitty CSI-u Alt+Left: right overwrites left (hunk 5).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/5"), "footer : 1/5 before hunk 2")
            tui.send(ALT_LEFT_KITTY, settle=0.50)
            expected_left[5] = "R05"
            expect_files("kitty Alt+Left right→left hunk 5")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/4"),
                "kitty right→left overwrites left.txt and refreshes to : 1/4",
            )

            # 3. kitty CSI-u Alt+Right: left overwrites right (hunk 9).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/4"), "footer : 1/4 before hunk 3")
            tui.send(ALT_RIGHT_KITTY, settle=0.50)
            expected_right[9] = "L09"
            expect_files("kitty Alt+Right left→right hunk 9")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/3"),
                "kitty left→right overwrites right.txt and refreshes to : 1/3",
            )

            # 4. xterm Alt+Left: right overwrites left (hunk 13).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/3"), "footer : 1/3 before hunk 4")
            tui.send(ALT_LEFT, settle=0.50)
            expected_left[13] = "R13"
            expect_files("xterm Alt+Left right→left hunk 13")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/2"),
                "xterm right→left overwrites left.txt and refreshes to : 1/2",
            )

            # 5. Meta ESC + Alt+Right: left overwrites right (hunk 17).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/2"), "footer : 1/2 before hunk 5")
            tui.send(ALT_RIGHT_META, settle=0.50)
            expected_right[17] = "L17"
            expect_files("Meta Alt+Right left→right hunk 17")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1"),
                "Meta left→right overwrites right.txt and refreshes to : 1/1",
            )

            # 6. Meta ESC + Alt+Left: right overwrites left (hunk 21).
            tui.send("gg", settle=0.35)
            wait_for(tui, lambda s: has_footer(s, ": 1/1"), "footer : 1/1 before hunk 6")
            tui.send(ALT_LEFT_META, settle=0.50)
            expected_left[21] = "R21"
            expect_files("Meta Alt+Left right→left hunk 21")
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "Meta right→left overwrites left.txt and refreshes to : 0/0",
            )
            assert expected_left == expected_right, (
                "the six overwrites must leave both files equal:\n"
                f"{expected_left!r}\n{expected_right!r}"
            )

            # Undo/redo across the refreshed diff view: u restores the last
            # overwrite (left[21] L21, one hunk), Ctrl+U redoes it, u undoes
            # it again.
            undone_left = list(expected_left)
            undone_left[21] = "L21"
            undone_text = "\n".join(undone_left) + "\n"
            equal_text = "\n".join(expected_left) + "\n"
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui, left, lambda s: s == undone_text, "u restores the last overwrite"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1"),
                "u leaves one hunk (: 1/1)",
            )
            tui.send(CTRL_U_RAW, settle=0.60)
            wait_file_until(
                tui, left, lambda s: s == equal_text, "raw Ctrl+U redoes the last overwrite"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "raw Ctrl+U returns to : 0/0",
            )
            tui.send(KEY_U, settle=0.60)
            wait_file_until(
                tui, left, lambda s: s == undone_text, "u undoes the redo again"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1"),
                "u again leaves : 1/1",
            )

            # Header ↶ / ↷ buttons: hover tooltips, click redo then click undo.
            undo_col, undo_row = cell_of(tui, "\u21b6")
            redo_col, redo_row = cell_of(tui, "\u21b7")
            hover_cell(tui, undo_col, undo_row)
            wait_for(
                tui,
                lambda s: "Undo hunk edit (u)" in s,
                "↶ hover names Undo hunk edit (u)",
            )
            hover_cell(tui, redo_col, redo_row)
            wait_for(
                tui,
                lambda s: "Redo hunk edit (Ctrl+U)" in s,
                "↷ hover names Redo hunk edit (Ctrl+U)",
            )
            tui.send(
                f"\x1b[<0;{redo_col};{redo_row}M\x1b[<0;{redo_col};{redo_row}m",
                settle=0.40,
            )
            wait_file_until(
                tui, left, lambda s: s == equal_text, "clicking ↷ redoes the overwrite"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "clicking ↷ refreshes to : 0/0",
            )
            undo_col, undo_row = cell_of(tui, "\u21b6")
            tui.send(
                f"\x1b[<0;{undo_col};{undo_row}M\x1b[<0;{undo_col};{undo_row}m",
                settle=0.40,
            )
            wait_file_until(
                tui, left, lambda s: s == undone_text, "clicking ↶ undoes the overwrite"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1"),
                "clicking ↶ refreshes to : 1/1",
            )

            # A file changed on disk blocks the next undo instead of
            # clobbering it; the stacks are kept and the message names it.
            external_right = right_text + "external edit\n"
            right.write_text(external_right)
            tui.pump(0.60)
            tui.send(KEY_U, settle=0.55)
            wait_for(
                tui,
                lambda s: "Undo blocked: right.txt changed on disk since that hunk edit"
                in s,
                "a changed right.txt blocks the next undo with a clear message",
            )
            assert right.read_text() == external_right, (
                "the blocked undo must not overwrite the external change"
            )
            assert left.read_text() == undone_text, (
                "the blocked undo must not touch the other file either"
            )

            # A dirty text buffer for right.txt blocks undo before the
            # disk-bytes check; the stack stays intact and nothing is written.
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("right", settle=0.35)
            wait_for(
                tui, lambda s: "right.txt" in s, "Go to File finds right.txt again"
            )
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "external edit" in s
                and "NORMAL" in s
                and "Alt + \u2193" not in s,
                "right.txt opens in its text tab with the external bytes",
            )
            tui.send("G", settle=0.25)
            tui.send("A", settle=0.20)
            tui.send("Z", settle=0.20)
            tui.send(ESC, settle=0.30)
            wait_for(
                tui,
                lambda s: "external editZ" in s and "NORMAL" in s,
                "right.txt has an unsaved edit",
            )

            def find_screen(want: str, what: str) -> str:
                for seq in (ALT_K, ALT_J):
                    for _ in range(8):
                        scr = tui.screen_text()
                        if want == "first-diff":
                            if (
                                "Alt + \u2193" in scr
                                and "Alt + \u2191" in scr
                                and "external edit" in scr
                                and "A0" not in scr
                            ):
                                return scr
                        elif want == "right-dirty":
                            if "external editZ" in scr:
                                return scr
                        tui.send(seq, settle=0.30)
                raise AssertionError(
                    f"{what}; screen tail:\n" + tui.screen_text()[-1200:]
                )

            find_screen(
                "first-diff",
                "could not return to the first diff after editing right.txt",
            )
            tui.send(KEY_U, settle=0.55)
            wait_for(
                tui,
                lambda s: "Undo blocked: right.txt has unsaved changes" in s,
                "a dirty right.txt buffer blocks undo before the disk-bytes check",
            )
            assert right.read_text() == external_right, (
                "the dirty-buffer refusal must not write right.txt"
            )
            assert left.read_text() == undone_text

            # Discarding the dirty right.txt tab keeps the history: u now
            # reports the external disk change again, not an empty stack.
            find_screen(
                "right-dirty",
                "could not return to the dirty right.txt tab",
            )
            # Alt+W closes the tab in Vim mode (Ctrl+W is Vim's window prefix).
            tui.send(ESC, settle=0.15)
            tui.send(ALT_W, settle=0.35)
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" in s,
                "closing the dirty right.txt tab asks first",
            )
            tui.send("d", settle=0.45)
            wait_for(
                tui,
                lambda s: "UNSAVED CHANGES" not in s and "external editZ" not in s,
                "D closes the dirty right.txt tab without saving",
            )
            find_screen(
                "first-diff",
                "could not return to the first diff after discarding the dirty tab",
            )
            tui.send(KEY_U, settle=0.55)
            wait_for(
                tui,
                lambda s: "Undo blocked: right.txt changed on disk since that hunk edit"
                in s,
                "the stack survives the dirty-buffer refusal",
            )

            # A symlink swapped in for right.txt is refused too: undo never
            # writes through it and leaves the link target untouched.
            link_target = ws / "right_target.txt"
            link_target.write_text(external_right)
            right.unlink()
            right.symlink_to(link_target)
            tui.pump(0.60)
            tui.send(KEY_U, settle=0.55)
            wait_for(
                tui,
                lambda s: "Undo blocked: right.txt is no longer a regular file"
                in s,
                "a symlink at right.txt blocks undo as a non-regular target",
            )
            assert right.is_symlink(), "right.txt stays the symlink the undo refused"
            assert link_target.read_text() == external_right, (
                "the refused undo must not write through the symlink"
            )
            assert left.read_text() == undone_text

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  ok")


def screen_rows(tui: vt.RealCroftPty) -> list[str]:
    return ["".join(row).rstrip() for row in tui.grid]


def hunk_is_centred(tui: vt.RealCroftPty, needle: str, what: str) -> None:
    """Assert `needle` paints on the vertical middle row of the diff body."""
    rows = screen_rows(tui)
    header_y = next(
        (i for i, line in enumerate(rows) if "sample.txt" in line and "\u2194" in line),
        None,
    )
    assert header_y is not None, (
        f"{what}: diff header not on screen:\n" + "\n".join(rows)
    )
    footer_y = next(
        (i for i in range(header_y + 1, len(rows)) if "of 90" in rows[i]),
        None,
    )
    assert footer_y is not None, (
        f"{what}: diff footer not on screen:\n" + "\n".join(rows)
    )
    body_top = header_y + 1
    body_bottom = footer_y - 1
    body_height = body_bottom - body_top + 1
    y = next((i for i, line in enumerate(rows) if needle in line), None)
    assert y is not None, f"{what}: {needle!r} is not visible:\n" + "\n".join(rows)
    centre = body_top + (body_height - 1) // 2
    assert abs(y - centre) <= 1, (
        f"{what}: {needle!r} at screen row {y}, want body centre {centre} "
        f"(body {body_top}..={body_bottom}, height {body_height}):\n"
        + "\n".join(rows)
    )
    assert y - body_top >= 4, (
        f"{what}: {needle!r} still sits near the top "
        f"(body_top={body_top}, y={y})"
    )


def run_hunk_navigation_centres_active_change(croft_bin: str) -> None:
    print("[5/7] Hunk navigation centres the active change in the diff body...")
    with tempfile.TemporaryDirectory(prefix="croft-diff-center-") as ws_str:
        ws = Path(ws_str)
        f = ws / "sample.txt"
        old_lines = [f"line {i:02d}" for i in range(90)]
        f.write_text("\n".join(old_lines) + "\n")

        def git(*args: str) -> None:
            subprocess.run(
                ["git", "-C", str(ws), *args],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )

        git("init", "-q")
        git("config", "user.email", "test@example.com")
        git("config", "user.name", "Test")
        git("add", "sample.txt")
        git("commit", "-q", "-m", "init")
        new_lines = list(old_lines)
        new_lines[20] = "new twenty"
        new_lines[45] = "new fortyfive"
        new_lines[70] = "new seventy"
        f.write_text("\n".join(new_lines) + "\n")

        tui = vt.RealCroftPty(croft_bin, ws, f, cols=160, rows=36)
        try:
            tui.wait_ready("NORMAL")
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("git open changes", settle=0.35)
            tui.wait_contains("Git: Open Changes")
            tui.send(b"\r", settle=0.8)
            wait_for(
                tui,
                lambda s: "new twenty" in s and "NORMAL" in s,
                "the Source Control diff opens on the first hunk",
            )
            tui.pump(0.15)
            hunk_is_centred(tui, "new twenty", "initial hunk")

            tui.send(ALT_DOWN, settle=0.40)
            wait_for(
                tui,
                lambda s: "new fortyfive" in s,
                "Alt+Down reaches the second hunk",
            )
            tui.pump(0.10)
            hunk_is_centred(tui, "new fortyfive", "second hunk after Alt+Down")

            tui.send(ALT_DOWN, settle=0.40)
            wait_for(
                tui,
                lambda s: "new seventy" in s,
                "Alt+Down reaches the third hunk",
            )
            tui.pump(0.10)
            hunk_is_centred(tui, "new seventy", "third hunk after Alt+Down")

            tui.send(ALT_UP, settle=0.40)
            wait_for(
                tui,
                lambda s: "new fortyfive" in s and has_footer(s, ": 2/3"),
                "Alt+Up returns to the second hunk (: 2/3)",
            )
            tui.pump(0.10)
            hunk_is_centred(tui, "new fortyfive", "second hunk after Alt+Up")

            # The right-hand overview ruler paints one `━` tick per hunk.
            # The current hunk's tick carries the accent chip (fg + bg) so it
            # stands out from the red/green ticks; hover lifts a tick with the
            # same chip. A real mouse click on the last one jumps to hunk 3,
            # centring it, advancing the footer to : 3/3 and moving the
            # highlight to that tick.
            rows = screen_rows(tui)
            header_y = next(
                i for i, line in enumerate(rows) if "sample.txt" in line and "\u2194" in line
            )
            footer_y = next(
                i for i in range(header_y + 1, len(rows)) if "of 90" in rows[i]
            )
            markers = [
                (x + 1, y + 1)
                for y in range(header_y + 1, footer_y)
                for x, ch in enumerate(rows[y])
                if ch == "\u2501"
            ]
            assert len(markers) == 3, (
                f"expected one overview-ruler tick per hunk, got {markers}:\n"
                + "\n".join(rows)
            )
            assert len({x for x, _ in markers}) == 1, (
                f"hunk ticks must share one ruler column: {markers}"
            )
            styles_second = [
                tui.cell_style(x - 1, y - 1) for x, y in markers
            ]
            normal_bg = styles_second[0][1]
            active_style = styles_second[1]
            assert styles_second[2][1] == normal_bg, (
                "inactive ruler ticks share the normal background: "
                f"{styles_second!r}"
            )
            assert active_style[1] != normal_bg, (
                "the current hunk's ruler tick must be highlighted with the "
                f"accent background: {styles_second!r}"
            )
            marker_col, marker_row = markers[-1]
            hover_cell(tui, marker_col, marker_row)
            wait_for(tui, lambda s: "Jump to hunk" in s, "hunk tick hover tooltip")
            tui.pump(0.08)
            hover_style = tui.cell_style(marker_col - 1, marker_row - 1)
            assert hover_style == active_style, (
                "hovering a tick uses the same accent chip as the current hunk: "
                f"{hover_style!r} != {active_style!r}"
            )
            tui.send(
                f"\x1b[<0;{marker_col};{marker_row}M"
                f"\x1b[<0;{marker_col};{marker_row}m",
                settle=0.35,
            )
            hover_cell(tui, 2, 2)
            wait_for(
                tui,
                lambda s: "new seventy" in s and has_footer(s, ": 3/3"),
                "clicking the third hunk tick jumps to hunk 3 (: 3/3)",
            )
            tui.pump(0.10)
            hunk_is_centred(
                tui, "new seventy", "third hunk after clicking its ruler tick"
            )
            styles_third = [
                tui.cell_style(x - 1, y - 1) for x, y in markers
            ]
            assert styles_third[2] == active_style, (
                "the clicked hunk's ruler tick takes the current-hunk accent chip: "
                f"{styles_third!r}"
            )
            assert (
                styles_third[0][1] == normal_bg
                and styles_third[1][1] == normal_bg
            ), (
                "previous hunk ticks return to their normal ruler colours: "
                f"{styles_third!r}"
            )

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()

        # A narrow 80-column terminal keeps both Alt hunk-jump hints
        # (Alt+Down next / Alt+Up prev) while the lower-priority overwrite
        # hint yields its room.
        tui_narrow = vt.RealCroftPty(croft_bin, ws, f, cols=80, rows=30)
        try:
            # At 80 columns the status bar elides the NORMAL mode label, so
            # wait for the opened file body instead.
            tui_narrow.wait_ready("line 00")
            tui_narrow.send(CTRL_SHIFT_P, settle=0.35)
            tui_narrow.wait_contains("Type a command")
            tui_narrow.send("git open changes", settle=0.35)
            tui_narrow.wait_contains("Git: Open Changes")
            tui_narrow.send(b"\r", settle=0.8)
            wait_for(
                tui_narrow,
                lambda s: "new twenty" in s and has_footer(s, ": 1/3"),
                "the narrow diff opens on hunk 1 (: 1/3)",
            )
            tui_narrow.pump(0.15)
            scr = tui_narrow.screen_text()
            footer = next(
                line for line in screen_rows(tui_narrow) if "of 90" in line
            )
            assert "Alt + \u2193" in footer and "Alt + \u2191" in footer, (
                f"80-col footer must keep both Alt jump keycaps:\n{footer}"
            )
            assert "next" in footer and "prev" in footer, (
                f"80-col footer must keep both jump directions:\n{footer}"
            )
            assert "F7" not in footer and "Shift + F7" not in footer, (
                f"retired F7/Shift+F7 must be gone from the footer:\n{footer}"
            )
            assert "Ctrl+Alt" not in footer, (
                f"retired Ctrl+Alt hints must be gone from the footer:\n{footer}"
            )
            assert (
                "Alt + \u2192" not in footer
                and "left\u2192right" not in footer
                and "left over right" not in footer
                and "left over right" not in scr
            ), f"the overwrite hint must yield at 80 cols:\n{footer}"
            assert has_footer(footer, ": 1/3"), f"80-col footer counter: {footer}"
            rc = tui_narrow.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui_narrow.close()
    print("  ok")


def run_seam_left_arrow_overwrites_left_hunk(croft_bin: str) -> None:
    print(
        "[6/7] Two-file diff seam ← button copies the clicked right hunk "
        "onto the left file..."
    )
    with tempfile.TemporaryDirectory(prefix="croft-diff-leftarrow-") as ws_str:
        ws = Path(ws_str)
        left = ws / "left.txt"
        right = ws / "right.txt"
        left_lines = [f"L{i:02d}" for i in range(30)]
        right_lines = list(left_lines)
        right_lines[1] = "R01"
        right_lines[20] = "R20"
        left.write_text("\n".join(left_lines) + "\n")
        right.write_text("\n".join(right_lines) + "\n")

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=left,
            config={"vim_mode": False},
            cols=160,
            rows=40,
        )
        try:
            wait_for(
                tui,
                lambda s: "left.txt" in s and "L00" in s,
                "non-Vim editor with left.txt open",
                timeout=8.0,
            )
            tui.pump(0.25)
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("s", settle=0.40)
            wait_for(
                tui,
                lambda s: "Selected left.txt for compare" in s,
                "Cmd+K S selects left.txt for compare",
            )
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("right", settle=0.35)
            wait_for(tui, lambda s: "right.txt" in s, "Go to File finds right.txt")
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "R01" in s and "left.txt" in s,
                "right.txt opens in its own tab",
            )
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("c", settle=0.50)
            wait_for(
                tui,
                lambda s: "left.txt" in s
                and "right.txt" in s
                and "R01" in s
                and "R20" in s
                and has_footer(s, ": 1/2"),
                "two-file diff left.txt ↔ right.txt with footer : 1/2",
            )

            # Turn Vim on: the footer advertises the overwrite chords, and the
            # writable left side still paints its seam ← button on each hunk.
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("toggle vim", settle=0.35)
            tui.wait_contains("Toggle Vim Mode")
            tui.send(b"\r", settle=0.60)
            wait_for(
                tui,
                lambda s: "NORMAL" in s and "Alt + \u2190" in s,
                "Vim two-file diff with the left-overwrite hint",
            )

            def left_button_for(right_text: str, what: str) -> tuple[int, int]:
                rows = screen_rows(tui)
                y = next(
                    (i for i, line in enumerate(rows) if right_text in line),
                    None,
                )
                assert y is not None, (
                    f"{what}: {right_text!r} not on screen:\n" + "\n".join(rows)
                )
                x = rows[y].find("\u2190")
                assert x != -1, (
                    f"{what}: no ← button on the {right_text!r} hunk row:\n"
                    + "\n".join(rows)
                )
                return x + 1, y + 1

            # Click the lower hunk's ← button: only that hunk's left side is
            # overwritten from the right, immediately.
            col, row = left_button_for("R20", "hunk R20")
            hover_cell(tui, col, row)
            wait_for(
                tui,
                lambda s: "Right over left (Alt+Left)" in s,
                "← hover names the right-over-left action",
            )
            tui.send(
                f"\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m",
                settle=0.40,
            )
            expected_left = (
                "\n".join(
                    right_lines[i] if i == 20 else left_lines[i] for i in range(30)
                )
                + "\n"
            )
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline and left.read_text() != expected_left:
                tui.pump(0.05)
            assert left.read_text() == expected_left, (
                "clicking ← overwrote only the clicked hunk's left side:\n"
                f"{left.read_text()!r} != {expected_left!r}"
            )
            assert right.read_text() == "\n".join(right_lines) + "\n", (
                "the right file stays untouched by the ← button"
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1") and "L20" not in s,
                "the clicked hunk disappears and the footer refreshes to : 1/1",
            )

            # The remaining hunk keeps its ← button; clicking it copies the
            # last right hunk onto the left file and empties the diff.
            col2, row2 = left_button_for("R01", "remaining hunk R01")
            hover_cell(tui, col2, row2)
            wait_for(
                tui,
                lambda s: "Right over left (Alt+Left)" in s,
                "remaining ← hover names the action",
            )
            tui.send(
                f"\x1b[<0;{col2};{row2}M\x1b[<0;{col2};{row2}m",
                settle=0.40,
            )
            expected_equal = "\n".join(right_lines) + "\n"
            deadline = time.monotonic() + 5.0
            while (
                time.monotonic() < deadline
                and (left.read_text() != expected_equal or right.read_text() != expected_equal)
            ):
                tui.pump(0.05)
            assert left.read_text() == right.read_text(), (
                "the second ← click leaves both files equal"
            )
            assert left.read_text() == expected_equal
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "the emptied diff refreshes to : 0/0",
            )
            rows = screen_rows(tui)
            header_y = next(
                i
                for i, line in enumerate(rows)
                if "left.txt" in line and "\u2194" in line
            )
            footer_y = next(
                i for i in range(header_y + 1, len(rows)) if "of 30" in rows[i]
            )
            assert not any(
                "\u2190" in line for line in rows[header_y + 1 : footer_y]
            ), "no ← buttons remain once the diff has no hunks"

            # The seam ← clicks are in the diff hunk-edit history: the header's
            # ↶ / ↷ buttons undo and redo them, and `u` undoes the other click.
            undo_col, undo_row = cell_of(tui, "\u21b6")
            redo_col, redo_row = cell_of(tui, "\u21b7")
            hover_cell(tui, undo_col, undo_row)
            wait_for(
                tui,
                lambda s: "Undo hunk edit (u)" in s,
                "↶ hover names Undo hunk edit (u) after a seam ← click",
            )
            hover_cell(tui, redo_col, redo_row)
            wait_for(
                tui,
                lambda s: "Redo hunk edit (Ctrl+U)" in s,
                "↷ hover names Redo hunk edit (Ctrl+U) after a seam ← click",
            )
            tui.send(
                f"\x1b[<0;{undo_col};{undo_row}M\x1b[<0;{undo_col};{undo_row}m",
                settle=0.40,
            )
            one_undone = (
                "\n".join(
                    right_lines[i] if i == 20 else left_lines[i] for i in range(30)
                )
                + "\n"
            )
            wait_file_until(
                tui,
                left,
                lambda s: s == one_undone,
                "clicking ↶ undoes the last seam ← overwrite",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1"),
                "undoing one seam ← click leaves one hunk",
            )
            undo_col, undo_row = cell_of(tui, "\u21b6")
            redo_col, redo_row = cell_of(tui, "\u21b7")
            tui.send(
                f"\x1b[<0;{redo_col};{redo_row}M\x1b[<0;{redo_col};{redo_row}m",
                settle=0.40,
            )
            wait_file_until(
                tui,
                left,
                lambda s: s == expected_equal,
                "clicking ↷ redoes the last seam ← overwrite",
            )
            wait_for(
                tui,
                lambda s: has_footer(s, ": 0/0"),
                "redo returns the emptied diff to : 0/0",
            )
            undo_col, undo_row = cell_of(tui, "\u21b6")
            tui.send(
                f"\x1b[<0;{undo_col};{undo_row}M\x1b[<0;{undo_col};{undo_row}m",
                settle=0.40,
            )
            wait_file_until(
                tui,
                left,
                lambda s: s == one_undone,
                "clicking ↶ again undoes the same overwrite",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/1"),
                "second undo leaves one hunk",
            )
            tui.send(KEY_U, settle=0.55)
            wait_file_until(
                tui,
                left,
                lambda s: s == "\n".join(left_lines) + "\n",
                "u undoes the first seam ← overwrite",
            )
            wait_for(
                tui,
                lambda s: (diff_position(tui) or "").endswith("/2")
                and "L20" in s
                and "R01" in s,
                "u restores both seam hunks and their ← buttons",
            )
            rows = screen_rows(tui)
            header_y = next(
                i for i, line in enumerate(rows) if "left.txt" in line and "\u2194" in line
            )
            footer_y = next(
                i for i in range(header_y + 1, len(rows)) if "of 30" in rows[i]
            )
            assert any(
                "\u2190" in line for line in rows[header_y + 1 : footer_y]
            ), "restoring the hunks brings the seam ← buttons back"

            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  ok")


def run_diff_seam_drag_resizes_columns(croft_bin: str) -> None:
    print(
        "[7/7] Dragging the diff centre seam resizes both columns, keeps hunk "
        "buttons aligned and clamps both edges..."
    )
    with tempfile.TemporaryDirectory(prefix="croft-diff-seamdrag-") as ws_str:
        ws = Path(ws_str)
        left = ws / "left.txt"
        right = ws / "right.txt"
        left_lines = [f"L{i:02d}" for i in range(30)]
        right_lines = list(left_lines)
        right_lines[1] = "R01"
        right_lines[20] = "R20"
        left.write_text("\n".join(left_lines) + "\n")
        right.write_text("\n".join(right_lines) + "\n")

        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=left,
            config={"vim_mode": False},
            cols=160,
            rows=40,
        )
        try:
            wait_for(
                tui,
                lambda s: "left.txt" in s and "L00" in s,
                "non-Vim editor with left.txt open",
                timeout=8.0,
            )
            tui.pump(0.25)
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("s", settle=0.40)
            wait_for(
                tui,
                lambda s: "Selected left.txt for compare" in s,
                "Cmd+K S selects left.txt for compare",
            )
            tui.send(vt.ctrl("p"), settle=0.35)
            tui.wait_contains("Search files by name")
            tui.send("right", settle=0.35)
            wait_for(tui, lambda s: "right.txt" in s, "Go to File finds right.txt")
            tui.send(b"\r", settle=0.70)
            wait_for(
                tui,
                lambda s: "R01" in s and "left.txt" in s,
                "right.txt opens in its own tab",
            )
            tui.send(vt.ctrl("k"), settle=0.05)
            tui.send("c", settle=0.50)
            wait_for(
                tui,
                lambda s: "left.txt" in s
                and "right.txt" in s
                and "R01" in s
                and "R20" in s
                and has_footer(s, ": 1/2"),
                "two-file diff left.txt ↔ right.txt with footer : 1/2",
            )

            def diff_header_seam() -> tuple[int, int]:
                """(screen y, 0-based seam x) of the diff header's ↔.

                The tab strip and the status bar also contain `↔` in the
                tab label; the header's `↶ ↷ ↑ ↓` button strip identifies
                the diff header. Once the divider is dragged under that
                wider strip the header's `↔` is clipped, so fall back to
                the remaining hunk's `←` seam button, which marks the same
                column.
                """
                rows = screen_rows(tui)
                y = next(
                    (
                        i
                        for i, line in enumerate(rows)
                        if "\u21b6" in line
                        and "\u21b7" in line
                        and "\u2191" in line
                        and "\u2193" in line
                    ),
                    None,
                )
                assert y is not None, (
                    "diff header with ↶ ↷ ↑ ↓ not on screen:\n" + "\n".join(rows)
                )
                x = rows[y].find("\u2194")
                if x == -1:
                    body = next(
                        (
                            i
                            for i, line in enumerate(rows)
                            if "R20" in line and "\u2190" in line
                        ),
                        None,
                    )
                    assert body is not None, (
                        "no header ↔ and no hunk ← seam button on screen:\n"
                        + "\n".join(rows)
                    )
                    x = rows[body].find("\u2190")
                    assert x != -1
                return y, x

            def seam_body_row(needle: str, seam_x: int) -> int:
                """Screen y of the body row containing `needle` at the seam."""
                rows = screen_rows(tui)
                y = next(
                    (i for i, line in enumerate(rows) if needle in line),
                    None,
                )
                assert y is not None, (
                    f"{needle!r} not on screen:\n" + "\n".join(rows)
                )
                assert len(rows[y]) > seam_x, (
                    f"{needle!r} row is too short for seam x={seam_x}:\n"
                    + "\n".join(rows)
                )
                assert rows[y][seam_x] not in ("\u2190", "\u2192"), (
                    f"expected the inert divider cell on the {needle!r} row:\n"
                    + "\n".join(rows)
                )
                return y

            rows = screen_rows(tui)
            header_y, seam_idx = diff_header_seam()
            body_y = seam_body_row("L05", seam_idx)
            seam_glyph = rows[body_y][seam_idx]
            assert header_y < body_y
            start_row = body_y + 1
            # The grab zone is two cells wide: the seam plus the left padding
            # cell just before it. 1-based `seam_idx` is that padding cell
            # (0-based `seam_idx - 1`); SGR `target_col` is the target seam.
            grab_col = seam_idx
            target_idx = seam_idx - 18
            target_col = target_idx + 1

            # Hovering the grab zone's padding cell names the drag, and a real
            # press → held motion → release from there moves the divider 18
            # cells left.
            hover_cell(tui, grab_col, start_row)
            wait_for(
                tui,
                lambda s: "Drag to resize" in s,
                "padding-cell seam hover names the drag",
            )
            drag_cell(tui, grab_col, target_col, start_row)
            deadline = time.monotonic() + 5.0
            moved = False
            while time.monotonic() < deadline:
                tui.pump(0.05)
                try:
                    _, sx = diff_header_seam()
                except AssertionError:
                    continue
                if sx == target_idx:
                    moved = True
                    break
            assert moved, (
                f"header ↔ did not move to 0-based column {target_idx}:\n"
                + "\n".join(screen_rows(tui))
            )

            rows = screen_rows(tui)
            r01_y = next(i for i, line in enumerate(rows) if "R01" in line)
            assert rows[r01_y].find("\u2190") == target_idx, (
                "the seam ← button follows the dragged divider:\n"
                + "\n".join(rows)
            )
            body_y = seam_body_row("L05", target_idx)
            assert rows[body_y][target_idx] == seam_glyph, (
                "the divider paints at the dragged column:\n" + "\n".join(rows)
            )
            assert seam_idx != target_idx
            # Drag-resizing only changes the layout, never the files.
            assert left.read_text() == "\n".join(left_lines) + "\n"
            assert right.read_text() == "\n".join(right_lines) + "\n"

            # Hover + click the ← button at its new column: the clicked hunk
            # is overwritten, and the refreshed diff keeps the dragged width.
            hover_cell(tui, target_idx + 1, r01_y + 1)
            wait_for(
                tui,
                lambda s: "Right over left (Alt+Left)" in s,
                "moved ← button hover names the action",
            )
            tui.send(
                f"\x1b[<0;{target_idx + 1};{r01_y + 1}M"
                f"\x1b[<0;{target_idx + 1};{r01_y + 1}m",
                settle=0.40,
            )
            expected_left = (
                "\n".join(
                    right_lines[i] if i == 1 else left_lines[i]
                    for i in range(30)
                )
                + "\n"
            )
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline and left.read_text() != expected_left:
                tui.pump(0.05)
            assert left.read_text() == expected_left, (
                "clicking the moved ← button overwrote only hunk R01:\n"
                f"{left.read_text()!r} != {expected_left!r}"
            )
            # The overwritten line stays as equal context (both sides now
            # spell R01), so the hunk counter — not the text — proves the
            # hunk is gone.
            wait_for(
                tui,
                lambda s: has_footer(s, ": 1/1") and "\u2190" in s,
                "hunk R01 disappears and footer refreshes to : 1/1",
            )
            deadline = time.monotonic() + 3.0
            kept = False
            while time.monotonic() < deadline:
                tui.pump(0.05)
                try:
                    _, sx = diff_header_seam()
                except AssertionError:
                    continue
                if sx == target_idx:
                    kept = True
                    break
            assert kept, (
                "the dragged seam width survives the diff refresh:\n"
                + "\n".join(screen_rows(tui))
            )
            rows = screen_rows(tui)
            r20_y = next(i for i, line in enumerate(rows) if "R20" in line)
            assert rows[r20_y].find("\u2190") == target_idx, (
                "the remaining hunk's ← button stays on the resized seam:\n"
                + "\n".join(rows)
            )

            # Drag to the rightmost terminal column: the seam clamps so the
            # right column still keeps its gutter and a text cell.
            body_y = seam_body_row("L05", target_idx)
            drag_cell(tui, target_idx + 1, tui.cols, body_y + 1)
            tui.pump(0.15)
            _, max_idx = diff_header_seam()
            assert max_idx > target_idx, (
                f"drag right did not move the seam past {target_idx}:\n"
                + "\n".join(screen_rows(tui))
            )
            assert tui.cols - 1 - max_idx >= 8, (
                f"right column lost its text cell at seam {max_idx} "
                f"of {tui.cols}:\n" + "\n".join(screen_rows(tui))
            )
            rows = screen_rows(tui)
            assert rows[seam_body_row("L05", max_idx)][max_idx] not in (
                "\u2190",
                "\u2192",
            )
            r20_y = next(i for i, line in enumerate(rows) if "R20" in line)
            assert rows[r20_y].find("\u2190") == max_idx, (
                "hunk ← buttons stay on the right-clamped seam:\n"
                + "\n".join(rows)
            )

            # Drag back to the leftmost terminal column: clamps at the left
            # minimum, keeping a text cell on the left as well.
            body_y = seam_body_row("L05", max_idx)
            drag_cell(tui, max_idx + 1, 1, body_y + 1)
            tui.pump(0.15)
            _, min_idx = diff_header_seam()
            assert min_idx < target_idx, (
                f"drag left did not move the seam below {target_idx}:\n"
                + "\n".join(screen_rows(tui))
            )
            assert min_idx >= 8, (
                f"left column lost its text cell at seam {min_idx}:\n"
                + "\n".join(screen_rows(tui))
            )
            rows = screen_rows(tui)
            assert rows[seam_body_row("L05", min_idx)][min_idx] not in (
                "\u2190",
                "\u2192",
            )
            r20_y = next(i for i, line in enumerate(rows) if "R20" in line)
            assert rows[r20_y].find("\u2190") == min_idx, (
                "hunk ← buttons stay on the left-clamped seam:\n"
                + "\n".join(rows)
            )
            # Neither clamping drag touched the right file (or left again).
            assert right.read_text() == "\n".join(right_lines) + "\n"
            assert left.read_text() == expected_left

            # The drag ran with Vim off; enable it so the harness's `:qa!`
            # Ex command has its owner before quitting.
            tui.send(CTRL_SHIFT_P, settle=0.35)
            tui.wait_contains("Type a command")
            tui.send("toggle vim", settle=0.35)
            tui.wait_contains("Toggle Vim Mode")
            tui.send(b"\r", settle=0.60)
            wait_for(tui, lambda s: "NORMAL" in s, "Vim enabled for the Ex quit")
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()
    print("  ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    run_navigation_search_and_readonly(croft_bin)
    run_visual_yank_side_switch_remap_and_windows(croft_bin)
    run_header_shortcuts_and_seam_revert(croft_bin)
    run_two_file_overwrite_hunks(croft_bin)
    run_hunk_navigation_centres_active_change(croft_bin)
    run_seam_left_arrow_overwrites_left_hunk(croft_bin)
    run_diff_seam_drag_resizes_columns(croft_bin)
    print("DIFF VIM REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
