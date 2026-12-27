//! Font-free icon rendering (docs/ICONS.md).
//!
//! Croft's widgets keep PUA code points as *icon tokens* (see `icons.rs` and
//! the widget-local glyph constants), but those tokens never reach the
//! terminal. After ratatui has drawn a frame, [`transform_buffer`] walks the
//! finished cell buffer and replaces every atlas token cell with either:
//!
//! * a blank cell plus an [`IconSlot`] (picture mode: Kitty/iTerm2, known
//!   cell pixels, atlas loaded) - the post-draw flush composes strips from
//!   [`ATLAS_PNG`] and sends them through the existing inline-image pipe: a
//!   transparent full-column strip on Kitty's separate layer, or opaque
//!   contiguous-row strips on the cell-buffer iTerm2/WezTerm protocol; or
//! * a non-PUA fallback character from [`fallback`] (no image protocol, Sixel,
//!   or the atlas not warmed yet).
//!
//! Because the swap happens on the final buffer, pop-ups and overdraws that
//! covered an icon cell simply leave no token behind for the transform to
//! find - no separate occluder list is needed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use crate::icon_atlas as atlas;

/// The generated icon atlas (scripts/export_icon_glyphs.py): one 64x64 RGBA
/// cell per PUA code point, white glyph on transparent background.
pub const ATLAS_PNG: &[u8] = include_bytes!("../assets/icons/glyphs-atlas.png");

struct DecodedAtlas {
    rgba: image::RgbaImage,
}

static DECODED: OnceLock<Option<DecodedAtlas>> = OnceLock::new();

fn decoded() -> Option<&'static DecodedAtlas> {
    DECODED
        .get_or_init(|| {
            let rgba = image::load_from_memory(ATLAS_PNG).ok()?.to_rgba8();
            (rgba.width() == atlas::COLUMNS * atlas::CELL_PX
                && rgba.height() == atlas::ROWS * atlas::CELL_PX)
                .then_some(DecodedAtlas { rgba })
        })
        .as_ref()
}

/// Decode the atlas off the UI thread (called from the existing background
/// chrome bake). Until this has run, frames draw the fallback characters.
pub fn warm_atlas() {
    let _ = decoded();
}

/// True once the atlas PNG was decoded (by [`warm_atlas`]) and is usable
/// for picture overlays. Never triggers the decode itself: the UI-thread
/// frame path calls this before the background bake lands and must not
/// block the first frame.
pub fn atlas_ready() -> bool {
    DECODED.get().is_some_and(|atlas| atlas.is_some())
}

/// Atlas cell index for a PUA icon token, or `None` for a code point that is
/// not one of croft's icons (those are left alone in the buffer).
pub fn atlas_index(cp: u32) -> Option<usize> {
    atlas::CODEPOINTS.binary_search(&cp).ok()
}

pub fn is_pua(c: char) -> bool {
    let cp = c as u32;
    (0xE000..=0xF8FF).contains(&cp) || cp >= 0xF0000
}

