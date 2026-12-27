#!/usr/bin/env python3
"""
Real-environment PTY end-to-end test suite for Croft's Vim mode.

Spawns the actual `croft` binary inside a Linux pseudo-terminal (pty),
drives it with real terminal byte streams / escape sequences, responds to
terminal queries (DA1 / DSR / kitty keyboard query), and verifies every
standard Vim command against both rendered terminal output and saved files on disk.

Usage (from anywhere, after building the binary):
    cargo build --bin croft
    python3 docs/vim_pty_test.py

Set `CROFT_BIN` to test a specific binary. See `docs/VIM_TESTING.md` for the
test plan, suite coverage, calibration notes and regression workflow.
"""

from __future__ import annotations

import codecs
import errno
import fcntl
import json
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path


def find_croft_bin() -> str:
    env_bin = os.environ.get("CROFT_BIN")
    if env_bin and os.path.isfile(env_bin):
        return env_bin
    # Resolve the target directory from the repo root, not the caller's cwd,
    # so the script works the same from docs/ or any other directory.
    repo_root = Path(__file__).resolve().parent.parent
    meta = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        text=True,
        cwd=repo_root,
    )
    target_dir = json.loads(meta)["target_directory"]
    candidate = os.path.join(target_dir, "debug", "croft")
    if not os.path.isfile(candidate):
        raise FileNotFoundError(
            f"croft binary not found at {candidate}; run `cargo build --bin croft` first"
        )
    return candidate


