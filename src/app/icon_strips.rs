//! Post-frame flush for the font-free icon atlas (docs/ICONS.md).
//!
//! `icon_render::transform_buffer` leaves one [`IconSlot`] per converted
//! token cell. This module groups those slots into pictures and sends them
//! through the existing Kitty/iTerm2 inline-image pipe:
//!
//! * **Kitty** (separate graphics layer, transparent compositing): one
//!   full-height transparent PNG per icon column, with the stable Kitty id
//!   `KITTY_ID_ICON_STRIP_BASE + column`. Text underneath always shows
//!   through and ordinary text repaints never disturb the layer.
//! * **iTerm2 / WezTerm OSC-1337** (pictures occupy cells in the cell
//!   buffer): one *opaque* PNG per contiguous run of icon rows in a column.
//!   A strip must never span a row without an icon because every cell it
//!   covers loses its text, transparent pixels included. Each glyph's cell
//!   background is composited into the PNG so the run blends with the text
//!   layer.
//!
//! `drawn` (the finished ratatui buffer) is consulted so a slot whose cell
//! was overdrawn by a menu/pop-up is dropped instead of floating above it.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use super::App;
use crate::icon_render::{self, StripGlyph};
use crate::iterm2_inline::{self as ki, InlineImageProtocol};

/// One strip recorded as sent on the previous frame. The key is `(x, top)`;
/// Kitty strips use `top = 0` and the full screen height, iTerm2 runs use
/// the first icon row of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SentStrip {
    rows: u16,
    sig: u64,
}

/// Per-App strip bookkeeping. Cleared on frame wipes via
/// [`Self::forget_sent`], which `App::forget_sent_images` calls.
#[derive(Default)]
pub(super) struct IconStripState {
    sent: HashMap<(u16, u16), SentStrip>,
    /// Last strip geometry `(cell_w, cell_h, screen_height_cells)`, so a
    /// resize/font zoom on the cell-buffer protocol can evict old pictures.
    geometry: Option<(u32, u32, u16)>,
    /// One-shot screen-wipe request for protocols whose pictures live in
    /// the cell buffer (iTerm2): a vanished, resized or moved run can leave
    /// old pixels behind, so the main loop wipes and the next frame re-emits.
    clear: crate::app::overlay::ClearLatch,
}

impl IconStripState {
    pub fn consume_clear(&mut self) -> bool {
        self.clear.consume()
    }

    pub fn clear_pending(&self) -> bool {
        self.clear.is_pending()
    }

    pub fn forget_sent(&mut self) {
        self.sent.clear();
    }

    pub fn reset_sent(&mut self) {
        self.sent.clear();
        self.clear.request();
    }
}

/// The Kitty delete sequence for a vanished column strip, with tmux
/// passthrough when needed: tmux swallows an unwrapped APC delete and the
/// vanished icon would stay painted.
fn kitty_strip_delete(id: u32, tmux: bool) -> String {
    ki::maybe_tmux_wrap(InlineImageProtocol::Kitty, tmux, ki::delete_kitty_image(id))
}

/// Split a column's row-sorted glyphs into contiguous row runs. A
/// cell-buffer picture must never span a row without an icon.
fn contiguous_runs(glyphs: &[StripGlyph]) -> Vec<&[StripGlyph]> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let mut end = start + 1;
        while end < glyphs.len() && glyphs[end].row == glyphs[end - 1].row + 1 {
            end += 1;
        }
        runs.push(&glyphs[start..end]);
        start = end;
    }
    runs
}

/// Every iTerm2 picture rectangle `(x, top_row, run)` for this frame's
/// columns, sorted by column then row. Used by both the pre-check and the
/// post-draw flush so they always agree on the shape.
fn iterm_segments(columns: &HashMap<u16, Vec<StripGlyph>>) -> Vec<(u16, u16, &[StripGlyph])> {
    let mut segments = Vec::new();
    for (&x, glyphs) in columns {
        for run in contiguous_runs(glyphs) {
            if let Some(first) = run.first() {
                segments.push((x, first.row, run));
            }
        }
    }
    segments.sort_unstable_by_key(|&(x, top, _)| (x, top));
    segments
}

