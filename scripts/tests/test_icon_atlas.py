"""The font-free icon atlas (docs/ICONS.md): coverage and dimensions.

Pure stdlib: no Pillow or fontTools needed to run this check.
"""

import re
import struct
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import export_icon_glyphs  # noqa: E402


class IconAtlas(unittest.TestCase):
    def test_every_pua_token_in_src_has_an_atlas_cell(self):
        rs = (ROOT / "src" / "icon_atlas.rs").read_text()
        body = rs.split("CODEPOINTS", 1)[1]
        cps = {int(x, 16) for x in re.findall(r"0x([0-9A-Fa-f]{4,6})", body)}
        used = export_icon_glyphs.used_codepoints()
        missing = used - cps
        self.assertFalse(
            missing,
            "rerun scripts/export_icon_glyphs.py; atlas lacks "
            + ", ".join(f"U+{cp:04X}" for cp in sorted(missing)),
        )

    def test_atlas_png_dimensions_match_generated_constants(self):
        rs = (ROOT / "src" / "icon_atlas.rs").read_text()

        def const(name):
            m = re.search(rf"pub const {name}: u32 = (\d+);", rs)
            self.assertIsNotNone(m, name)
            return int(m.group(1))

        cell, cols, rows = const("CELL_PX"), const("COLUMNS"), const("ROWS")
        png = (ROOT / "assets" / "icons" / "glyphs-atlas.png").read_bytes()
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        width, height = struct.unpack(">II", png[16:24])
        self.assertEqual((width, height), (cols * cell, rows * cell))

    def test_web_page_has_no_icon_font(self):
        html = (ROOT / "src" / "web" / "page" / "index.html").read_text()
        self.assertNotIn("@font-face", html)
        self.assertFalse((ROOT / "src" / "web" / "page" / "icons.woff2").exists())

    def test_web_keeps_kitty_layer_and_fills_icon_cells(self):
        # Kitty pictures live on their own layer: ordinary cell writes and
        # scroll deletes must only drop cell-buffer (OSC-1337) pictures.
        app_js = (ROOT / "src" / "web" / "page" / "app.js").read_text()
        self.assertIn("var kitty = key.indexOf('kitty:') === 0;", app_js)
        self.assertIn("(!kitty && what.x !== undefined", app_js)
        self.assertIn("(!kitty && what.top !== undefined", app_js)
        # Kitty placeholders fill their c x r cell box exactly (no contain
        # letterboxing that would drift full-height strips out of alignment).
        term_js = (ROOT / "src" / "web" / "page" / "term.js").read_text()
        self.assertIn("preserveAspect: false", term_js)


if __name__ == "__main__":
    unittest.main()