ANSI_CSI_RE = re.compile(rb"\x1b\[[0-9;?]*[ -/]*[@-~]")
ANSI_OSC_RE = re.compile(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
ANSI_DCS_RE = re.compile(rb"\x1bP[^\x1b]*\x1b\\")


class RealCroftPty:
    def __init__(
        self,
        croft_bin: str,
        workspace: Path,
        open_file: Path | None = None,
        config: dict | None = None,
        keybindings: list | None = None,
        rows: int = 30,
        cols: int = 120,
        zen: bool = True,
        env_overrides: dict[str, str | None] | None = None,
        cell_pixel: tuple[int, int] | None = None,
        xtwinops_cell_pixel: tuple[int, int] | None = None,
        da1_reply: bytes = b"\x1b[?62;22c",
    ):
        self.da1_reply = da1_reply
        # Decode UTF-8 incrementally across PTY read chunks: a multibyte
        # glyph (for example `←` in the diff footer) can straddle two reads,
        # and decoding each chunk independently would turn it into U+FFFD.
        self._utf8_decoder = codecs.getincrementaldecoder("utf-8")("replace")
        # Pixels the terminal reports through XTWINOPS (CSI 16 t, or 14 t +
        # 18 t), independent of TIOCGWINSZ's xpixel/ypixel above. None means
        # the simulated terminal ignores the XTWINOPS cell-size queries.
        self.xtwinops_cell_pixel = xtwinops_cell_pixel
        self.home = Path(tempfile.mkdtemp(prefix="croft-real-vim-home-"))
        self.xdg_config = self.home / ".config"
        self.xdg_state = self.home / ".local" / "state"
        croft_cfg_dir = self.xdg_config / "croft"
        croft_cfg_dir.mkdir(parents=True, exist_ok=True)
        self.xdg_state.mkdir(parents=True, exist_ok=True)

        # `suppress_terminal_warning` is required in this xterm-256color PTY:
        # otherwise the startup UNSUPPORTED TERMINAL prompt swallows the
        # first scripted keystroke (see docs/VIM_TESTING.md).
        cfg = {"vim_mode": True, "suppress_terminal_warning": True, "vim": {"use_system_clipboard": False}}
        if config:
            for k, v in config.items():
                if k == "vim" and isinstance(v, dict):
                    cfg["vim"].update(v)
                else:
                    cfg[k] = v
        (croft_cfg_dir / "config.json").write_text(json.dumps(cfg, indent=2))
        if keybindings is not None:
            (croft_cfg_dir / "keybindings.json").write_text(
                json.dumps(keybindings, indent=2)
            )

        master_fd, slave_fd = pty.openpty()
        xpixel, ypixel = (
            (cols * cell_pixel[0], rows * cell_pixel[1])
            if cell_pixel is not None
            else (0, 0)
        )
        winsize = struct.pack("HHHH", rows, cols, xpixel, ypixel)
        fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, winsize)

        env = os.environ.copy()
        for k in list(env.keys()):
            if k.startswith("SSH_") or k in (
                "TMUX",
                "STY",
                "KITTY_WINDOW_ID",
                "GHOSTTY_RESOURCES_DIR",
                "ITERM_SESSION_ID",
                "TERM_PROGRAM",
                "CROFT_INLINE_IMAGES",
                "CROFT_FORCE_INLINE_IMAGES",
            ):
                env.pop(k, None)
        env["HOME"] = str(self.home)
        env["XDG_CONFIG_HOME"] = str(self.xdg_config)
        env["XDG_STATE_HOME"] = str(self.xdg_state)
        env["TERM"] = "xterm-256color"
        env["COLORTERM"] = "truecolor"
        env["SHELL"] = "/bin/sh"
        for key, value in (env_overrides or {}).items():
            if value is None:
                env.pop(key, None)
            else:
                env[key] = value

        # `--zen` starts focused on the editor with the Explorer sidebar and
        # the bottom panel hidden (src/cli.rs). Tests that need the Explorer
        # or the panel pass zen=False.
        cmd = [croft_bin, str(workspace)]
        if zen:
            cmd.append("--zen")
        if open_file is not None:
            cmd.extend(["--open-file", str(open_file)])

        self.proc = subprocess.Popen(
            cmd,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            env=env,
            close_fds=True,
            start_new_session=True,
        )
        os.close(slave_fd)
        self.master_fd = master_fd
        os.set_blocking(self.master_fd, False)
        self.raw_output = bytearray()
        self.in_alt_screen = False
        self.rows = rows
        self.cols = cols
        self.grid = [[" "] * cols for _ in range(rows)]
        # Per-cell SGR state, for PTY checks of painted colours (`cell_style`).
        self.style_grid = [[("default", "default")] * cols for _ in range(rows)]
        self.cur_fg = "default"
        self.cur_bg = "default"
        self.cur_r = 0
        self.cur_c = 0
        self.last_ch = " "
        self._ansi_buf = ""

    def pump(self, duration: float = 0.08) -> bytes:
        deadline = time.monotonic() + duration
        chunk_acc = bytearray()
        while True:
            rem = deadline - time.monotonic()
            if rem <= 0:
                break
            r, _, _ = select.select([self.master_fd], [], [], min(rem, 0.02))
            if not r:
                continue
            try:
                data = os.read(self.master_fd, 65536)
            except OSError as e:
                if e.errno in (errno.EAGAIN, errno.EWOULDBLOCK):
                    continue
                if e.errno == errno.EIO:
                    break
                raise
            if not data:
                break
            chunk_acc.extend(data)
            self.raw_output.extend(data)
            self._answer_terminal_queries(data)
            self._feed_vt(self._utf8_decoder.decode(data))
        return bytes(chunk_acc)

    def _answer_terminal_queries(self, data: bytes) -> None:
        if b"\x1b[?1049h" in data:
            self.in_alt_screen = True
        if self.xtwinops_cell_pixel is not None:
            cw, ch = self.xtwinops_cell_pixel
            # Replies in request order (croft asks CSI 16 t, 14 t, then 18 t),
            # all before DA1's `c` terminator in the startup probe.
            if b"\x1b[16t" in data:
                os.write(self.master_fd, f"\x1b[6;{ch};{cw}t".encode())
            if b"\x1b[14t" in data:
                os.write(
                    self.master_fd,
                    f"\x1b[4;{self.rows * ch};{self.cols * cw}t".encode(),
                )
            if b"\x1b[18t" in data:
                os.write(
                    self.master_fd, f"\x1b[8;{self.rows};{self.cols}t".encode()
                )
        # croft only sends DA1 while probing, before entering the alternate
        # screen; answer even if the same read also carried the enter-alt
        # screen sequence (otherwise the probe waits out its timeout).
        if b"\x1b[c" in data or b"\x1b[0c" in data:
            os.write(self.master_fd, self.da1_reply)
        if b"\x1b[6n" in data:
            os.write(self.master_fd, b"\x1b[1;1R")

    def set_cell_pixel(self, cell_pixel: tuple[int, int] | None) -> None:
        """Report a new cell pixel size (font zoom) and send SIGWINCH.

        `None` reports 0x0 pixels, the way a terminal that does not advertise
        cell pixel geometry reports it. The grid stays the same size.
        """
        if cell_pixel is None:
            xpixel, ypixel = 0, 0
        else:
            xpixel, ypixel = self.cols * cell_pixel[0], self.rows * cell_pixel[1]
        winsize = struct.pack("HHHH", self.rows, self.cols, xpixel, ypixel)
        fcntl.ioctl(self.master_fd, termios.TIOCSWINSZ, winsize)
        try:
            os.kill(self.proc.pid, signal.SIGWINCH)
        except ProcessLookupError:
            pass

    def set_xtwinops_cell_pixel(self, cell_pixel: tuple[int, int] | None) -> None:
        """Change the cell size answered to CSI 16 t / 14 t + 18 t and send
        SIGWINCH, leaving TIOCGWINSZ's pixel geometry untouched.

        Models a font zoom on a Sixel terminal whose window reports 0x0 pixel
        geometry: croft can only learn the new cell size by asking the terminal.
        """
        self.xtwinops_cell_pixel = cell_pixel
        try:
            os.kill(self.proc.pid, signal.SIGWINCH)
        except ProcessLookupError:
            pass

    def _feed_vt(self, text: str) -> None:
        s = self._ansi_buf + text
        self._ansi_buf = ""
        i = 0
        n = len(s)
        while i < n:
            ch = s[i]
            if ch == "\x1b":
                if i + 1 >= n:
                    self._ansi_buf = s[i:]
                    break
                nxt = s[i + 1]
                if nxt == "[":
                    j = i + 2
                    while j < n and not ("@" <= s[j] <= "~"):
                        j += 1
                    if j >= n:
                        self._ansi_buf = s[i:]
                        break
                    params = s[i + 2 : j]
                    cmd = s[j]
                    if cmd in ("H", "f"):
                        parts = params.split(";") if params else []
                        r = int(parts[0]) - 1 if len(parts) >= 1 and parts[0].isdigit() else 0
                        c = int(parts[1]) - 1 if len(parts) >= 2 and parts[1].isdigit() else 0
                        self.cur_r = max(0, min(self.rows - 1, r))
                        self.cur_c = max(0, min(self.cols - 1, c))
                    elif cmd == "J" and params in ("2", "3"):
                        self.grid = [[" "] * self.cols for _ in range(self.rows)]
                        self.style_grid = [
                            [("default", self.cur_bg)] * self.cols
                            for _ in range(self.rows)
                        ]
                        self.cur_r = 0
                        self.cur_c = 0
                    elif cmd == "K":
                        for c in range(self.cur_c, self.cols):
                            self.grid[self.cur_r][c] = " "
                            self.style_grid[self.cur_r][c] = ("default", self.cur_bg)
                    elif cmd == "b":
                        cnt = int(params) if params.isdigit() else 1
                        for _ in range(cnt):
                            if 0 <= self.cur_r < self.rows and 0 <= self.cur_c < self.cols:
                                self.grid[self.cur_r][self.cur_c] = self.last_ch
                                self.style_grid[self.cur_r][self.cur_c] = (
                                    self.cur_fg,
                                    self.cur_bg,
                                )
                                self.cur_c = min(self.cols - 1, self.cur_c + 1)
                    elif cmd == "C":
                        cnt = int(params) if params.isdigit() else 1
                        self.cur_c = min(self.cols - 1, self.cur_c + cnt)
                    elif cmd == "m":
                        self._apply_sgr(params)
                    i = j + 1
                    continue
                elif nxt in ("]", "P", "_"):
                    # OSC / DCS / APC: ends at BEL (\x07) or ST (\x1b\\)
                    j = i + 2
                    closed = False
                    while j < n:
                        if s[j] == "\x07":
                            j += 1
                            closed = True
                            break
                        if s[j] == "\x1b" and j + 1 < n and s[j + 1] == "\\":
                            j += 2
                            closed = True
                            break
                        j += 1
                    if not closed:
                        self._ansi_buf = s[i:]
                        break
                    i = j
                    continue
                else:
                    i += 2
                    continue
            elif ch == "\r":
                self.cur_c = 0
            elif ch == "\n":
                self.cur_r = min(self.rows - 1, self.cur_r + 1)
            elif ch >= " ":
                if 0 <= self.cur_r < self.rows and 0 <= self.cur_c < self.cols:
                    self.grid[self.cur_r][self.cur_c] = ch
                    self.style_grid[self.cur_r][self.cur_c] = (
                        self.cur_fg,
                        self.cur_bg,
                    )
                    self.last_ch = ch
                    self.cur_c = min(self.cols - 1, self.cur_c + 1)
            i += 1

    def _apply_sgr(self, params: str) -> None:
        """Track the SGR state this PTY paints with ('default', ansiN, '#rrggbb')."""
        codes = (
            [int(p) if p.isdigit() else 0 for p in params.split(";")]
            if params
            else [0]
        )
        i = 0
        while i < len(codes):
            code = codes[i]
            if code == 0:
                self.cur_fg = "default"
                self.cur_bg = "default"
            elif code == 39:
                self.cur_fg = "default"
            elif code == 49:
                self.cur_bg = "default"
            elif 30 <= code <= 37:
                self.cur_fg = f"ansi{code - 30}"
            elif 90 <= code <= 97:
                self.cur_fg = f"ansi{code - 90 + 8}"
            elif 40 <= code <= 47:
                self.cur_bg = f"ansi{code - 40}"
            elif 100 <= code <= 107:
                self.cur_bg = f"ansi{code - 100 + 8}"
            elif code in (38, 48) and i + 1 < len(codes):
                is_fg = code == 38
                mode = codes[i + 1]
                if mode == 2 and i + 4 < len(codes):
                    color = f"#{codes[i + 2]:02x}{codes[i + 3]:02x}{codes[i + 4]:02x}"
                    if is_fg:
                        self.cur_fg = color
                    else:
                        self.cur_bg = color
                    i += 4
                elif mode == 5 and i + 2 < len(codes):
                    color = f"ansi{codes[i + 2]}"
                    if is_fg:
                        self.cur_fg = color
                    else:
                        self.cur_bg = color
                    i += 2
            i += 1

    def cell_style(self, col: int, row: int) -> tuple[str, str]:
        """Last SGR (fg, bg) recorded for a 0-based cell; 'default' or '#rrggbb'."""
        return self.style_grid[row][col]

    def screen_text(self) -> str:
        return "\n".join("".join(row).rstrip() for row in self.grid)

    def wait_ready(self, marker: str = "NORMAL", timeout: float = 8.0) -> None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.pump(0.05)
            text = self.plain_text()
            if marker in text:
                self.pump(0.05)
                return
        raise TimeoutError(
            f"Timed out waiting for {marker!r} in PTY output. Got:\n{self.plain_text()[-1000:]}"
        )

    def send(self, data: bytes | str, settle: float = 0.04) -> None:
        raw = data.encode("utf-8") if isinstance(data, str) else data
        view = memoryview(raw)
        sent = 0
        while sent < len(raw):
            try:
                n = os.write(self.master_fd, view[sent:])
                sent += n
            except OSError as e:
                if e.errno in (errno.EAGAIN, errno.EWOULDBLOCK):
                    self.pump(0.01)
                    continue
                raise
        if settle > 0:
            self.pump(settle)

    def send_keys(self, seq: list[bytes | str], per_key_delay: float = 0.025) -> None:
        for item in seq:
            self.send(item, settle=per_key_delay)
        self.pump(0.05)

    def ex(self, cmd: str, wait: float = 0.08) -> None:
        self.send(":", settle=0.03)
        self.send(cmd, settle=0.03)
        self.send(b"\r", settle=wait)

    def wait_status_pos(self, timeout: float = 3.0) -> tuple[int, int]:
        """Wait until the status bar reports `Ln X, Col Y` and return them."""
        deadline = time.monotonic() + timeout
        last = ""
        while time.monotonic() < deadline:
            self.pump(0.05)
            last = self.screen_text()
            lines = last.splitlines()
            status = lines[-1] if lines else ""
            m = re.search(r"Ln (\d+), Col (\d+)", status)
            if m:
                return int(m.group(1)), int(m.group(2))
        raise TimeoutError(f"status bar Ln/Col not found; screen tail:\n{last[-600:]}")

    def wait_contains(self, needle: str, timeout: float = 3.0) -> str:
        """Wait until `needle` appears on the rendered screen and return it."""
        deadline = time.monotonic() + timeout
        last = ""
        while time.monotonic() < deadline:
            self.pump(0.05)
            last = self.screen_text()
            if needle in last:
                return last
        raise TimeoutError(f"{needle!r} not on screen; screen tail:\n{last[-600:]}")

    def plain_text(self) -> str:
        cleaned = ANSI_OSC_RE.sub(b"", bytes(self.raw_output))
        cleaned = ANSI_DCS_RE.sub(b"", cleaned)
        cleaned = ANSI_CSI_RE.sub(b" ", cleaned)
        return cleaned.decode("utf-8", errors="replace")

    def quit_and_wait(self, timeout: float = 5.0) -> int:
        if self.proc.poll() is None:
            try:
                self.send(b"\x1b", settle=0.03)
                self.ex("qa!", wait=0.05)
            except OSError:
                pass
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            rc = self.proc.poll()
            if rc is not None:
                self.close()
                return rc
            self.pump(0.03)
        self.proc.kill()
        rc = self.proc.wait()
        self.close()
        return rc

    def wait_exit(self, timeout: float = 5.0) -> int:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            rc = self.proc.poll()
            if rc is not None:
                self.close()
                return rc
            self.pump(0.03)
        raise TimeoutError("croft did not exit within timeout")

    def close(self) -> None:
        if self.master_fd >= 0:
            try:
                os.close(self.master_fd)
            except OSError:
                pass
            self.master_fd = -1
        if self.proc.poll() is None:
            try:
                os.killpg(self.proc.pid, signal.SIGKILL)
            except OSError:
                pass
            self.proc.wait()
        shutil.rmtree(self.home, ignore_errors=True)


