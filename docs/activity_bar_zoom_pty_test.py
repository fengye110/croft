#!/usr/bin/env python3
"""
Real-PTY regression test for the activity bar under a terminal font zoom.

Spawns the actual `croft` binary in a Linux pseudo-terminal, advertises a
reported cell-pixel geometry (OSC-1337 host), reads the baked 4x2 activity
icons from the real PTY output, then enlarges the cell size with SIGWINCH and
asserts the regression behind the reported dark gap:

  * the activity bar is 4 cells wide and the side-bar hairline sits in the
    very next cell; no blank gutter column opens between the icons and the
    vertical seam (and the seam does not move relative to the bar as the
    cell size grows);
  * the icon canvas is re-baked to the new cell size (4*cell_w x 2*cell_h)
    and its right edge stays the bar's chrome colour, so the space between
    the glyph and the seam is painted chrome rather than the dark terminal
    background;
  * the glyph ink scales with the canvas instead of staying at stale pixels.

It then covers two sixel-only terminals that report no window cell pixels
(DA1 advertises sixel, TIOCSWINSZ pixels are 0x0):

  * a terminal that ignores XTWINOPS answers gets the conservative 8x16
    fallback (32x32 for a 4x2 icon) — small enough not to spill over the
    activity bar's seam on a common 8x16 cell — and keeps its icons and
    chrome background up with no unsupported-terminal warning;
  * a terminal that answers `CSI 16 t` (and `CSI 14 t` + `CSI 18 t`) is asked
    at startup and after each SIGWINCH, so font zooms from 8x16 to 10x20 to
    12x24 and back to 6x12 re-bake the sixel icons at 32x32 -> 40x40 -> 48x48
    -> 24x24 even while TIOCSWINSZ stays 0x0.

Usage (after building the binary):
    cargo build --bin croft
    python3 docs/activity_bar_zoom_pty_test.py

Set `CROFT_BIN` to test a specific binary. See docs/LAYOUT.md.
"""

from __future__ import annotations

import base64
import re
import struct
import sys
import tempfile
import time
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import vim_pty_test as vt  # noqa: E402

# Mirrors src/app/workbench.rs: ACTIVITY_BAR_WIDTH / ACTIVITY_ICON_HEIGHT.
ACTIVITY_BAR_WIDTH = 4
ACTIVITY_ICON_HEIGHT = 2
# Mirrors Croft Loch's Surfaces::chrome (src/theme.rs) and the ANSI hex the
# PTY SGR parser records for it.
LOCH_CHROME = (0x0E, 0x10, 0x11, 0xFF)
LOCH_CHROME_HEX = "#0e1011"
ACTIVITY_ICON_COUNT = 9  # 8 view icons + settings gear (no sponsor heart)
OSC_1337_RE = re.compile(rb"\x1b\]1337;File=([^:]*):([A-Za-z0-9+/=]+)\x07")
SIXEL_DIMS_RE = re.compile(rb'\x1bP0;1;0q"1;1;(\d+);(\d+)')
GEAR_FALLBACK = "*"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


class PngImage:
    """Minimal RGBA PNG image decoded with only the standard library."""

    __slots__ = ("width", "height", "pixels")

    def __init__(self, width: int, height: int, pixels: bytes) -> None:
        self.width = width
        self.height = height
        self.pixels = pixels

    @property
    def size(self) -> tuple[int, int]:
        return self.width, self.height

    def getpixel(self, xy: tuple[int, int]) -> tuple[int, int, int, int]:
        x, y = xy
        assert 0 <= x < self.width and 0 <= y < self.height, xy
        offset = (y * self.width + x) * 4
        r, g, b, a = self.pixels[offset : offset + 4]
        return r, g, b, a


def _paeth(left: int, up: int, up_left: int) -> int:
    p = left + up - up_left
    pa, pb, pc = abs(p - left), abs(p - up), abs(p - up_left)
    if pa <= pb and pa <= pc:
        return left
    if pb <= pc:
        return up
    return up_left