impl App {
    /// Consume the one-shot strip eviction latch (folded into
    /// `consume_any_image_clear` by the main loop).
    pub fn consume_icon_strip_image_clear(&mut self) -> bool {
        self.icon_strips.consume_clear()
    }

    /// True when an icon-strip wipe is still armed after the frame's post-draw
    /// flush. The main loop uses this as a safety net to force another draw
    /// instead of waiting for a blink or input.
    pub(super) fn icon_strip_clear_pending(&self) -> bool {
        self.icon_strips.clear_pending()
    }

    /// Whether finished-frame icon tokens are painted as inline pictures:
    /// a picture protocol, a known cell pixel size and the decoded atlas.
    /// `render_for_terminal` and the post-draw flush share this one gate so
    /// a token is never blanked without a picture to replace it.
    pub(super) fn icon_picture_mode(&self) -> bool {
        matches!(
            self.inline_protocol,
            InlineImageProtocol::Kitty | InlineImageProtocol::ITerm2
        ) && self.cell_pixel.is_some()
            && icon_render::atlas_ready()
    }

    /// Run the iTerm2 strip pre-check right after the frame is drawn and
    /// before the main loop consumes the frame's image-clear latch. A font
    /// zoom/resize changes every picture's cell box, so the wipe is armed
    /// here and the clear, the ratatui redraw and the new picture flush all
    /// land in the same synchronized frame. Detecting it only in
    /// [`Self::flush_icon_strip_overlays_to`] (after both clear passes) left
    /// blank icon cells and stale pictures on screen until a blink or input;
    /// with software cursor blinking off or a screen reader that never
    /// happened.
    ///
    /// Vanished or moved runs do not arm a screen wipe: the post-draw flush
    /// rewrites just their cells in place (see `flush_iterm_icon_strips`), so
    /// ordinary icon changes (typing turns a clean tab's close icon into the
    /// dirty dot) never repaint the whole screen or re-send every picture.
    pub(super) fn prime_icon_strip_clear(&mut self, _drawn: &ratatui::buffer::Buffer) {
        if self.inline_protocol != InlineImageProtocol::ITerm2 || !self.icon_picture_mode() {
            return;
        }
        let Some((cell_w, cell_h)) = self.cell_pixel else {
            return;
        };
        let area = self.last_frame_area;
        if area.width == 0 || area.height == 0 {
            return;
        }
        let geometry = (cell_w, cell_h, area.height);
        if self.icon_strips.geometry != Some(geometry) {
            let had_geometry = self.icon_strips.geometry.is_some();
            self.icon_strips.geometry = Some(geometry);
            // Nothing sent yet (first frame, or the previous frame already
            // wiped and forgot the strips): there are no stale cells to evict.
            if had_geometry && !self.icon_strips.sent.is_empty() {
                self.icon_strips.reset_sent();
            }
        }
    }

    /// Resolve one icon cell colour to sRGB the way the cell is painted.
    fn slot_color_rgb(&self, color: ratatui::style::Color) -> (u8, u8, u8) {
        self.theme.color_rgb(color)
    }

    /// Resolve one icon cell background (for opaque cell-buffer strips).
    fn slot_bg_rgb(&self, color: ratatui::style::Color) -> (u8, u8, u8) {
        self.theme.background_rgb(color)
    }