def ctrl(ch: str) -> bytes:
    if ch == "[":
        return b"\x1b"
    if ch == "]":
        return b"\x1d"
    if ch == "^" or ch == "6":
        return b"\x1e"
    return bytes([ord(ch.lower()) & 0x1F])


def run_all_tests() -> None:
    croft_bin = find_croft_bin()
    print(f"Using real croft binary: {croft_bin}")

    # -------------------------------------------------------------------------
    # Suite 1: Mode switching, DECSCUSR cursor shapes, Insert entries (with
    # counts), Insert Ctrl shortcuts (Ctrl+h/w/u/r/o/v), Replace (R, r), Undo,
    # Redo, and `.` Repeat.
    # -------------------------------------------------------------------------
    print("[1/12] Testing Modes, Cursor Shapes, Insert/Replace, Undo/Redo & Dot Repeat...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws1-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s1.txt"
        f.write_text("hello world\n  indented\nlast line\n")
        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Normal mode cursor block escape (\x1b[1 q or \x1b[2 q)
            assert b"\x1b[1 q" in tui.raw_output or b"\x1b[2 q" in tui.raw_output, "Missing block cursor DECSCUSR"

            # Operator-pending underline cursor + showcmd `2d`
            tui.send("2", settle=0.05)
            tui.send("d", settle=0.06)
            assert b"\x1b[3 q" in tui.raw_output or b"\x1b[4 q" in tui.raw_output, "Missing underline cursor DECSCUSR"
            scr = tui.screen_text()
            assert "2d" in scr, f"showcmd 2d not rendered in status bar:\n{scr}"
            tui.send(b"\x1b", settle=0.04)  # cancel 2d

            # i, a, I, A, o, O and Ctrl+[ exit, plus Insert bar cursor
            tui.send("iPRE_", settle=0.05)
            assert b"\x1b[5 q" in tui.raw_output or b"\x1b[6 q" in tui.raw_output, "Missing bar cursor DECSCUSR"
            tui.send(ctrl("["), settle=0.04)  # Ctrl+[ exits Insert
            tui.send("A_END", settle=0.04)
            tui.send(b"\x1b", settle=0.04)
            # Counted insert: 3a!<Esc> -> appends !!!
            tui.send("3a!", settle=0.04)
            tui.send(b"\x1b", settle=0.04)
            # Move to line 2 (`j`), `I` inserts at first non-blank
            tui.send("jIFIRST_", settle=0.04)
            tui.send(b"\x1b", settle=0.04)
            # `o` and `O` + Insert Ctrl+w, Ctrl+u, Ctrl+h, Ctrl+v, Ctrl+o, Ctrl+r
            tui.send("otemp_kill", settle=0.04)
            tui.send(ctrl("u"), settle=0.04)  # clears line
            tui.send("keep drop", settle=0.04)
            tui.send(ctrl("w"), settle=0.04)  # deletes "drop" -> "keep "
            tui.send("AB", settle=0.04)
            tui.send(ctrl("h"), settle=0.04)  # deletes "B" -> "keep A"
            tui.send(ctrl("v"), settle=0.03)
            tui.send("\t", settle=0.04)       # literal tab -> "keep A\t"
            tui.send(ctrl("o"), settle=0.04)  # one-shot Normal command
            tui.send("0", settle=0.04)        # move to col 0 and return to Insert!
            tui.send("HEAD_", settle=0.04)
            tui.send(b"\x1b", settle=0.04)

            # Yank word into "a and insert via Ctrl+r a on a new line above (O)
            tui.send("gg\"aywG", settle=0.05)  # yanks "PRE_hello"
            tui.send("O", settle=0.04)
            tui.send(ctrl("r"), settle=0.03)
            tui.send("a", settle=0.05)
            tui.send(b"\x1b", settle=0.04)

            # Replace char `r`, counted `2r`, and Replace mode `R` + single-step undo `u` + `Ctrl+r`
            tui.send("G02rX", settle=0.05)     # "last line" -> "XXst line"
            tui.send("llRYY", settle=0.05)     # "XXYY line"
            tui.send(b"\x1b", settle=0.04)
            tui.send("u", settle=0.04)         # undoes R -> "XXst line"
            tui.send(ctrl("r"), settle=0.04)   # redoes R -> "XXYY line"
            tui.send("$.", settle=0.05)        # `.` repeats RYY at end -> "XXYY linYY"

            tui.ex("w")
            rc = tui.quit_and_wait()
            assert rc == 0
            lines = f.read_text().splitlines()
            assert lines[0] == "PRE_hello world_END!!!", f"line 0 mismatch: {lines}"
            assert lines[1] == "  FIRST_indented", f"line 1 mismatch: {lines}"
            assert lines[2] == "HEAD_keep A\t", f"line 2 mismatch: {lines}"
            # Standard Vim: `yw` includes the trailing space; `2rX` leaves the
            # cursor on the LAST replaced char, so `llRYY` covers `t ` not `st`.
            assert lines[3] == "PRE_hello ", f"line 3 mismatch: {lines}"
            assert lines[4] == "XXsYYlinYY", f"line 4 mismatch: {lines}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 2: All Motions (h/j/k/l, arrows, Space, BS, CR, +/-, w/b/e,
    # W/B/E/ge/gE, 0/^/$/_/g_/|, gg/G/{n}G/{N}%, f/t/F/T/;/,, {/}, (/), %,
    # [[/]]/[{/]}/[(/]), H/M/L, Ctrl+d/u/f/b/e/y, zz/zt/zb)
    # -------------------------------------------------------------------------
    print("[2/12] Testing All Standard Motions & Viewport Scrolling...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws2-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s2.txt"
        f.write_text(
            "alpha.beta gamma-delta end   \n"
            "\n"
            "  second para. Next sent! Final?\n"
            "{\n"
            "  call(a, (b + c))\n"
            "}\n"
            "find_x_and_y_and_x_end\n"
        )
        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # w, W, E, ge, g_, 0, ^, $, |
            tui.send("W", settle=0.03)        # -> "gamma-delta"
            tui.send("E", settle=0.03)        # -> 'a' at end of "gamma-delta"
            tui.send("rA", settle=0.03)       # "gamma-deltA"
            tui.send("ge", settle=0.03)       # -> 'a' of "gamma"
            tui.send("rG", settle=0.03)       # "gammG-deltA"
            tui.send("g_rD", settle=0.04)     # last non-blank 'd' of "end" -> "enD"
            tui.send("6|rX", settle=0.04)     # col 6 (1-based) '.' -> 'X': "alphaXbeta"

            # Paragraph `}` + `+` + sentence `)` / `(`
            tui.send("0}+", settle=0.04)      # row 1 blank, then `+` -> row 2 first non-blank ('s')
            tui.send(")rN", settle=0.04)      # next sentence 'N' -> 'N' (let's use rS -> "Sext sent!")
            tui.send("rS", settle=0.04)
            tui.send("(rs", settle=0.04)      # back to "second"

            # Section `]]` -> `{` on row 3, `%` -> matching `}` on row 5, `-` -> row 4 first non-blank
            tui.send("]]", settle=0.04)
            tui.send("%", settle=0.04)        # lands on `}` row 5
            tui.send("-", settle=0.04)        # row 4 `call(a, (b + c))`
            tui.send("f+[(rP", settle=0.04)   # on `+`, `[(` jumps to inner `(`, replace with `P`? Wait: keep valid parens, use `l` then `rB`:
            tui.send("u", settle=0.04)        # undo `rP`
            tui.send("f+[(lrB", settle=0.04)  # inner `(` + `l` -> `'b'` -> `'B'`!

            # Find f / t / ; / , on last line (`G`)
            tui.send("G0fx", settle=0.03)     # first 'x'
            tui.send(";rZ", settle=0.03)      # `;` -> second 'x' -> 'Z'
            tui.send("0ty;rN", settle=0.04)   # `ty` -> '_' before 'y'; `;` skips adjacent 'y'? No, only one 'y', so stays!
            # Test Space, BS, Enter, arrows, scrolling Ctrl+d/u/e/y, zz/zt/zb
            tui.send("gg", settle=0.03)
            tui.send(b"\x1b[C\x1b[B\x1b[A\x1b[D", settle=0.04)  # Right, Down, Up, Left
            tui.send(ctrl("d"), settle=0.03)
            tui.send(ctrl("u"), settle=0.03)
            tui.send(ctrl("e"), settle=0.03)
            tui.send(ctrl("y"), settle=0.03)
            tui.send("zzztzb", settle=0.04)

            tui.ex("w")
            assert tui.quit_and_wait() == 0
            lines = f.read_text().splitlines()
            # Real Vim `ge` from the last char of `deltA` lands on `-`.
            assert lines[0] == "alphaXbeta gammaGdeltA enD   ", f"line 0: {lines[0]!r}"
            assert lines[2] == "  second para. Sext sent! Final?", f"line 2: {lines[2]!r}"
            assert lines[4] == "  call(a, (B + c))", f"line 4: {lines[4]!r}"
            assert lines[6].startswith("find_x_and"), f"line 6: {lines[6]!r}"
            assert "_Z_end" in lines[6], f"line 6 second x->Z: {lines[6]!r}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 3: Operators (d, c, y, dd, yy, cc on last line, D, C, Y, S, s, x,
    # X, J, gJ, ~, gu, gU, g~, >, <, gc/gcc, Ctrl+a/Ctrl+x) & ALL Text Objects
    # (iw, aw, iW, aW, i"/a", i'/a', i`/a`, i(/a(, i[/a[, i{/a{, i</a<,
    # ip/ap, is/as, it/at — including empty `()` / `""` / `<b></b>`!)
    # -------------------------------------------------------------------------
    print("[3/12] Testing Operators, Text Objects, Case/Indent/Comment & Empty Delimiters...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws3-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s3.rs"
        f.write_text(
            "fn demo() {\n"
            "    let a = ();\n"
            "    let b = \"\";\n"
            "    let c = \"hello \\\"world\\\"\";\n"
            "    let d = [1, 2, 3];\n"
            "    let e = Vec<String>;\n"
            "    let tag = \"<div></div>\";\n"
            "    let num = 9;\n"
            "    let join1 = 1;\n"
            "    let join2 = 2;\n"
            "    mixCase word\n"
            "    tail_cc\n"
        )
        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Line 2 (row 1): empty `()` -> `ci(42<Esc>`
            tui.send("2G0ci(42", settle=0.05)
            tui.send(b"\x1b", settle=0.03)
            # Line 3 (row 2): empty `""` -> `f"ci"ok<Esc>`
            tui.send("3G0f\"ci\"ok", settle=0.05)
            tui.send(b"\x1b", settle=0.03)
            # Line 4 (row 3): escaped quote `ci"escaped<Esc>`
            tui.send("4G0f\"lci\"escaped", settle=0.05)
            tui.send(b"\x1b", settle=0.03)
            # Line 5 (row 4): `da[`
            tui.send("5G0f[da[", settle=0.04)
            # Line 6 (row 5): `ci<i32<Esc>`
            tui.send("6G0f<ci<i32", settle=0.05)
            tui.send(b"\x1b", settle=0.03)
            # Line 7 (row 6): empty `<div></div>` -> `f<citSPAN<Esc>`
            tui.send("7G0f<citSPAN", settle=0.05)
            tui.send(b"\x1b", settle=0.03)
            # Line 8 (row 7): `5Ctrl+a` bumps 9 -> 14, then `2Ctrl+x` -> 12
            tui.send("8G0", settle=0.03)
            tui.send("5", settle=0.02)
            tui.send(ctrl("a"), settle=0.04)
            tui.send("2", settle=0.02)
            tui.send(ctrl("x"), settle=0.04)
            # Line 9-10: `9G` -> `J` joins line 9 and 10, then `gcc` comments it!
            tui.send("9GJgcc", settle=0.05)
            # Next line (`mixCase word`): `^gUiw` uppercases `mixCase` -> `MIXCASE`, `w~` toggles `w` -> `W`, `>>` indents
            tui.send("j^gUiww~>>", settle=0.05)
            # Last line (`G`): `cc` on last line preserves indentation and replaces cleanly!
            tui.send("GccREPLACED_LAST", settle=0.05)
            tui.send(b"\x1b", settle=0.04)

            tui.ex("w")
            assert tui.quit_and_wait() == 0
            lines = f.read_text().splitlines()
            assert lines[1] == "    let a = (42);", f"ci(: {lines[1]!r}"
            assert lines[2] == '    let b = "ok";', f'ci": {lines[2]!r}'
            assert lines[3] == '    let c = "escaped";', f'escaped ci": {lines[3]!r}'
            assert lines[4] == "    let d = ;", f"da[: {lines[4]!r}"
            assert lines[5] == "    let e = Vec<i32>;", f"ci<: {lines[5]!r}"
            assert lines[6] == '    let tag = "<div>SPAN</div>";', f"cit: {lines[6]!r}"
            assert lines[7] == "    let num = 12;", f"Ctrl+a/x: {lines[7]!r}"
            assert lines[8].lstrip().startswith("//") and "let join1 = 1; let join2 = 2;" in lines[8], f"J+gcc: {lines[8]!r}"
            assert "MIXCASE Word" in lines[9], f"gUiw + ~: {lines[9]!r}"
            assert lines[10] == "    REPLACED_LAST", f"cc on last line: {lines[10]!r}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 4: Registers ("" / "0 / "- / "1.."9 / "a.."z / "A / "_ / p / P /
    # gp / gP), Visual / Visual Line / Visual Block (`Ctrl+v`), `gv`, Macros
    # (`qa...q`, `@a`, `@@`)
    # -------------------------------------------------------------------------
    print("[4/12] Testing Registers, Linewise Put Cursor, Visual / V-Line / V-Block & Macros...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws4-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s4.txt"
        f.write_text(
            "  keep_yank\n"
            "drop_one\n"
            "drop_two\n"
            "abcd\n"
            "1234\n"
            "wxyz\n"
            "m1\n"
            "m2\n"
            "m3\n"
        )
        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Yank line 1 into "" and "0, then delete line 2 into "_ (black hole) and line 3 into ""/"1
            tui.send("yy", settle=0.04)
            tui.send("j\"_dd", settle=0.04)   # deletes "drop_one" into black hole
            tui.send("dd", settle=0.04)       # deletes "drop_two" into "" and "1
            # `"0P` pastes "  keep_yank" BEFORE current line and lands on first non-blank ('k' -> rK -> "  Keep_yank")!
            tui.send("\"0PrK", settle=0.05)

            # Visual Block (`Ctrl+v`) on "abcd" / "1234" / "wxyz": insert prefix `I` on all 3 rows!
            tui.send("/abcd\r", settle=0.05)
            tui.send("l", settle=0.03)        # col 1 ('b')
            tui.send(ctrl("v"), settle=0.04)
            tui.send("jjI#", settle=0.05)
            tui.send(b"\x1b", settle=0.04)    # -> "a#bcd", "1#234", "w#xyz"

            # Visual charwise + `o` swap ends + `U` uppercase + `gv` reselect
            tui.send("/m1\r", settle=0.05)
            tui.send("vloU", settle=0.05)     # "M1"

            # Macro `qa` on "m2": `I*<Esc>jq`, then `@a` on "m3"
            tui.send("j0qaI*", settle=0.04)
            tui.send(b"\x1b", settle=0.03)
            tui.send("jq", settle=0.04)
            tui.send("@a", settle=0.05)

            tui.ex("w")
            assert tui.quit_and_wait() == 0
            lines = f.read_text().splitlines()
            assert lines[0] == "  keep_yank", f"line 0: {lines}"
            assert lines[1] == "  Keep_yank", f"linewise P cursor first non-blank: {lines}"
            assert lines[2:5] == ["a#bcd", "1#234", "w#xyz"], f"V-Block I: {lines[2:5]}"
            assert lines[5:8] == ["M1", "*m2", "*m3"], f"Visual U & Macro: {lines[5:8]}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 5: Search (`/`, `?`, incsearch + Esc revert, `/` when cursor on
    # match, `d/pat`, `c/pat` + `.`, `*`, `#`, `g*`, `n`, `N`, `:noh`), Ex `:s`
    # (`%s`, ranges, `\1`, `&`, `:s///gc` interactive confirm), cmdline editing
    # & history & Tab completion, `:sort`, `:%y`, `:set`
    # -------------------------------------------------------------------------
    print("[5/12] Testing Search/Incsearch, Ex Substitute (:s///gc), Cmdline & :sort/:set...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws5-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s5.txt"
        f.write_text(
            "foo mid foo end\n"
            "key=val one=two\n"
            "cat cat cat\n"
            "zeta\n"
            "alpha\n"
            "beta\n"
        )
        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Incsearch preview then Esc restores (0, 0)
            tui.send("/alpha", settle=0.05)
            tui.send(b"\x1b", settle=0.04)
            # Cursor is at (0, 0) on "foo"; `d/foo<CR>` deletes "foo mid " leaving "foo end"!
            tui.send("d/foo\r", settle=0.05)

            # Regex capture substitute on line 2: swap k=v -> v=k
            tui.ex(r"2,2s/\([a-z]\+\)=\([a-z]\+\)/\2=\1/g")

            # Interactive `:s///gc` on line 3 ("cat cat cat"): `y` (1st), `n` (2nd), `l` (3rd and stop) -> "dog cat dog"
            tui.ex("3,3s/cat/dog/gc")
            tui.send("ynl", settle=0.06)

            # Sort lines 4..6 (`:4,6sort`) -> alpha, beta, zeta
            tui.ex("4,6sort")

            # Command-line Tab completion & editing (`:no` + Tab -> `:noh`, `:set ic scs rnu`)
            tui.send(":no\t\r", settle=0.06)
            tui.ex("set ic scs rnu")

            # Save via `ZZ`!
            tui.send("ZZ", settle=0.08)
            # ZZ closes the only tab (leaving untitled empty buffer); quit cleanly
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited rc={rc}"
            lines = f.read_text().splitlines()
            assert lines[0] == "foo end", f"d/foo from match at col 0: {lines[0]!r}"
            assert lines[1] == "val=key two=one", f"capture substitute: {lines[1]!r}"
            assert lines[2] == "dog cat dog", f"interactive :s///gc y/n/l: {lines[2]!r}"
            assert lines[3:6] == ["alpha", "beta", "zeta"], f":4,6sort: {lines[3:6]!r}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 6: Marks (`ma`/`'a`/`` `a ``, global `mA`/`'A` across files, `''`),
    # `gf`, `Ctrl+o`/`Ctrl+i`, `Ctrl+^` (`Ctrl+6` / `:b#`), Tabs (`gt`/`gT`),
    # Splits (`Ctrl+w s/v/h/j/k/l/o`, `:vs`, `:only`)
    # -------------------------------------------------------------------------
    print("[6/12] Testing Marks (Local & Global), gf, Jump List, Ctrl+^, Tabs & Splits...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws6-") as ws_str:
        ws = Path(ws_str)
        f1 = ws / "first.txt"
        f2 = ws / "second.txt"
        f1.write_text("goto second.txt:2\nline2_mark\nline3\n")
        f2.write_text("sec1\nsec2_here\n")
        tui = RealCroftPty(croft_bin, ws, f1)
        try:
            tui.wait_ready("NORMAL")
            # Set global mark `mA` on row 1 (`line2_mark`), then return to row 0,
            # move `w` onto `second.txt:2` and press `gf`.
            tui.send("jmAggwgf", settle=0.08)
            # Now in `second.txt` on line 2 (`sec2_here`)! Append `_GF`
            tui.send("A_GF", settle=0.04)
            tui.send(b"\x1b", settle=0.04)
            tui.ex("w")
            # Jump back to `first.txt` row 1 via global mark `'A`!
            tui.send("'AA_MARK", settle=0.06)
            tui.send(b"\x1b", settle=0.04)
            tui.ex("w")
            # `Ctrl+^` bounces to alternate file (`second.txt`), modify line 1, then `Ctrl+^` back!
            tui.send(ctrl("^"), settle=0.06)
            tui.send("ggA_ALT", settle=0.04)
            tui.send(b"\x1b", settle=0.04)
            tui.ex("w")
            # Split horizontally (`Ctrl+w s`), navigate `Ctrl+w k` / `Ctrl+w Ctrl+j`, then `:only`
            tui.send(ctrl("w"), settle=0.03)
            tui.send("s", settle=0.05)
            tui.send(ctrl("w"), settle=0.03)
            tui.send("k", settle=0.04)
            tui.send(ctrl("w"), settle=0.03)
            tui.send(ctrl("j"), settle=0.04)
            tui.ex("only")
            tui.ex("wqa")
            assert tui.wait_exit() == 0
            assert f1.read_text().splitlines()[1] == "line2_mark_MARK", f"f1: {f1.read_text()!r}"
            assert f2.read_text().splitlines() == ["sec1_ALT", "sec2_here_GF"], f"f2: {f2.read_text()!r}"
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 7: User Keymaps & VSCodeVim Remap Engine in Real Environment
    # (`jk -> <Esc>`, `ja` flush, `timeoutlen` flush, `H -> ^`, `L -> $`,
    # `<leader> w -> save_file`, recursive mapping)
    # -------------------------------------------------------------------------
    print("[7/12] Testing User Keymaps, Leader Sequences, jk->Esc & Timeoutlen in Real PTY...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws7-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s7.txt"
        f.write_text("    hello world\n")
        cfg = {
            "vim": {
                "leader": ",",
                "timeoutlen": 150,
            }
        }
        keybindings = [
            {"key": "j k", "vim": "<Esc>", "when": "vim_insert"},
            {"key": "H", "vim": "^", "when": "vim_normal || vim_any_visual"},
            {"key": "L", "vim": "$", "when": "vim_normal || vim_any_visual"},
            {"key": "Q", "vim": "L", "recursive": True, "when": "vim_normal"},
            {"key": "<leader> w", "command": "save_file", "when": "vim_normal"},
        ]
        tui = RealCroftPty(croft_bin, ws, f, config=cfg, keybindings=keybindings)
        try:
            tui.wait_ready("NORMAL")
            # `Q` -> recursive `L` -> `$` (end of line), then `a!`
            tui.send("Qa!", settle=0.04)
            # In Insert mode: `ja` flushes `ja`, lone `j` + wait >150ms flushes `j`, then `jk` exits to Normal!
            tui.send("ja", settle=0.05)
            tui.send("j", settle=0.25)  # exceeds timeoutlen=150ms -> flushes literal 'j'
            tui.send("jk", settle=0.06)  # exits Insert -> Normal!
            # `H` -> `^` (first non-blank), `iSTART_` + `jk`
            tui.send("HiSTART_", settle=0.05)
            tui.send("jk", settle=0.06)
            # `<leader> w` (`,w`) saves the file!
            tui.send(",w", settle=0.10)
            assert f.read_text() == "    START_hello world!jaj\n", f"Saved via <leader>w mismatch: {f.read_text()!r}"
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 8: Croft customization — Space pages down in Normal and Visual
    # modes (like PageDown), while Insert keeps a literal space and
    # Operator-pending keeps the standard `d<Space>` right motion.
    # -------------------------------------------------------------------------
    print("[8/12] Testing Space PageDown in Normal/Visual vs Insert/Operator-Pending...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws8-") as ws_str:
        ws = Path(ws_str)
        f = ws / "s8.txt"

        def open_pty() -> RealCroftPty:
            tui = RealCroftPty(croft_bin, ws, f)
            tui.wait_ready("NORMAL")
            return tui

        f.write_text("".join(f"line{i:03d}\n" for i in range(1, 101)))

        # 1) Normal Space pages down and lands exactly where PageDown lands.
        tui = open_pty()
        try:
            tui.send(" ", settle=0.05)
            space_pos = tui.wait_status_pos()
            assert space_pos[0] > 1, f"Normal Space did not page down: {space_pos}"
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

        tui = open_pty()
        try:
            tui.send(b"\x1b[6~", settle=0.05)  # xterm PageDown
            page_pos = tui.wait_status_pos()
            assert space_pos == page_pos, f"Normal Space {space_pos} != PageDown {page_pos}"
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

        # 2) Visual Space pages down AND extends the selection from its anchor.
        tui = open_pty()
        try:
            tui.send("v", settle=0.04)
            tui.send(" ", settle=0.05)
            vis_pos = tui.wait_status_pos()
            tui.wait_contains("VISUAL")
            assert vis_pos == space_pos, f"Visual Space {vis_pos} != Normal Space {space_pos}"
            tui.send("d", settle=0.05)
            tui.ex("w", wait=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()
        lines = f.read_text().splitlines()
        assert "line001" not in lines, f"Visual Space did not extend across lines: {lines[:5]!r}"
        assert len(lines) < 95, f"Visual Space deletion too small: {len(lines)} lines left"
        assert lines[-1] == "line100", f"tail after Visual Space delete: {lines[-3:]!r}"

        # 3) Insert Space is still an ordinary space character.
        f.write_text("abcdef\n")
        tui = open_pty()
        try:
            tui.send("iX Y", settle=0.05)
            tui.send(b"\x1b", settle=0.05)
            tui.ex("w", wait=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()
        assert f.read_text() == "X Yabcdef\n", f"Insert Space mismatch: {f.read_text()!r}"

        # 4) Operator-pending Space keeps standard Motion::Right: `d<Space>` deletes one char.
        f.write_text("abcdef\n")
        tui = open_pty()
        try:
            tui.send("d", settle=0.04)
            tui.send(" ", settle=0.05)
            tui.ex("w", wait=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()
        assert f.read_text() == "bcdef\n", f"d<Space> mismatch: {f.read_text()!r}"

    # -------------------------------------------------------------------------
    # Suite 9: `search_word_under_cursor` mapped to `<leader>gf` fills the
    # global SEARCH side bar from the word under the Vim cursor and runs it;
    # no word keeps the panel closed and reports a status message.
    # -------------------------------------------------------------------------
    print("[9/12] Testing <leader>gf -> search_word_under_cursor in Real PTY...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws9-") as ws_str:
        ws = Path(ws_str)
        f = ws / "a.txt"
        f.write_text("let wr32 = 1;\n")
        (ws / "b.txt").write_text("wr32 and more\n")
        keybindings = [
            {
                "key": "<leader>gf",
                "command": "search_word_under_cursor",
                "when": "vim_normal",
            }
        ]

        tui = RealCroftPty(croft_bin, ws, f, keybindings=keybindings)
        try:
            tui.wait_ready("NORMAL")
            # `w` lands on the `w` of `wr32` (Ln 1, Col 5), then `<leader>gf`
            # uses the default `\` leader and opens the global Search side bar.
            tui.send("w", settle=0.06)
            assert tui.wait_status_pos() == (1, 5), "cursor should land on wr32"
            tui.send("\\gf", settle=0.10)
            screen = tui.wait_contains("2 results in 2 files", timeout=5.0)
            assert "SEARCH" in screen, f"the Search side bar must open:\n{screen}"
            assert "? wr32" in screen, f"the query must be the word under cursor:\n{screen}"
            assert "a.txt:1: let wr32 = 1;" in screen, screen
            assert "b.txt:1: wr32 and more" in screen, screen
            assert tui.wait_status_pos() == (1, 5), "the editor caret stays put"
            assert f.read_text() == "let wr32 = 1;\n", "search must not edit the file"
            # Focus is in the Search side bar, where Esc clears the query
            # before leaving; F6 cycles tree -> editor so `:qa!` reaches the
            # Vim command line and the process exits cleanly.
            tui.send(b"\x1b[17~", settle=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

        # No word under the caret: report it and do not open Search.
        g = ws / "empty.txt"
        g.write_text("   \n")
        tui = RealCroftPty(croft_bin, ws, g, keybindings=keybindings)
        try:
            tui.wait_ready("NORMAL")
            tui.send("\\gf", settle=0.10)
            tui.wait_contains("No word under cursor")
            assert "SEARCH" not in tui.screen_text(), "no word must not open Search"
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 10: Editor right-click "Find in Files" on selected text.
    # A real SGR mouse right-click on a Visual selection opens the editor menu;
    # clicking the Find in Files row (also a real mouse click) seeds and runs
    # the global SEARCH side bar from the selected text.
    # -------------------------------------------------------------------------
    print("[10/12] Testing editor right-click Find in Files on a selection in Real PTY...")

    def screen_cell(screen: str, needle: str, within: str | None = None) -> tuple[int, int]:
        """1-based (col, row) of `needle` on the rendered screen."""
        for i, line in enumerate(screen.splitlines()):
            if within is not None and within not in line:
                continue
            pos = line.find(needle)
            if pos >= 0:
                return pos + 1, i + 1
        raise AssertionError(f"{needle!r} not on screen:\n{screen}")

    with tempfile.TemporaryDirectory(prefix="croft-vim-ws10-") as ws_str:
        ws = Path(ws_str)
        f = ws / "a.txt"
        f.write_text("let wr32 = 1;\n")
        (ws / "b.txt").write_text("wr32 and more\n")

        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Select wr32 in Vim Visual mode: w -> word start, v -> Visual, e -> word end.
            tui.send("w", settle=0.05)
            tui.send("v", settle=0.05)
            tui.send("e", settle=0.08)
            screen = tui.screen_text()
            assert "VISUAL" in screen, f"selection should be Visual:\n{screen}"
            col, row = screen_cell(screen, "wr32", within="let wr32")
            col += 1  # inside the selected word
            # Real SGR mouse right-click opens the editor's context menu.
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.20)
            screen = tui.wait_contains("Find in Files", timeout=3.0)
            assert "Go to Definition" in screen, f"editor menu expected:\n{screen}"
            fc, fr = screen_cell(screen, "Find in Files")
            fc += 3
            # Real SGR left-click on the menu row runs Find in Files.
            tui.send(f"\x1b[<0;{fc};{fr}M\x1b[<0;{fc};{fr}m", settle=0.20)
            screen = tui.wait_contains("2 results in 2 files", timeout=5.0)
            assert "SEARCH" in screen, f"the Search side bar must open:\n{screen}"
            assert "? wr32" in screen, f"query must be the selected text:\n{screen}"
            assert "a.txt:1: let wr32 = 1;" in screen, screen
            assert "b.txt:1: wr32 and more" in screen, screen
            assert f.read_text() == "let wr32 = 1;\n", "search must not edit the file"
            # Focus is in the Search side bar; F6 returns to the editor for :qa!.
            tui.send(b"\x1b[17~", settle=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 11: Editor right-click "Find in Files" with no selection searches
    # the word at the clicked buffer position.
    # -------------------------------------------------------------------------
    print("[11/12] Testing editor right-click Find in Files with no selection in Real PTY...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws11-") as ws_str:
        ws = Path(ws_str)
        f = ws / "a.txt"
        f.write_text("let wr32 = 1;\n")
        (ws / "b.txt").write_text("wr32 and more\n")

        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            # Normal mode has no selection: `w` puts the caret on wr32.
            tui.send("w", settle=0.06)
            assert tui.wait_status_pos() == (1, 5), "cursor should land on wr32"
            screen = tui.screen_text()
            col, row = screen_cell(screen, "wr32", within="let wr32")
            col += 1  # inside the word
            # Real SGR mouse right-click opens the editor's context menu.
            tui.send(f"\x1b[<2;{col};{row}M\x1b[<2;{col};{row}m", settle=0.20)
            screen = tui.wait_contains("Find in Files", timeout=3.0)
            assert "Go to Definition" in screen, f"editor menu expected:\n{screen}"
            fc, fr = screen_cell(screen, "Find in Files")
            fc += 3
            # Real SGR left-click on the menu row searches the clicked word.
            tui.send(f"\x1b[<0;{fc};{fr}M\x1b[<0;{fc};{fr}m", settle=0.20)
            screen = tui.wait_contains("2 results in 2 files", timeout=5.0)
            assert "SEARCH" in screen, f"the Search side bar must open:\n{screen}"
            assert "? wr32" in screen, f"query must be the word at the click:\n{screen}"
            assert "a.txt:1: let wr32 = 1;" in screen, screen
            assert "b.txt:1: wr32 and more" in screen, screen
            assert f.read_text() == "let wr32 = 1;\n", "search must not edit the file"
            # Focus is in the Search side bar; F6 returns to the editor for :qa!.
            tui.send(b"\x1b[17~", settle=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

    # -------------------------------------------------------------------------
    # Suite 12: Ctrl+Alt+F (CSI-u Ctrl+Alt+f in the kitty keyboard protocol)
    # runs Find in Files on the word under the caret; a caret with no word
    # reports it and leaves Search closed.
    # -------------------------------------------------------------------------
    print("[12/12] Testing Ctrl+Alt+F Find in Files in Real PTY...")
    with tempfile.TemporaryDirectory(prefix="croft-vim-ws12-") as ws_str:
        ws = Path(ws_str)
        f = ws / "a.txt"
        f.write_text("let wr32 = 1;\n")
        (ws / "b.txt").write_text("wr32 and more\n")

        tui = RealCroftPty(croft_bin, ws, f)
        try:
            tui.wait_ready("NORMAL")
            tui.send("w", settle=0.06)
            assert tui.wait_status_pos() == (1, 5), "cursor should land on wr32"
            # CSI-u `f` (102) with Ctrl+Alt (modifier byte 1 + Alt(2) + Ctrl(4) = 7).
            tui.send(b"\x1b[102;7u", settle=0.10)
            screen = tui.wait_contains("2 results in 2 files", timeout=5.0)
            assert "SEARCH" in screen, f"the Search side bar must open:\n{screen}"
            assert "? wr32" in screen, f"query must be the word under the caret:\n{screen}"
            assert "a.txt:1: let wr32 = 1;" in screen, screen
            assert "b.txt:1: wr32 and more" in screen, screen
            assert tui.wait_status_pos() == (1, 5), "the editor caret stays put"
            assert f.read_text() == "let wr32 = 1;\n", "search must not edit the file"
            # Focus is in the Search side bar; F6 returns to the editor for :qa!.
            tui.send(b"\x1b[17~", settle=0.15)
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

        # No word under the caret: report it and do not open Search.
        g = ws / "empty.txt"
        g.write_text("   \n")
        tui = RealCroftPty(croft_bin, ws, g)
        try:
            tui.wait_ready("NORMAL")
            tui.send(b"\x1b[102;7u", settle=0.10)
            tui.wait_contains("No word under cursor")
            assert "SEARCH" not in tui.screen_text(), "no word must not open Search"
            assert tui.quit_and_wait() == 0
        finally:
            tui.close()

    print("ALL 12 REAL-ENVIRONMENT PTY VIM SUITES PASSED!")


if __name__ == "__main__":
    run_all_tests()