/// A non-PUA single-cell stand-in for an icon token, used on terminals
/// without an inline-image protocol (and before the atlas is warm).
///
/// Every entry must be a plain ASCII/BMP symbol with `unicode-width == 1`;
/// `fallbacks_are_plain_single_cell_symbols` pins that. An atlas token
/// without an explicit arm is a bug: `fallback_explicit` returns `None`
/// for it so the test catches it instead of silently showing the dot.
pub fn fallback_explicit(cp: u32) -> Option<char> {
    match cp {
        0xE0B4 => Some('▌'),
        0xE0B6 => Some('▐'),
        // File-type icons: a coloured dot; the theme colour stays on the cell.
        0xE235 | 0xE603 | 0xE615 | 0xE61D | 0xE61E | 0xE620 | 0xE627 | 0xE628 | 0xE62B | 0xE634
        | 0xE648 | 0xE6A8 | 0xE6B2 | 0xE724 | 0xE736 | 0xE738 | 0xE739 | 0xE73C | 0xE73D
        | 0xE749 | 0xE74E | 0xE755 | 0xE760 | 0xE7A3 | 0xE7A8 | 0xE7BA | 0xE7C5 | 0xE80B
        | 0xE8CA | 0xE8EB | 0xEAEA | 0xEAEB | 0xEAEF | 0xEABE | 0xEB60 | 0xED0D | 0xEEFC
        | 0xF15C | 0xF1C1 | 0xF48A => Some('·'),
        0xEA60 => Some('+'),
        0xEA61 => Some('!'),
        0xEA64 => Some('P'),
        0xEA66 => Some('#'),
        0xEA68 => Some('Y'),
        0xEA6C => Some('!'),
        0xEA6D => Some('?'),
        0xEA70 => Some('o'),
        0xEA71 => Some('●'),
        0xEA73 => Some('~'),
        0xEA74 => Some('i'),
        0xEA75 => Some('L'),
        0xEA76 => Some('×'),
        0xEA77 => Some('↻'),
        0xEA79 => Some('T'),
        0xEA7B => Some('·'),
        0xEA7C => Some('…'),
        0xEA7F => Some('+'),
        0xEA80 => Some('⊞'),
        0xEA81 => Some('×'),
        0xEA83 => Some('■'),
        0xEA84 => Some('G'),
        0xEA85 => Some('>'),
        0xEA86 => Some('◆'),
        0xEA87 => Some('✕'),
        0xEA88 => Some('v'),
        0xEA8A => Some('a'),
        0xEA8B => Some('M'),
        0xEA8C => Some('f'),
        0xEA8F => Some('b'),
        0xEA90 => Some('#'),
        0xEA91 => Some('S'),
        0xEA92 => Some('T'),
        0xEA93 => Some('k'),
        0xEA95 => Some('E'),
        0xEA96 => Some('Y'),
        0xEA98 => Some('A'),
        0xEA9C => Some('>'),
        0xEAA1 => Some('^'),
        0xEAA4 => Some('B'),
        0xEAAD => Some('('),
        0xEAB2 => Some('✓'),
        0xEAB4 => Some('▾'),
        0xEAB5 => Some('◂'),
        0xEAB6 => Some('▸'),
        0xEAB7 => Some('▴'),
        0xEABF => Some('×'),
        0xEAC2 => Some('↓'),
        0xEAC3 => Some('↑'),
        0xEAC5 => Some('≡'),
        0xEACE => Some('#'),
        0xEACF => Some('▶'),
        0xEAD1 => Some('‖'),
        0xEAD2 => Some('↻'),
        0xEAD4 => Some('↓'),
        0xEAD5 => Some('↑'),
        0xEAD6 => Some('↷'),
        0xEAD7 => Some('■'),
        0xEADC => Some('+'),
        0xEAE1 => Some('±'),
        0xEAE2 => Some('<'),
        0xEAE6 => Some('X'),
        0xEAF0 => Some('F'),
        0xEAF7 => Some('□'),
        0xEAFD => Some('~'),
        0xEAFE => Some('M'),
        0xEB01 => Some('@'),
        0xEB03 => Some('%'),
        0xEB05 => Some('♥'),
        0xEB12 => Some('§'),
        0xEB14 => Some('↗'),
        0xEB29 => Some('▣'),
        0xEB2C => Some('▶'),
        0xEB37 => Some('↻'),
        0xEB39 => Some('R'),
        0xEB3B => Some('−'),
        0xEB3C => Some('≡'),
        0xEB3D => Some('~'),
        0xEB3E => Some('C'),
        0xEB42 => Some('!'),
        0xEB49 => Some('S'),
        0xEB4C => Some('^'),
        0xEB4D => Some('v'),
        0xEB51 => Some('*'),
        0xEB5B => Some('C'),
        0xEB5C => Some('o'),
        0xEB5D => Some('K'),
        0xEB5E => Some('e'),
        0xEB5F => Some('f'),
        0xEB61 => Some('I'),
        0xEB64 => Some('±'),
        0xEB65 => Some('p'),
        0xEB6D => Some('*'),
        0xEB85 => Some('≡'),
        0xEB8D => Some('s'),
        0xEB91 => Some('D'),
        0xEB9D => Some('>'),
        0xEBB3 => Some('✓'),
        0xEBB7 => Some('#'),
        0xEBCA => Some('>'),
        0xEBEB => Some('#'),
        0xEBF2 => Some('_'),
        0xEBF3 => Some('['),
        0xEC01 => Some('-'),
        0xEC02 => Some(']'),
        0xEC1D => Some('↓'),
        0xF023 => Some('L'),
        0xF03E => Some('▣'),
        0xF08D => Some('*'),
        0xF0C0 => Some('@'),
        0xF108 => Some('D'),
        0xF126 => Some('Y'),
        0xF130 => Some('m'),
        0xF135 => Some('^'),
        0xF188 => Some('b'),
        0xF841 => Some('Y'),
        _ => None,
    }
}