    /// Collect verified slots into sorted per-column glyph lists. A slot
    /// whose blank cell was overwritten (different symbol/style) is dropped,
    /// so a menu/pop-up covering an icon gets no picture floating over it.
    fn collect_icon_columns(
        &self,
        drawn: &ratatui::buffer::Buffer,
    ) -> HashMap<u16, Vec<StripGlyph>> {
        let mut columns: HashMap<u16, Vec<StripGlyph>> = HashMap::new();
        icon_render::with_frame_slots(|slots| {
            for slot in slots {
                if !self.overlay_fits_on_screen(slot.x, slot.y, 1, 1) {
                    continue;
                }
                let Some(cell) = drawn.cell((slot.x, slot.y)) else {
                    continue;
                };
                if cell.symbol() != " " || cell.style() != slot.style {
                    continue;
                }
                columns.entry(slot.x).or_default().push(StripGlyph {
                    row: slot.y,
                    cp: slot.cp,
                    rgb: self.slot_color_rgb(slot.color),
                    bg: self.slot_bg_rgb(slot.bg),
                });
            }
        });
        for glyphs in columns.values_mut() {
            glyphs.sort_by_key(|g| (g.row, g.cp));
            glyphs.dedup();
        }
        columns
    }

    /// Send this frame's icon strips after ratatui's diff.
    pub(super) fn flush_icon_strip_overlays_to(
        &mut self,
        drawn: &ratatui::buffer::Buffer,
        out: &mut impl std::io::Write,
    ) {
        if !self.icon_picture_mode() {
            return;
        }
        let protocol = self.inline_protocol;
        let Some((cell_w, cell_h)) = self.cell_pixel else {
            return;
        };
        let area = self.last_frame_area;
        if area.width == 0 || area.height == 0 {
            return;
        }
        let geometry = (cell_w, cell_h, area.height);
        if self.icon_strips.geometry != Some(geometry) {
            let had_geometry = self.icon_strips.geometry.is_some();
            // Update the stored geometry BEFORE the early return: otherwise
            // the next frame sees the same mismatch, resets again and wipes
            // the screen forever without ever painting the icons.
            self.icon_strips.geometry = Some(geometry);
            if had_geometry && protocol == InlineImageProtocol::ITerm2 {
                // A font zoom/resize changes every cell-buffer picture's box;
                // evict the old pictures, then the next frame emits fresh.
                self.icon_strips.reset_sent();
                return;
            }
        }
        let columns = self.collect_icon_columns(drawn);
        match protocol {
            InlineImageProtocol::Kitty => {
                self.flush_kitty_icon_strips(cell_w, cell_h, area.height, &columns, out)
            }
            InlineImageProtocol::ITerm2 => {
                self.flush_iterm_icon_strips(cell_w, cell_h, &columns, drawn, out)
            }
            _ => {}
        }
    }

