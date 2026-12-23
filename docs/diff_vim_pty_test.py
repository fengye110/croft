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
  * `:q` closes the read-only diff tab back to the text tab.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/diff_vim_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/VIM_TESTING.md.
"""

from __future__ import annotations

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
SHIFT_TAB = b"\x1b[Z"


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 5.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1200:]}")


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
    print("[1/2] Diff Vim navigation, search, incsearch, Ex and read-only protection...")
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
    print("[2/2] Diff Vim visual yank, registers, Tab sides, remap and Ctrl+w groups...")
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


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")
    run_navigation_search_and_readonly(croft_bin)
    run_visual_yank_side_switch_remap_and_windows(croft_bin)
    print("DIFF VIM REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