/// A non-PUA single-cell stand-in for an icon token, used on terminals
/// without an inline-image protocol (and before the atlas is warm).
pub fn fallback(cp: u32) -> char {
    fallback_explicit(cp).unwrap_or('·')
}

/// One converted icon cell: where it is, which atlas token it carries, the
/// cell colour it was painted with (for tinting) and the exact style the
/// transform recorded (used to check the slot still matches the drawn frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconSlot {
    pub x: u16,
    pub y: u16,
    pub cp: u32,
    pub color: Color,
    pub style: Style,
    /// Background fill behind the glyph's transparent pixels, when known.
    pub bg: Color,
}

thread_local! {
    static FRAME_SLOTS: RefCell<Vec<IconSlot>> = const { RefCell::new(Vec::new()) };
    /// Atlas tokens painted by embedded terminal grids this frame. Those
    /// characters belong to the program running in the terminal, not to
    /// croft, and must survive the transform - unless a pop-up painted over
    /// the same cell (which changes the token there, so it no longer
    /// matches the recorded `(x, y, cp)` and is converted normally).
    static TERMINAL_PUA: RefCell<Vec<(u16, u16, u32)>> = const { RefCell::new(Vec::new()) };
}

/// The slots recorded by the most recent [`transform_buffer`] call.
#[cfg(any(test, feature = "test-hooks"))]
pub fn frame_slots() -> Vec<IconSlot> {
    FRAME_SLOTS.with(|s| s.borrow().clone())
}

/// Read the slots recorded by the most recent [`transform_buffer`] call
/// without allocating a copy (the frame path borrows them in place).
pub fn with_frame_slots<R>(f: impl FnOnce(&[IconSlot]) -> R) -> R {
    FRAME_SLOTS.with(|s| f(&s.borrow()))
}

/// Forget the embedded-terminal PUA cells recorded for the previous frame.
/// `App::render` calls this at the start of every frame.
pub fn clear_terminal_pua() {
    TERMINAL_PUA.with(|t| t.borrow_mut().clear());
}

/// Record the atlas-token cells an embedded terminal grid painted into
/// `buf` inside `rect` (its `last_inner`). Call right after the terminal
/// widget painted, before pop-ups/overlays draw on top.
pub fn record_terminal_pua(buf: &Buffer, rect: Rect) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let area = buf.area;
    let x0 = rect.x.max(area.x);
    let y0 = rect.y.max(area.y);
    let x1 = rect.right().min(area.right());
    let y1 = rect.bottom().min(area.bottom());
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    TERMINAL_PUA.with(|cell| {
        let mut list = cell.borrow_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let Some(c) = buf.cell((x, y)) else { continue };
                let mut chars = c.symbol().chars();
                let Some(ch) = chars.next() else { continue };
                if chars.next().is_some() || !is_pua(ch) || atlas_index(ch as u32).is_none() {
                    continue;
                }
                list.push((x, y, ch as u32));
            }
        }
    });
}

fn is_recorded_terminal_pua(x: u16, y: u16, cp: u32) -> bool {
    TERMINAL_PUA.with(|t| {
        t.borrow()
            .iter()
            .any(|&(px, py, pcp)| px == x && py == y && pcp == cp)
    })
}