def decode_png_rgba(png: bytes) -> PngImage:
    """Decode an 8-bit non-interlaced RGB/RGBA PNG (stdlib only)."""
    if not png.startswith(PNG_SIGNATURE):
        raise ValueError("not a PNG")
    offset = len(PNG_SIGNATURE)
    width = height = bit_depth = color_type = None
    idat = bytearray()
    while offset + 8 <= len(png):
        (length,) = struct.unpack(">I", png[offset : offset + 4])
        kind = png[offset + 4 : offset + 8]
        data_start = offset + 8
        data_end = data_start + length
        if data_end + 4 > len(png):
            raise ValueError("truncated PNG chunk")
        data = png[data_start:data_end]
        offset = data_end + 4
        if kind == b"IHDR":
            (
                width,
                height,
                bit_depth,
                color_type,
                compression,
                filter_method,
                interlace,
            ) = struct.unpack(">IIBBBBB", data)
            if bit_depth != 8 or compression != 0 or filter_method != 0 or interlace != 0:
                raise ValueError("unsupported PNG layout")
        elif kind == b"IDAT":
            idat.extend(data)
        elif kind == b"IEND":
            break
    if width is None or height is None or color_type is None:
        raise ValueError("PNG missing IHDR")
    channels = {2: 3, 6: 4}.get(color_type)
    if channels is None:
        raise ValueError(f"unsupported PNG color type {color_type}")

    raw = zlib.decompress(bytes(idat))
    stride = width * channels
    if len(raw) != (stride + 1) * height:
        raise ValueError("unexpected PNG payload length")
    pixels = bytearray(width * height * 4)
    prev = bytearray(stride)
    pos = 0
    for y in range(height):
        filter_type = raw[pos]
        pos += 1
        row = bytearray(raw[pos : pos + stride])
        pos += stride
        if filter_type == 1:
            for i in range(channels, stride):
                row[i] = (row[i] + row[i - channels]) & 0xFF
        elif filter_type == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif filter_type == 3:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif filter_type == 4:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                up_left = prev[i - channels] if i >= channels else 0
                row[i] = (row[i] + _paeth(left, prev[i], up_left)) & 0xFF
        elif filter_type != 0:
            raise ValueError(f"unsupported PNG filter {filter_type}")

        out = y * width * 4
        if channels == 4:
            pixels[out : out + width * 4] = row
        else:
            for x in range(width):
                src = x * 3
                dst = out + x * 4
                pixels[dst : dst + 3] = row[src : src + 3]
                pixels[dst + 3] = 0xFF
        prev = row
    return PngImage(width, height, bytes(pixels))


def canvas_size(cell_pixel: tuple[int, int]) -> tuple[int, int]:
    """Pixel size of an activity icon's 4x2-cell baked canvas."""
    return (
        cell_pixel[0] * ACTIVITY_BAR_WIDTH,
        cell_pixel[1] * ACTIVITY_ICON_HEIGHT,
    )


def activity_pngs(raw: bytes) -> list[PngImage]:
    """Decode every 4x2-cell activity-bar PNG from an OSC-1337 byte stream."""
    out: list[PngImage] = []
    expected_header = f"width={ACTIVITY_BAR_WIDTH};height={ACTIVITY_ICON_HEIGHT}"
    for match in OSC_1337_RE.finditer(raw):
        header = match.group(1).decode("ascii", "replace")
        if expected_header not in header:
            continue
        out.append(decode_png_rgba(base64.b64decode(match.group(2))))
    return out


def wait_activity_canvas(
    tui: vt.RealCroftPty,
    expected: tuple[int, int],
    *,
    offset: int = 0,
    timeout: float = 8.0,
) -> list[PngImage]:
    """Wait for a full set of 4x2 activity PNGs at the expected pixel size."""
    deadline = time.monotonic() + timeout
    seen: set[tuple[int, int]] = set()
    while time.monotonic() < deadline:
        tui.pump(0.1)
        images = activity_pngs(bytes(tui.raw_output[offset:]))
        seen.update(img.size for img in images)
        matching = [img for img in images if img.size == expected]
        if len(matching) >= ACTIVITY_ICON_COUNT:
            return matching
    raise AssertionError(
        f"timed out waiting for {ACTIVITY_ICON_COUNT} activity PNGs of "
        f"{expected[0]}x{expected[1]}; saw sizes {sorted(seen)}"
    )