    fn flush_kitty_icon_strips(
        &mut self,
        cell_w: u32,
        cell_h: u32,
        height_cells: u16,
        columns: &HashMap<u16, Vec<StripGlyph>>,
        out: &mut impl std::io::Write,
    ) {
        let protocol = InlineImageProtocol::Kitty;
        let tmux = ki::detect_tmux();
        // Columns whose icons vanished this frame lose their placement.
        let gone: Vec<u16> = self
            .icon_strips
            .sent
            .keys()
            .filter_map(|&(x, top)| (top == 0 && !columns.contains_key(&x)).then_some(x))
            .collect();
        for x in gone {
            self.icon_strips.sent.remove(&(x, 0));
            if u32::from(x) < ki::KITTY_ID_ICON_STRIP_MAX {
                let del = kitty_strip_delete(ki::KITTY_ID_ICON_STRIP_BASE + u32::from(x), tmux);
                let _ = out.write_all(del.as_bytes());
            }
        }
        if columns.is_empty() {
            return;
        }
        let mut xs: Vec<u16> = columns
            .iter()
            .filter(|(_, glyphs)| !glyphs.is_empty())
            .map(|(&x, _)| x)
            .collect();
        xs.sort_unstable();
        let mut sends: Vec<(u16, String)> = Vec::new();
        for x in xs {
            let glyphs = &columns[&x];
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            cell_w.hash(&mut hasher);
            cell_h.hash(&mut hasher);
            height_cells.hash(&mut hasher);
            x.hash(&mut hasher);
            glyphs.hash(&mut hasher);
            let sig = hasher.finish();
            if self
                .icon_strips
                .sent
                .get(&(x, 0))
                .is_some_and(|s| s.sig == sig && s.rows == height_cells)
            {
                continue;
            }
            // One stable Kitty id per screen column; columns are < 512 in
            // any realistic terminal, and the id derives from x so it never
            // needs recycling.
            if u32::from(x) >= ki::KITTY_ID_ICON_STRIP_MAX {
                continue;
            }
            let Some(canvas) =
                icon_render::compose_strip_pixels(cell_w, cell_h, height_cells, 0, glyphs, false)
            else {
                continue;
            };
            let Some(png) = icon_render::encode_png(canvas) else {
                continue;
            };
            let id = ki::KITTY_ID_ICON_STRIP_BASE + u32::from(x);
            let Some(raw) = ki::build_inline_image(protocol, &png, 1, height_cells, false, id)
            else {
                continue;
            };
            let payload = ki::maybe_tmux_wrap(protocol, tmux, raw);
            self.icon_strips.sent.insert(
                (x, 0),
                SentStrip {
                    rows: height_cells,
                    sig,
                },
            );
            sends.push((x, payload));
        }
        if sends.is_empty() {
            return;
        }
        let cursor_on = self.cursor_should_be_visible();
        crate::app::inline_images::write_inline_images(
            out,
            sends.iter().map(|(x, p)| (*x, 0u16, p.as_bytes())),
            cursor_on,
        );
    }