/// Swap every atlas token cell in the finished frame buffer.
///
/// `image_mode` asks for picture slots; otherwise tokens become their
/// [`fallback`] character. The caller decides `image_mode` from the
/// protocol, `cell_pixel` and `atlas_ready()` (see `App::icon_picture_mode`)
/// so the transform itself holds no global atlas state. PUA cells recorded
/// by [`record_terminal_pua`] are left untouched.
pub fn transform_buffer(buf: &mut Buffer, image_mode: bool) {
    let area = buf.area;
    FRAME_SLOTS.with(|slot_cell| {
        let mut slots = slot_cell.borrow_mut();
        slots.clear();
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let Some(cell) = buf.cell_mut((x, y)) else {
                    continue;
                };
                let ch = {
                    let mut chars = cell.symbol().chars();
                    let Some(ch) = chars.next() else { continue };
                    if chars.next().is_some() {
                        continue;
                    }
                    ch
                };
                if !is_pua(ch) || atlas_index(ch as u32).is_none() {
                    continue;
                }
                if is_recorded_terminal_pua(x, y, ch as u32) {
                    continue;
                }
                if image_mode {
                    slots.push(IconSlot {
                        x,
                        y,
                        cp: ch as u32,
                        color: cell.fg,
                        bg: cell.bg,
                        style: cell.style(),
                    });
                    cell.set_symbol(" ");
                } else {
                    let mut utf8 = [0u8; 4];
                    cell.set_symbol(fallback(ch as u32).encode_utf8(&mut utf8));
                }
            }
        }
    });
}

/// A scaled alpha mask for one atlas glyph, already fitted to its target
/// cell. `width`/`height` may be smaller than the cell: the caller centres
/// it inside the cell box.
#[derive(Clone, Debug)]
pub struct GlyphMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// The ink bounding box `(x, y, w, h)` of a 64x64 atlas cell, or `None` if
/// the cell is fully transparent.
fn ink_bbox(cell: &image::RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = cell.dimensions();
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if cell.get_pixel(x, y).0[3] != 0 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + 1);
                max_y = max_y.max(y + 1);
            }
        }
    }
    (min_x < max_x && min_y < max_y).then_some((min_x, min_y, max_x - min_x, max_y - min_y))
}

/// Powerline separators/caps that must touch the cell edges vertically and
/// horizontally, like their font glyphs do; every other icon is fitted
/// inside the cell without cropping.
fn fills_cell(cp: u32) -> bool {
    matches!(cp, 0xE0B4 | 0xE0B6)
}

/// Alpha mask for `cp` fitted to a `cell_w` x `cell_h` cell, cached per
/// `(code point, cell_w, cell_h)`. Ordinary icons are cropped to their ink
/// bounds and aspect-fitted inside the cell (never clipped at the sides of
/// a narrow cell); Powerline caps stretch across the whole cell.
pub fn glyph_mask(cp: u32, cell_w: u32, cell_h: u32) -> Option<Arc<GlyphMask>> {
    type MaskCache = HashMap<(u32, u32, u32), Arc<GlyphMask>>;
    static MASKS: OnceLock<Mutex<MaskCache>> = OnceLock::new();
    let cell_w = cell_w.max(1);
    let cell_h = cell_h.max(1);
    let cache = MASKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (cp, cell_w, cell_h);
    if let Some(mask) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Some(mask);
    }
    let atlas = decoded()?;
    let index = atlas_index(cp)? as u32;
    let size = atlas::CELL_PX;
    let cx = (index % atlas::COLUMNS) * size;
    let cy = (index / atlas::COLUMNS) * size;
    let cell = image::imageops::crop_imm(&atlas.rgba, cx, cy, size, size).to_image();
    let (bx, by, bw, bh) = ink_bbox(&cell).unwrap_or((0, 0, size, size));
    let cropped = image::imageops::crop_imm(&cell, bx, by, bw, bh).to_image();
    let (gw, gh) = if fills_cell(cp) {
        (cell_w, cell_h)
    } else {
        // Contain (not cover): the full ink fits inside the cell, keeping
        // its aspect ratio so nothing at the sides is cut off. Cap the
        // scale at the ordinary glyph size of the atlas grid (`size / 2` is
        // a full glyph's ink box in the 64 px cell): a glyph whose ink is
        // smaller than that keeps its font proportion instead of being
        // blown up to fill `cell_w` (e.g. the tall narrow tree chevron
        // U+EAB6 must not become as wide as a folder). On a common 1:2 cell
        // this equals cell_h / size; using min(cell_w, cell_h) avoids
        // shrinking every icon on a square cell.
        let max_scale = cell_w.min(cell_h) as f32 / (size / 2) as f32;
        let scale = (cell_w as f32 / bw as f32)
            .min(cell_h as f32 / bh as f32)
            .min(max_scale);
        (
            ((bw as f32 * scale).round() as u32).clamp(1, cell_w),
            ((bh as f32 * scale).round() as u32).clamp(1, cell_h),
        )
    };
    let resized = if (gw, gh) == (bw, bh) {
        cropped
    } else {
        image::imageops::resize(&cropped, gw, gh, image::imageops::FilterType::Lanczos3)
    };
    let mask = Arc::new(GlyphMask {
        width: gw,
        height: gh,
        alpha: resized.pixels().map(|p| p.0[3]).collect(),
    });
    if let Ok(mut c) = cache.lock() {
        c.insert(key, mask.clone());
    }
    Some(mask)
}