def find_gear_fallback(tui: vt.RealCroftPty) -> tuple[int, int] | None:
    """1-based (col, row) of the bottom-anchored gear fallback in the bar."""
    lines = tui.screen_text().splitlines()
    for row in range(len(lines) - 1, -1, -1):
        col = lines[row].find(GEAR_FALLBACK)
        if 0 <= col < ACTIVITY_BAR_WIDTH:
            return col + 1, row + 1
    return None


def assert_seam_column(tui: vt.RealCroftPty, *, image_mode: bool) -> None:
    """The side-bar hairline starts in column 4, immediately after the bar.

    Column indexes are 0-based here: the activity bar owns columns 0..3 and
    the seam cell (`▏`) is column 4. No fifth gutter column exists between the
    icon block and the seam. In image mode the activity-icon token cells are
    blanked, so the first four columns are spaces.
    """
    for line in tui.screen_text().splitlines():
        if "EXPLORER" not in line:
            continue
        assert line.find("▏") == ACTIVITY_BAR_WIDTH, (
            f"side-bar seam must sit at column {ACTIVITY_BAR_WIDTH}, got:\n{line!r}"
        )
        if image_mode:
            assert line[:ACTIVITY_BAR_WIDTH] == " " * ACTIVITY_BAR_WIDTH, (
                f"image-mode activity icons must not print text glyphs:\n{line!r}"
            )
        return
    raise AssertionError(f"EXPLORER row not found:\n{tui.screen_text()}")


def assert_icon_canvas(img: PngImage, expected: tuple[int, int]) -> None:
    """Check one baked 4x2 icon's size and seam-facing background edge."""
    assert img.size == expected, f"icon canvas {img.size} != {expected}"
    width, height = img.size
    edge = [img.getpixel((width - 1, y)) for y in range(height)]
    assert all(pixel == LOCH_CHROME for pixel in edge), (
        f"right edge of {width}x{height} icon must stay chrome, got {edge}"
    )


def ink_bbox_height(img: PngImage) -> int:
    """Vertical span of the icon ink inside its baked canvas."""
    bg = img.getpixel((img.width - 1, 0))
    ink_rows = [
        y
        for y in range(img.height)
        if any(img.getpixel((x, y)) != bg for x in range(img.width))
    ]
    assert ink_rows, "baked icon canvas has no ink"
    return ink_rows[-1] - ink_rows[0] + 1


def test_iterm2_zoom_rebakes_icons_and_keeps_the_seam_flush(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-activity-zoom-pty-") as ws_str:
        ws = Path(ws_str)
        root = ws / "zoom.txt"
        root.write_text("zoom me\n")

        # iTerm2 OSC-1337 host reporting a 6x12 pixel cell initially.
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=root,
            zen=False,
            rows=30,
            cols=100,
            config={"theme": "loch"},
            env_overrides={"TERM_PROGRAM": "iTerm.app"},
            cell_pixel=(6, 12),
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)

            initial_size = canvas_size((6, 12))
            initial = wait_activity_canvas(tui, initial_size, offset=0)
            for img in initial[-ACTIVITY_ICON_COUNT:]:
                assert_icon_canvas(img, initial_size)
            before_heights = [ink_bbox_height(img) for img in initial[-ACTIVITY_ICON_COUNT:]]
            assert 7 <= max(before_heights) <= 11, f"unexpected initial ink: {before_heights}"
            assert_seam_column(tui, image_mode=True)
            assert [tui.cell_style(x, 0)[1] for x in range(ACTIVITY_BAR_WIDTH)] == [
                LOCH_CHROME_HEX
            ] * ACTIVITY_BAR_WIDTH, "activity-bar top row must be painted chrome"

            # Font zoom: the same 100x30 grid now reports larger 10x20 cells.
            before_raw_len = len(tui.raw_output)
            tui.set_cell_pixel((10, 20))
            zoomed_size = canvas_size((10, 20))
            zoomed = wait_activity_canvas(tui, zoomed_size, offset=before_raw_len)
            for img in zoomed[-ACTIVITY_ICON_COUNT:]:
                assert_icon_canvas(img, zoomed_size)
            after_heights = [ink_bbox_height(img) for img in zoomed[-ACTIVITY_ICON_COUNT:]]
            assert max(after_heights) > max(before_heights), (
                f"glyph must scale with the zoomed cells: {before_heights} -> {after_heights}"
            )
            assert max(after_heights) >= (max(before_heights) * 3 + 1) // 2, (
                f"glyph did not scale with the new cell size: {before_heights} -> {after_heights}"
            )
            # The seam stays at column 4 (no extra gutter appears at zoom).
            assert_seam_column(tui, image_mode=True)
            assert [tui.cell_style(x, 0)[1] for x in range(ACTIVITY_BAR_WIDTH)] == [
                LOCH_CHROME_HEX
            ] * ACTIVITY_BAR_WIDTH, "zoomed activity-bar top row must stay chrome"

            assert root.read_text() == "zoom me\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