    fn flush_iterm_icon_strips(
        &mut self,
        cell_w: u32,
        cell_h: u32,
        columns: &HashMap<u16, Vec<StripGlyph>>,
        drawn: &ratatui::buffer::Buffer,
        out: &mut impl std::io::Write,
    ) {
        let protocol = InlineImageProtocol::ITerm2;
        // Only consecutive icon rows become one picture: a cell-buffer image
        // replaces every cell it spans, so it must never cover a row without
        // an icon (text, another pane, the status bar).
        let segments = iterm_segments(columns);

        // Runs recorded as sent on the previous frame that vanished or
        // changed their row count may leave cached cell-buffer image cells
        // behind. Re-emit those cells in place (see `rewrite_vanished_cells`)
        // instead of wiping the whole screen: an ordinary icon change such as
        // the clean tab's close icon turning into the dirty dot must not cost
        // a `2J` plus a re-send of every picture on screen. Unchanged runs
        // keep their signatures and stay cached.
        let vanished: Vec<((u16, u16), SentStrip)> = self
            .icon_strips
            .sent
            .iter()
            .filter(|&(&(x, top), s)| {
                !segments
                    .iter()
                    .any(|&(sx, stop, run)| sx == x && stop == top && run.len() as u16 == s.rows)
            })
            .map(|(&key, &sent)| (key, sent))
            .collect();
        let mut rewrite: Vec<(u16, u16)> = Vec::new();
        for &((x, top), s) in &vanished {
            self.icon_strips.sent.remove(&(x, top));
            for y in top..top.saturating_add(s.rows) {
                // A non-blank cell was written by ratatui's diff, which
                // already evicts the old picture there and handles wide
                // glyphs correctly. Only a blank cell can be unchanged since
                // the icon frame and still carry a cached picture.
                let Some(cell) = drawn.cell((x, y)) else {
                    continue;
                };
                if cell.symbol() != " " {
                    continue;
                }
                rewrite.push((x, y));
            }
        }
        if !rewrite.is_empty() {
            rewrite.sort_unstable();
            rewrite.dedup();
            let cursor_on = self.cursor_should_be_visible();
            let _ = write!(out, "\x1b[?25l\x1b[s");
            for (x, y) in rewrite {
                let Some(cell) = drawn.cell((x, y)) else {
                    continue;
                };
                let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
                let _ = out.write_all(crate::app::inline_images::sgr_for_cell(cell).as_bytes());
                let _ = out.write_all(b" \x1b[0m");
            }
            let _ = write!(out, "\x1b[u");
            if cursor_on {
                let _ = write!(out, "\x1b[?25h");
            }
        }

        let tmux = ki::detect_tmux();
        let mut sends: Vec<(u16, u16, String)> = Vec::new();
        for &(x, top, run) in &segments {
            let rows = run.len() as u16;
            let key = (x, top);
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            cell_w.hash(&mut hasher);
            cell_h.hash(&mut hasher);
            x.hash(&mut hasher);
            top.hash(&mut hasher);
            rows.hash(&mut hasher);
            run.hash(&mut hasher);
            // iTerm2 evicts cached image cells under neighbouring SGR
            // traffic; re-send when the run's column or the one-cell halo
            // around its rows changed.
            crate::app::inline_images::cells_fingerprint(
                drawn,
                x.saturating_sub(1),
                top.saturating_sub(1),
                3,
                rows.saturating_add(2),
            )
            .hash(&mut hasher);
            let sig = hasher.finish();
            if self
                .icon_strips
                .sent
                .get(&key)
                .is_some_and(|s| s.sig == sig && s.rows == rows)
            {
                continue;
            }
            let Some(canvas) =
                icon_render::compose_strip_pixels(cell_w, cell_h, rows, top, run, true)
            else {
                continue;
            };
            let Some(png) = icon_render::encode_png(canvas) else {
                continue;
            };
            // iTerm2 ignores the id argument.
            let Some(raw) = ki::build_inline_image(protocol, &png, 1, rows, false, 0) else {
                continue;
            };
            let payload = ki::maybe_tmux_wrap(protocol, tmux, raw);
            self.icon_strips.sent.insert(key, SentStrip { rows, sig });
            sends.push((x, top, payload));
        }
        if sends.is_empty() {
            return;
        }
        let cursor_on = self.cursor_should_be_visible();
        crate::app::inline_images::write_inline_images(
            out,
            sends.iter().map(|(x, top, p)| (*x, *top, p.as_bytes())),
            cursor_on,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(row: u16) -> StripGlyph {
        StripGlyph {
            row,
            cp: 0xEA7F,
            rgb: (1, 2, 3),
            bg: (4, 5, 6),
        }
    }

    #[test]
    fn contiguous_runs_split_at_gaps() {
        let glyphs = [glyph(0), glyph(1), glyph(2), glyph(4), glyph(5), glyph(8)];
        let runs = contiguous_runs(&glyphs);
        let ranges: Vec<(u16, usize)> = runs.iter().map(|r| (r[0].row, r.len())).collect();
        assert_eq!(ranges, [(0, 3), (4, 2), (8, 1)]);
        assert!(contiguous_runs(&[]).is_empty());
        assert_eq!(contiguous_runs(&[glyph(3)]).len(), 1);
    }

    #[test]
    fn kitty_delete_is_tmux_wrapped_when_inside_tmux() {
        let id = ki::KITTY_ID_ICON_STRIP_BASE + 3;
        let raw = kitty_strip_delete(id, false);
        assert!(raw.starts_with("\x1b_Ga=d,d=i,i="), "{raw:?}");
        assert_eq!(raw, ki::delete_kitty_image(id));
        let wrapped = kitty_strip_delete(id, true);
        assert!(wrapped.starts_with("\x1bPtmux;"), "{wrapped:?}");
        assert!(wrapped.contains("\x1b\x1b_Ga=d,d=i,"), "{wrapped:?}");
        assert!(wrapped.ends_with("\x1b\\"), "{wrapped:?}");
    }
}