/// One slot to compose into a column strip: row (absolute screen row; the
/// caller passes `top_row` to `compose_strip_pixels`), atlas code point,
/// the tint, and the resolved cell background (for opaque cell-buffer
/// protocols).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StripGlyph {
    pub row: u16,
    pub cp: u32,
    pub rgb: (u8, u8, u8),
    pub bg: (u8, u8, u8),
}

/// Compose a `cell_w` x `height_cells * cell_h` RGBA image containing every
/// `glyph` between rows `top_row .. top_row + height_cells`.
///
/// With `opaque_bg = false` the canvas stays transparent between/around
/// glyphs (Kitty lays it on its own layer above the text). With
/// `opaque_bg = true` every pixel is opaque: each glyph's full cell box is
/// first filled with its `bg`, then the tinted glyph is alpha-composited on
/// top. Cell-buffer protocols (iTerm2/WezTerm) replace the cells a picture
/// spans, so an opaque background is what makes the picture blend into the
/// surrounding text instead of leaving holes.
pub fn compose_strip_pixels(
    cell_w: u32,
    cell_h: u32,
    height_cells: u16,
    top_row: u16,
    glyphs: &[StripGlyph],
    opaque_bg: bool,
) -> Option<image::RgbaImage> {
    let cell_w = cell_w.max(1);
    let cell_h = cell_h.max(1);
    let total_h = cell_h.saturating_mul(u32::from(height_cells));
    if total_h == 0 {
        return None;
    }
    let mut canvas = image::RgbaImage::new(cell_w, total_h);
    if opaque_bg {
        for g in glyphs {
            let Some(rel) = g.row.checked_sub(top_row) else {
                continue;
            };
            if rel >= height_cells {
                continue;
            }
            let top = u32::from(rel) * cell_h;
            let (r, gb, b) = g.bg;
            for yy in 0..cell_h {
                let dst_y = top + yy;
                if dst_y >= total_h {
                    break;
                }
                for xx in 0..cell_w {
                    canvas.put_pixel(xx, dst_y, image::Rgba([r, gb, b, 255]));
                }
            }
        }
    }
    for g in glyphs {
        let Some(rel) = g.row.checked_sub(top_row) else {
            continue;
        };
        if rel >= height_cells {
            continue;
        }
        let Some(mask) = glyph_mask(g.cp, cell_w, cell_h) else {
            continue;
        };
        let top = u32::from(rel) * cell_h;
        let x_off = (cell_w.saturating_sub(mask.width)) / 2;
        let y_off = (cell_h.saturating_sub(mask.height)) / 2;
        let (r, gb, b) = g.rgb;
        for yy in 0..mask.height {
            let dst_y = top + y_off + yy;
            if dst_y >= total_h {
                break;
            }
            for xx in 0..mask.width {
                let dst_x = x_off + xx;
                if dst_x >= cell_w {
                    break;
                }
                let a = mask.alpha[(yy * mask.width + xx) as usize];
                if a == 0 {
                    continue;
                }
                let px = &mut canvas.get_pixel_mut(dst_x, dst_y).0;
                if opaque_bg {
                    let sa = f32::from(a) / 255.0;
                    px[0] = (f32::from(r) * sa + f32::from(px[0]) * (1.0 - sa))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    px[1] = (f32::from(gb) * sa + f32::from(px[1]) * (1.0 - sa))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    px[2] = (f32::from(b) * sa + f32::from(px[2]) * (1.0 - sa))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    px[3] = 255;
                } else if a >= px[3] {
                    // Each cell carries at most one glyph, so pixels never
                    // overlap; store straight-alpha RGBA (PNG's convention).
                    px[0] = r;
                    px[1] = gb;
                    px[2] = b;
                    px[3] = a;
                }
            }
        }
    }
    Some(canvas)
}