def test_sixel_without_cell_pixels_uses_conservative_fallback(
    croft_bin: str,
) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-activity-sixel-pty-") as ws_str:
        ws = Path(ws_str)
        root = ws / "sixel.txt"
        root.write_text("sixel me\n")

        # Sixel-only host (DA1 token 4) with no TIOCGWINSZ pixels and no
        # XTWINOPS replies either (xtwinops_cell_pixel defaults None). Leave
        # the warning enabled so a wrongly classified host shows it.
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=root,
            zen=False,
            rows=30,
            cols=100,
            config={"theme": "loch", "suppress_terminal_warning": False},
            env_overrides={"TERM_PROGRAM": None},
            cell_pixel=None,
            da1_reply=b"\x1b[?62;4;22c",
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)

            # With no cell size at all croft must not use the old 10x20
            # estimate (40x40 spills over a common 8x16 cell block). The
            # conservative 8x16 fallback keeps all 4x2 sixel icons at 32x32.
            wait_sixel_size(
                tui, 0, canvas_size((8, 16)), timeout=8.0, count=ACTIVITY_ICON_COUNT
            )
            assert b'"1;1;40;40' not in bytes(tui.raw_output), (
                "unmeasured sixel icons must not bake the old 40x40 canvas"
            )
            assert "UNSUPPORTED TERMINAL" not in tui.screen_text(), (
                "sixel-capable host must not be warned as unsupported"
            )
            assert find_gear_fallback(tui) is None, "sixel icons must stay on"
            assert_seam_column(tui, image_mode=True)
            assert [tui.cell_style(x, 3)[1] for x in range(ACTIVITY_BAR_WIDTH)] == [
                LOCH_CHROME_HEX
            ] * ACTIVITY_BAR_WIDTH, "sixel icon rows must paint bar chrome behind art"

            # A SIGWINCH with still no pixel report leaves the conservative
            # fallback in place: no glyph fallback, no warning, no 40x40 art.
            off = len(tui.raw_output)
            tui.set_xtwinops_cell_pixel(None)
            wait_sixel_size(
                tui, off, canvas_size((8, 16)), timeout=6.0, count=ACTIVITY_ICON_COUNT
            )
            assert "UNSUPPORTED TERMINAL" not in tui.screen_text()
            assert find_gear_fallback(tui) is None, "sixel icons vanished on resize"
            assert_seam_column(tui, image_mode=True)
            assert b'"1;1;40;40' not in bytes(tui.raw_output[off:])

            assert root.read_text() == "sixel me\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


