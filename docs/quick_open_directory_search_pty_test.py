#!/usr/bin/env python3
"""Real-environment PTY test for Go to File name-only search and `+` directory search.

Spawns the actual `croft` binary inside a Linux pseudo-terminal and drives
Go to File with real key bytes:

  * by default Go to File matches only the final file name: a folder name on
    the path does not match (searching `alpha` lists `src/alpha_file.rs` but
    not `alpha/only_here.txt`, and `src` has no matches);
  * typing `+` switches to searching both file names and folders:
    `alpha+` lists `alpha/only_here.txt` too, and `src+` lists the files
    under `src/`;
  * deleting `+` switches back to file-name-only matching;
  * `+` works at the start, the end and in the middle of the query, and
    Backspace or Delete removing it returns to file-name-only matching;
  * `+` after a `:line` hint or range (`alpha:5+`, `alpha:2-8+`, `alpha:+`)
    still parses the hint and switches to folder search, and deleting the
    trailing `+` returns to file-name-only matching;
  * both boxed (Croft Black) and surfaces (default theme) cards are checked.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/quick_open_directory_search_pty_test.py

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
BACKSPACE = b"\x7f"
DELETE = b"\x1b[3~"
HOME = b"\x1b[H"
END = b"\x1b[F"
LEFT = b"\x1b[D"
BOXED_GO_TO_FILE = (
    "Go to File \u2014 Esc to close, \u2191/\u2193 or Ctrl+J/K to navigate, Enter to open"
)


def wait_for(tui: vt.RealCroftPty, pred, what: str, timeout: float = 4.0) -> str:
    deadline = time.monotonic() + timeout
    last = ""
    while time.monotonic() < deadline:
        tui.pump(0.05)
        last = tui.screen_text()
        if pred(last):
            return last
    raise AssertionError(f"timed out waiting for {what}; screen tail:\n{last[-1000:]}")


def make_workspace(ws: Path) -> None:
    (ws / "alpha").mkdir()
    # Long enough for the `:5` / `:2-8` line hints below.
    (ws / "alpha" / "only_here.txt").write_text("only here\n" * 10)
    (ws / "src").mkdir()
    (ws / "src" / "main.rs").write_text("fn main() {}\n" * 2)
    # Only two lines: a `:5` / `:2-8` hint filters this file name match out.
    (ws / "src" / "alpha_file.rs").write_text("fn alpha_file() {}\n" * 2)
    (ws / "src" / "other_file.rs").write_text("fn other_file() {}\n" * 2)


def finish(tui: vt.RealCroftPty) -> None:
    """Quit cleanly and assert the exit code; `close()` runs in `finally`."""
    rc = tui.quit_and_wait(timeout=5.0)
    assert rc == 0, f"croft exited with {rc}"


def exercise(croft_bin: str, boxed: bool) -> None:
    label = "boxed (Croft Black)" if boxed else "surfaces (default)"
    with tempfile.TemporaryDirectory(prefix="croft-qopen-dirsearch-") as ws_str:
        ws = Path(ws_str)
        make_workspace(ws)
        config = {"theme": "black"} if boxed else None
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=ws / "src" / "main.rs",
            config=config,
        )

        def card_open(screen: str) -> bool:
            if boxed:
                return BOXED_GO_TO_FILE in screen
            # The placeholder vanishes once a query is typed; Go to File's
            # footer (`↵ open  esc close`) stays on the card either way.
            return "Search files by name" in screen or (
                "\u21b5 open" in screen and "esc close" in screen
            )

        def wait_open(what: str) -> str:
            return wait_for(tui, card_open, f"{label}: {what}")

        def matches(n: int) -> str:
            return f"{n} match" if n == 1 else f"{n} matches"

        def wait_surface_count(n: int, what: str) -> str:
            if boxed:
                return wait_for(tui, card_open, f"{label}: {what}")
            return wait_for(
                tui,
                lambda s: card_open(s) and matches(n) in s,
                f"{label}: {what}",
            )

        try:
            tui.wait_ready("NORMAL", timeout=8.0)

            # --- Default: only the final file name matches. ---
            tui.send(CTRL_P, settle=0.35)
            wait_open("Go to File opens")
            tui.send("alpha", settle=0.35)
            wait_surface_count(1, "`alpha` matches only the file name")
            screen = wait_for(
                tui,
                lambda s: (
                    "alpha_file.rs" in s
                    and "only_here.txt" not in s
                    and "other_file.rs" not in s
                ),
                f"{label}: `alpha` lists only the file name match",
            )
            assert matches(1) in screen or boxed, (
                f"{label}: expected one match:\n{screen}"
            )

            # --- Append `+`: file names and folders match. ---
            tui.send("+", settle=0.35)
            wait_surface_count(2, "`alpha+` searches folders too")
            screen = wait_for(
                tui,
                lambda s: "only_here.txt" in s and "alpha+" in s,
                f"{label}: `alpha+` lists the folder match and shows +",
            )
            assert "alpha_file.rs" in screen, (
                f"{label}: the file name match stays listed:\n{screen}"
            )
            assert "other_file.rs" not in screen, (
                f"{label}: another folder/file does not match `alpha`:\n{screen}"
            )

            # --- Delete `+`: back to file-name-only matching. ---
            tui.send(BACKSPACE, settle=0.35)
            wait_surface_count(1, "Backspace removing `+` returns to names")
            screen = wait_for(
                tui,
                lambda s: "only_here.txt" not in s and "alpha+" not in s,
                f"{label}: deleting `+` drops the folder match",
            )
            assert "alpha_file.rs" in screen, (
                f"{label}: the file name match remains:\n{screen}"
            )

            # --- `+` after a `:line` hint keeps the hint and toggles folders. ---
            # only_here.txt has 10 lines, alpha_file.rs has 2, so line 5 only
            # matches the folder-named file.
            tui.send(":5+", settle=0.45)
            wait_surface_count(1, "`alpha:5+` keeps the hint and searches folders")
            screen = wait_for(
                tui,
                lambda s: (
                    "alpha:5+" in s
                    and "only_here.txt" in s
                    and "alpha_file.rs" not in s
                ),
                f"{label}: `alpha:5+` lists only the folder match with line 5",
            )
            assert matches(1) in screen or boxed, f"{label}: expected 1 match:\n{screen}"

            # Deleting the trailing `+` switches back to file-name-only:
            # only_here.txt leaves; the short alpha_file.rs stays listed as
            # the sole file-name match (with the no-line notice).
            tui.send(BACKSPACE, settle=0.35)
            wait_for(
                tui,
                lambda s: (
                    "alpha:5" in s
                    and "alpha:5+" not in s
                    and "only_here.txt" not in s
                    and "alpha_file.rs" in s
                ),
                f"{label}: deleting `+` after `:5` returns to file-name matches",
            )
            for _ in range(2):
                tui.send(BACKSPACE, settle=0.10)

            # --- `+` after a `:line-line` range also keeps the hint. ---
            tui.send(":2-8+", settle=0.45)
            wait_surface_count(1, "`alpha:2-8+` keeps the range hint and searches folders")
            wait_for(
                tui,
                lambda s: (
                    "alpha:2-8+" in s
                    and "only_here.txt" in s
                    and "alpha_file.rs" not in s
                ),
                f"{label}: `alpha:2-8+` lists only the folder match with line 8",
            )
            tui.send(BACKSPACE, settle=0.35)
            wait_for(
                tui,
                lambda s: (
                    "alpha:2-8+" not in s
                    and "only_here.txt" not in s
                    and "alpha_file.rs" in s
                ),
                f"{label}: deleting `+` after the range hint returns to names",
            )
            for _ in range(4):
                tui.send(BACKSPACE, settle=0.10)

            # --- `+` after a partial hint (`alpha:+`) also searches folders. ---
            tui.send(":+", settle=0.40)
            wait_surface_count(2, "`alpha:+` keeps the partial hint and searches folders")
            wait_for(
                tui,
                lambda s: (
                    "alpha:+" in s
                    and "only_here.txt" in s
                    and "alpha_file.rs" in s
                ),
                f"{label}: `alpha:+` lists the folder match while the hint is partial",
            )
            for _ in range(2):
                tui.send(BACKSPACE, settle=0.10)
            wait_surface_count(1, "after deleting `+` and `:`, `alpha` matches names only")
            wait_for(
                tui,
                lambda s: (
                    "only_here.txt" not in s
                    and "alpha:+" not in s
                    and "alpha_file.rs" in s
                ),
                f"{label}: partial hint `+` deletion returns to names",
            )

            # --- A folder name alone has no matches without `+`. ---
            for _ in range(5):
                tui.send(BACKSPACE, settle=0.08)
            tui.send("src", settle=0.35)
            if boxed:
                wait_for(
                    tui,
                    lambda s: "No matches for 'src'" in s,
                    f"{label}: `src` alone matches no file name",
                )
            else:
                wait_for(
                    tui,
                    lambda s: "0 matches" in s and "No matching files" in s,
                    f"{label}: `src` alone matches no file name",
                )
            screen = tui.screen_text()
            assert "alpha_file.rs" not in screen, (
                f"{label}: folder-only search must not list `src` files:\n{screen}"
            )
            assert "other_file.rs" not in screen, (
                f"{label}: folder-only search must not list `src` files:\n{screen}"
            )

            # --- Append `+` to a folder name: lists files under that folder. ---
            tui.send("+", settle=0.35)
            wait_surface_count(3, "`src+` lists the files under src")
            screen = wait_for(
                tui,
                lambda s: (
                    "other_file.rs" in s
                    and "alpha_file.rs" in s
                    and "src+" in s
                ),
                f"{label}: `src+` lists files by their folder",
            )
            assert "only_here.txt" not in screen, (
                f"{label}: `src+` must not list files outside src:\n{screen}"
            )

            # --- Delete `+` again: the folder match disappears. ---
            tui.send(BACKSPACE, settle=0.35)
            wait_surface_count(0, "deleting `+` from `src+` returns to 0 matches")
            if boxed:
                wait_for(
                    tui,
                    lambda s: "No matches for 'src'" in s,
                    f"{label}: `src` is file-name-only again",
                )
            screen = wait_for(
                tui,
                lambda s: "other_file.rs" not in s,
                f"{label}: `other_file.rs` leaves the list after deleting `+`",
            )
            assert "src+" not in screen, f"{label}: `+` was deleted:\n{screen}"

            # --- Prefix `+`: switch to folders first, then type the query. ---
            for _ in range(3):
                tui.send(BACKSPACE, settle=0.10)
            tui.send("+", settle=0.30)
            tui.send("alpha", settle=0.35)
            wait_surface_count(2, "`+alpha` searches folders")
            screen = wait_for(
                tui,
                lambda s: "+alpha" in s and "only_here.txt" in s,
                f"{label}: `+alpha` lists the folder match",
            )
            assert "alpha_file.rs" in screen, (
                f"{label}: `+alpha` keeps the file name match:\n{screen}"
            )

            # Delete the query text first, then `+` itself: back to the
            # default mode, verified by typing `alpha` again.
            for _ in range(5):
                tui.send(BACKSPACE, settle=0.08)
            tui.send(BACKSPACE, settle=0.25)  # deletes the lone `+`
            screen = wait_for(
                tui,
                lambda s: "+alpha" not in s,
                f"{label}: deleting the `+` prefix",
            )
            tui.send("alpha", settle=0.35)
            wait_surface_count(1, "after deleting `+`, `alpha` matches names only")
            screen = wait_for(
                tui,
                lambda s: (
                    "alpha_file.rs" in s
                    and "only_here.txt" not in s
                    and (matches(1) in s or boxed)
                ),
                f"{label}: folder match is gone after deleting the `+` prefix",
            )
            assert "+alpha" not in screen, f"{label}:\n{screen}"

            # --- Insert `+` at the start (Home + typing) and delete it with Backspace. ---
            tui.send(HOME, settle=0.20)
            tui.send("+", settle=0.35)
            wait_surface_count(2, "`+alpha` inserted at the start searches folders")
            screen = wait_for(
                tui,
                lambda s: "+alpha" in s and "only_here.txt" in s,
                f"{label}: leading `+` inserted before `alpha`",
            )
            assert "alpha_file.rs" in screen, f"{label}:\n{screen}"
            tui.send(BACKSPACE, settle=0.35)
            wait_surface_count(1, "Backspace removing the leading `+` returns to names")
            screen = wait_for(
                tui,
                lambda s: (
                    "only_here.txt" not in s
                    and "+alpha" not in s
                    and (matches(1) in s or boxed)
                ),
                f"{label}: deleting the leading `+` drops the folder match",
            )
            assert "alpha" in screen, f"{label}: query is `alpha` again:\n{screen}"

            # --- Insert `+` at the start again and remove it with Delete. ---
            tui.send(HOME, settle=0.20)
            tui.send("+", settle=0.35)
            wait_surface_count(2, "leading `+` before `alpha` searches folders")
            wait_for(
                tui,
                lambda s: "+alpha" in s and "only_here.txt" in s,
                f"{label}: leading `+` again lists the folder match",
            )
            tui.send(HOME, settle=0.20)
            tui.send(DELETE, settle=0.35)
            wait_surface_count(1, "Delete removing the leading `+` returns to names")
            screen = wait_for(
                tui,
                lambda s: (
                    "only_here.txt" not in s
                    and "+alpha" not in s
                    and (matches(1) in s or boxed)
                ),
                f"{label}: Delete removing the leading `+` drops the folder match",
            )
            assert "alpha" in screen, f"{label}: query is `alpha` again:\n{screen}"

            # --- Insert `+` in the middle and remove it with Backspace. ---
            tui.send(END, settle=0.20)
            tui.send(LEFT, settle=0.10)
            tui.send(LEFT, settle=0.10)
            tui.send("+", settle=0.35)
            wait_surface_count(2, "`alp+ha` searches folders")
            screen = wait_for(
                tui,
                lambda s: "alp+ha" in s and "only_here.txt" in s,
                f"{label}: `+` typed in the middle of the query",
            )
            assert "alpha_file.rs" in screen, f"{label}:\n{screen}"
            tui.send(BACKSPACE, settle=0.35)
            wait_surface_count(1, "Backspace removing the middle `+` returns to names")
            wait_for(
                tui,
                lambda s: (
                    "only_here.txt" not in s
                    and "alp+ha" not in s
                    and (matches(1) in s or boxed)
                ),
                f"{label}: middle `+` deletion drops the folder match",
            )

            # --- A pasted leading `+` query switches to folder search too. ---
            tui.send(b"\x1b", settle=0.25)
            wait_for(
                tui,
                lambda s: not card_open(s),
                f"{label}: Esc closes Go to File before the paste check",
            )
            tui.send(CTRL_P, settle=0.35)
            wait_open("Go to File reopens for the paste check")
            tui.send(b"\x1b[200~+alpha\x1b[201~", settle=0.45)
            wait_surface_count(2, "pasted `+alpha` searches folders")
            screen = wait_for(
                tui,
                lambda s: "+alpha" in s and "only_here.txt" in s,
                f"{label}: pasted `+alpha` lists the folder match",
            )
            assert "alpha_file.rs" in screen, (
                f"{label}: pasted `+alpha` keeps the file name match:\n{screen}"
            )

            # --- Shift+`+` as Kitty CSI-u and xterm modifyOtherKeys. ---
            for encoding, label_enc in [
                (b"\x1b[43;2u", "Kitty CSI-u"),
                (b"\x1b[27;2;43~", "xterm modifyOtherKeys"),
            ]:
                tui.send(b"\x1b", settle=0.25)
                wait_for(
                    tui,
                    lambda s: not card_open(s),
                    f"{label}: Esc closes Go to File before the {label_enc} check",
                )
                tui.send(CTRL_P, settle=0.35)
                wait_open(f"Go to File reopens for the {label_enc} check")
                tui.send(encoding, settle=0.30)
                tui.send("alpha", settle=0.35)
                wait_surface_count(
                    2, f"{label_enc} Shift+`+` switches to folder search"
                )
                screen = wait_for(
                    tui,
                    lambda s: "+alpha" in s and "only_here.txt" in s,
                    f"{label}: {label_enc} Shift+`+` lists the folder match",
                )
                assert "alpha_file.rs" in screen, (
                    f"{label}: {label_enc} Shift+`+` keeps the file match:\n{screen}"
                )

            finish(tui)
        finally:
            tui.close()
    print(f"  {label}: ok")


def run() -> None:
    croft_bin = vt.find_croft_bin()
    print("Go to File name-only / `+` directory search Real PTY test...")
    exercise(croft_bin, boxed=True)
    exercise(croft_bin, boxed=False)
    print("QUICK OPEN DIRECTORY SEARCH REAL-ENVIRONMENT PTY TEST PASSED!")


if __name__ == "__main__":
    run()