/// Encode [`compose_strip_pixels`]'s canvas as PNG.
pub fn encode_png(img: image::RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallbacks_are_plain_single_cell_symbols() {
        use unicode_width::UnicodeWidthChar;
        for &cp in atlas::CODEPOINTS {
            let ch = fallback(cp);
            assert!(
                !is_pua(ch),
                "U+{cp:04X} fallback U+{:04X} is PUA",
                ch as u32
            );
            assert_eq!(
                ch.width(),
                Some(1),
                "U+{cp:04X} fallback {ch:?} is not 1 cell wide"
            );
            assert!(
                ch as u32 >= 0x20,
                "U+{cp:04X} fallback {ch:?} is a control character"
            );
        }
    }

    #[test]
    fn fallback_table_covers_every_atlas_token_explicitly() {
        // Catch a newly exported token silently getting the default dot.
        // (A dedicated match arm is what makes the fallback intentional.)
        let missing: Vec<u32> = atlas::CODEPOINTS
            .iter()
            .copied()
            .filter(|&cp| fallback_explicit(cp).is_none())
            .collect();
        assert!(
            missing.is_empty(),
            "add an explicit fallback arm for: {}",
            missing
                .iter()
                .map(|cp| format!("U+{cp:04X}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    #[test]
    fn atlas_decodes_and_covers_every_codepoint() {
        warm_atlas();
        assert!(atlas_ready());
        for &cp in atlas::CODEPOINTS {
            assert!(glyph_mask(cp, 8, 16).is_some(), "no mask for U+{cp:04X}");
            assert!(glyph_mask(cp, 16, 16).is_some(), "no mask for U+{cp:04X}");
        }
    }

    #[test]
    fn glyph_masks_fit_narrow_cells_without_cropping() {
        warm_atlas();
        // A folder icon is wider than a narrow cell is tall: it must land
        // fully inside 7x18 instead of having its left/right sides cut off.
        let folder = glyph_mask(0xEA83, 7, 18).expect("folder mask");
        assert!(
            folder.width <= 7 && folder.height <= 18,
            "{}x{}",
            folder.width,
            folder.height
        );
        assert_eq!(folder.width, 7, "the widest fit uses the full cell width");
        assert!(
            folder.height < 18,
            "a roughly square glyph does not fill a 1:2 cell"
        );
        // Powerline caps stretch edge to edge, height included.
        let cap = glyph_mask(0xE0B4, 7, 18).expect("powerline mask");
        assert_eq!((cap.width, cap.height), (7, 18));
        assert!(cap.alpha.iter().any(|&a| a > 0));
    }

    #[test]
    fn glyph_masks_keep_small_glyphs_at_their_font_scale() {
        warm_atlas();
        // U+EAB6 is a tall narrow chevron (18x33 ink in the 64 px atlas).
        // Fitting its bbox to the cell stretched it to the full 8 px width
        // and almost the full height; it must stay proportional to the
        // ordinary folder glyph instead.
        let folder = glyph_mask(0xEA83, 8, 16).expect("folder mask");
        let chevron = glyph_mask(0xEAB6, 8, 16).expect("chevron mask");
        assert_eq!(folder.width, 8, "a full-width glyph uses the cell width");
        assert!(
            chevron.width < folder.width && chevron.width <= 5,
            "small glyph was inflated: chevron {}x{}, folder {}x{}",
            chevron.width,
            chevron.height,
            folder.width,
            folder.height
        );
        assert!(chevron.height <= 16);
        // On a square 1:1 cell the cap must not shrink ordinary glyphs:
        // a folder still fills the cell as before (a bare `cell_h / 64` cap
        // would halve it to about 8x7).
        let square = glyph_mask(0xEA83, 16, 16).expect("square folder mask");
        assert!(
            square.width >= 15 && square.height >= 13,
            "square-cell folder shrank to {}x{}",
            square.width,
            square.height
        );
    }

    #[test]
    fn transform_replaces_tokens_with_fallback_or_slots() {
        clear_terminal_pua();
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
        buf.set_string(
            0,
            0,
            "a\u{EA7F}b\u{EA80}c",
            Style::default().fg(Color::Rgb(1, 2, 3)),
        );
        transform_buffer(&mut buf, false);
        let s: String = (0..5).map(|x| buf[(x, 0)].symbol()).collect();
        assert_eq!(s, "a+b⊞c");
        assert!(frame_slots().is_empty());

        buf.set_string(
            0,
            0,
            "\u{EA7F}\u{EA80}",
            Style::default().fg(Color::Rgb(1, 2, 3)),
        );
        // The caller owns the `image_mode` decision, so this works without
        // warming the global atlas: the transform only records slots.
        transform_buffer(&mut buf, true);
        let slots = frame_slots();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].cp, 0xEA7F);
        assert_eq!(slots[0].x, 0);
        assert_eq!(slots[1].cp, 0xEA80);
        assert_eq!(slots[1].x, 1);
        assert_eq!(buf[(0, 0)].symbol(), " ");
        assert_eq!(buf[(1, 0)].symbol(), " ");
    }

    #[test]
    fn transform_leaves_recorded_terminal_pua_and_non_atlas_pua_alone() {
        clear_terminal_pua();
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
        // E000 is a PUA code point that is not one of croft's atlas icons;
        // build it dynamically so the source scanner does not treat it as a
        // token needing an atlas cell.
        let other = char::from_u32(0xE000).unwrap();
        // Cell 0: terminal output; cell 1: terminal output later overwritten
        // by a pop-up with a different croft token; cell 2: non-atlas PUA.
        let text = format!("\u{EA7F}\u{EA80}{other}x");
        buf.set_string(0, 0, &text, Style::default());
        record_terminal_pua(&buf, Rect::new(0, 0, 2, 1));
        // The pop-up painted over cell 1 after the terminal was recorded.
        buf.set_string(1, 0, "\u{EA7B}", Style::default());
        transform_buffer(&mut buf, false);
        assert_eq!(
            buf[(0, 0)].symbol(),
            "\u{EA7F}",
            "terminal PUA is preserved"
        );
        assert_eq!(
            buf[(1, 0)].symbol(),
            "·",
            "a pop-up token over a terminal cell is converted"
        );
        assert_eq!(buf[(2, 0)].symbol(), other.to_string());
        assert_eq!(buf[(3, 0)].symbol(), "x");
        clear_terminal_pua();
    }

    #[test]
    fn strip_composition_places_glyphs_and_is_transparent_between_rows() {
        warm_atlas();
        let glyphs = [
            StripGlyph {
                row: 0,
                cp: 0xEA7F,
                rgb: (255, 0, 0),
                bg: (1, 2, 3),
            },
            StripGlyph {
                row: 2,
                cp: 0xEA7F,
                rgb: (0, 255, 0),
                bg: (1, 2, 3),
            },
        ];
        let img = compose_strip_pixels(8, 16, 4, 0, &glyphs, false).expect("strip");
        assert_eq!(img.dimensions(), (8, 64));
        // Row 1 (pixels 16..32) has no glyph: fully transparent.
        assert!(img.pixels().skip(8 * 16).take(8 * 16).all(|p| p.0[3] == 0));
        assert!(img.pixels().take(8 * 16).any(|p| p.0[3] > 0));
        // No glyph reaches the far corners of a 1:2 cell.
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        let png = encode_png(img).expect("png");
        assert!(png.starts_with(b"\x89PNG"));
    }

    #[test]
    fn opaque_strips_fill_every_pixel_with_the_row_background() {
        warm_atlas();
        let glyphs = [
            StripGlyph {
                row: 5,
                cp: 0xEA7F,
                rgb: (255, 0, 0),
                bg: (10, 20, 30),
            },
            StripGlyph {
                row: 6,
                cp: 0xEA7F,
                rgb: (0, 255, 0),
                bg: (40, 50, 60),
            },
        ];
        // Top row is 5 and the strip is 2 rows tall: rows rebase relative to
        // top_row.
        let img = compose_strip_pixels(8, 16, 2, 5, &glyphs, true).expect("strip");
        assert_eq!(img.dimensions(), (8, 32));
        assert!(
            img.pixels().all(|p| p.0[3] == 255),
            "cell-buffer strips need an opaque background"
        );
        assert_eq!(img.get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert_eq!(img.get_pixel(0, 16).0, [40, 50, 60, 255]);
        // Some pixel differs from the background: the tinted glyph is there.
        assert!(img.pixels().any(|p| p.0[0] > 200 && p.0[1] < 100));
    }
}