def test_sixel_xtwinops_cell_pixel_tracks_font_zoom(croft_bin: str) -> None:
    with tempfile.TemporaryDirectory(prefix="croft-activity-sixel-xtw-pty-") as ws_str:
        ws = Path(ws_str)
        root = ws / "sixel-xtw.txt"
        root.write_text("sixel xtw me\n")

        # Sixel-only host whose TIOCGWINSZ reports 0x0 pixels (like the SSH
        # PTY in the bug report) but which answers CSI 16 t / 14 t + 18 t.
        tui = vt.RealCroftPty(
            croft_bin,
            ws,
            open_file=root,
            zen=False,
            rows=30,
            cols=100,
            config={"theme": "loch", "suppress_terminal_warning": False},
            env_overrides={"TERM_PROGRAM": None},
            cell_pixel=None,
            xtwinops_cell_pixel=(8, 16),
            da1_reply=b"\x1b[?62;4;22c",
        )
        try:
            tui.wait_ready("NORMAL", timeout=8.0)
            tui.wait_contains("EXPLORER", timeout=5.0)

            # The startup probe's XTWINOPS reply gives the real 8x16 cell even
            # though TIOCGWINSZ has no pixel geometry.
            wait_sixel_size(
                tui, 0, canvas_size((8, 16)), timeout=8.0, count=ACTIVITY_ICON_COUNT
            )
            assert "UNSUPPORTED TERMINAL" not in tui.screen_text(), (
                "sixel-capable host must not be warned as unsupported"
            )
            assert find_gear_fallback(tui) is None, "sixel icons must stay on"
            assert_seam_column(tui, image_mode=True)
            assert [tui.cell_style(x, 3)[1] for x in range(ACTIVITY_BAR_WIDTH)] == [
                LOCH_CHROME_HEX
            ] * ACTIVITY_BAR_WIDTH, "sixel icon rows must paint bar chrome behind art"

            # Font zoom with TIOCGWINSZ still at 0x0: SIGWINCH makes croft ask
            # CSI 16 t again; the 10x20 answer re-bakes the icons to 40x40.
            off = len(tui.raw_output)
            tui.set_xtwinops_cell_pixel((10, 20))
            wait_sixel_size(
                tui, off, canvas_size((10, 20)), timeout=6.0, count=ACTIVITY_ICON_COUNT
            )
            assert "UNSUPPORTED TERMINAL" not in tui.screen_text()
            assert find_gear_fallback(tui) is None
            assert_seam_column(tui, image_mode=True)

            # A second zoom proves the query is per-SIGWINCH, not startup-only.
            off = len(tui.raw_output)
            tui.set_xtwinops_cell_pixel((12, 24))
            wait_sixel_size(
                tui, off, canvas_size((12, 24)), timeout=6.0, count=ACTIVITY_ICON_COUNT
            )
            assert find_gear_fallback(tui) is None
            assert_seam_column(tui, image_mode=True)

            # Shrinking the font re-bakes at the smaller cell size too.
            off = len(tui.raw_output)
            tui.set_xtwinops_cell_pixel((6, 12))
            wait_sixel_size(
                tui, off, canvas_size((6, 12)), timeout=6.0, count=ACTIVITY_ICON_COUNT
            )
            assert find_gear_fallback(tui) is None
            assert_seam_column(tui, image_mode=True)

            assert root.read_text() == "sixel xtw me\n"
            rc = tui.quit_and_wait()
            assert rc == 0, f"croft exited with {rc}"
        finally:
            tui.close()


def wait_sixel_size(
    tui: vt.RealCroftPty,
    offset: int,
    expected: tuple[int, int],
    timeout: float = 6.0,
    count: int = 1,
) -> None:
    """Wait for `count` newly emitted sixel images with the expected raster."""
    deadline = time.monotonic() + timeout
    seen: set[tuple[int, int]] = set()
    while time.monotonic() < deadline:
        tui.pump(0.1)
        matches = 0
        for w, h in SIXEL_DIMS_RE.findall(bytes(tui.raw_output[offset:])):
            dims = (int(w), int(h))
            seen.add(dims)
            if dims == expected:
                matches += 1
        if matches >= count:
            return
    raise AssertionError(
        f"timed out waiting for {count} sixel raster(s) {expected}; saw {sorted(seen)}"
    )


def main() -> None:
    croft_bin = vt.find_croft_bin()
    print("Activity bar zoom Real PTY test...")
    test_iterm2_zoom_rebakes_icons_and_keeps_the_seam_flush(croft_bin)
    print("  iTerm2 zoom: icons re-bake to new cell size; seam stays flush")
    test_sixel_without_cell_pixels_uses_conservative_fallback(croft_bin)
    print("  Sixel: no cell-pixel report uses the conservative 8x16 canvas")
    test_sixel_xtwinops_cell_pixel_tracks_font_zoom(croft_bin)
    print("  Sixel: XTWINOPS cell-pixel replies track font zooms without window pixels")
    print("ACTIVITY BAR ZOOM REAL PTY TEST PASSED!")


if __name__ == "__main__":
    main()
