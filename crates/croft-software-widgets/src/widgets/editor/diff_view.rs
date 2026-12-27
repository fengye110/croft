//! The diff and merge views: side-by-side and inline diffs, the three-way merge panes and
//! their accept chips, merge conflicts, and a file as it was at a commit.

use super::*;

/// The colour of a SARIF analysis step drawn after its line (#577).
pub(super) const STEP_MARK_COLOR: Color = Color::Rgb(0x4f, 0xc1, 0xff);

/// The fewest body rows a merge editor source pane needs before it gives
/// one to the accept buttons above a conflict (#1169).
pub(super) const MERGE_BUTTON_ROW_MIN_BODY: usize = 4;

/// Render the merge editor's source panes (#253) into the TOP of `inner`
/// and return the remaining rect for the ordinary text path — the
/// editable Result pane. One header row carries the resolved counter,
/// then Current | (Base) | Incoming as columns (stacked vertically when
/// the terminal is narrow), then a separator row labelling the Result.
/// Per-conflict checkboxes are painted in a small gutter on the region's
/// first row, accept buttons on a row above it, and their hit rects
/// recorded on the view for mouse routing.
pub(super) fn render_merge_panes(
    mv: &mut crate::merge_editor::MergeView,
    inner: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
) -> Rect {
    use crate::merge_editor::{CheckSide, ConflictState};
    mv.check_spans.clear();
    mv.action_spans.clear();
    mv.last_panes_area = Rect::default();
    // Too small for source panes: the Result gets everything, and the
    // commands (F7, accepts) still work off the tracked regions.
    if inner.height < 9 || inner.width < 24 {
        return inner;
    }
    let top_h = (inner.height / 2).min(inner.height - 4);
    let sep_y = inner.y + top_h;
    mv.last_panes_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: top_h + 1,
    };

    // Header: the acceptance counter plus the working chords.
    let resolved = mv.resolved_count();
    let total = mv.conflicts.len();
    let head_style = Style::default()
        .fg(Color::White)
        .bg(theme.ui(Color::Rgb(0x09, 0x4d, 0x77)))
        .add_modifier(Modifier::BOLD);
    for x in inner.x..inner.x + inner.width {
        buf[(x, inner.y)].set_style(head_style);
        buf[(x, inner.y)].set_symbol(" ");
    }
    let src = if let Some(agent) = mv.proposal_from.as_deref() {
        format!("{agent}'s proposal \u{2194} your unsaved edits")
    } else if mv.from_markers {
        String::from("markers")
    } else {
        String::from("git stages")
    };
    let header = format!(
        " MERGE ({src})  {resolved}/{total} conflict{} resolved \u{2022} F7 next \u{2022} Alt+\u{2191}\u{2193} scroll sources ",
        if total == 1 { "" } else { "s" }
    );
    buf.set_stringn(inner.x, inner.y, &header, inner.width as usize, head_style);

    // Separator row above the Result.
    let sep_style = Style::default()
        .fg(theme.ui(Color::Rgb(0x9a, 0xa4, 0xb2)))
        .bg(theme.ui(Color::Rgb(0x20, 0x24, 0x2c)));
    for x in inner.x..inner.x + inner.width {
        buf[(x, sep_y)].set_style(sep_style);
        buf[(x, sep_y)].set_symbol(" ");
    }
    let result_hint = if mv.proposal_from.is_some() {
        " RESULT (editable) \u{2014} save to approve \u{b7} close unsaved to go back "
    } else {
        " RESULT (editable) \u{2014} \"Merge: Complete Merge\" stages the file "
    };
    buf.set_stringn(inner.x, sep_y, result_hint, inner.width as usize, sep_style);

    // The panes: Current | (Base) | Incoming, or stacked when narrow.
    struct Pane<'a> {
        title: &'a str,
        lines: &'a [String],
        scroll: usize,
        side: Option<CheckSide>,
        // (start row in this pane's text, len, conflict idx, checked)
        regions: Vec<(usize, usize, usize, bool)>,
        tint: Color,
        active_tint: Color,
    }
    let region = |start: usize, len: usize, idx: usize, checked: bool| (start, len, idx, checked);
    let checked_cur = |s: ConflictState| {
        matches!(
            s,
            ConflictState::Current | ConflictState::Both | ConflictState::BothReverse
        )
    };
    let checked_inc = |s: ConflictState| {
        matches!(
            s,
            ConflictState::Incoming | ConflictState::Both | ConflictState::BothReverse
        )
    };
    let mut panes: Vec<Pane> = Vec::new();
    panes.push(Pane {
        title: if mv.deleted == Some(CheckSide::Current) {
            "CURRENT (yours): deleted"
        } else if mv.proposal_from.is_some() {
            "CURRENT (your unsaved edits)"
        } else {
            "CURRENT (yours)"
        },
        lines: &mv.ours,
        scroll: mv.ours_scroll,
        side: Some(CheckSide::Current),
        regions: mv
            .conflicts
            .iter()
            .enumerate()
            .map(|(i, c)| region(c.ours_start, c.ours.len(), i, checked_cur(c.state)))
            .collect(),
        tint: theme.ui(Color::Rgb(0x1b, 0x33, 0x22)),
        active_tint: theme.ui(Color::Rgb(0x2a, 0x4f, 0x33)),
    });
    if mv.show_base {
        panes.push(Pane {
            title: "BASE",
            lines: &mv.base,
            scroll: mv.base_scroll,
            side: None,
            regions: mv
                .conflicts
                .iter()
                .enumerate()
                .map(|(i, c)| region(c.base_start, c.base.len(), i, false))
                .collect(),
            tint: theme.ui(Color::Rgb(0x2a, 0x2a, 0x2a)),
            active_tint: theme.ui(Color::Rgb(0x3a, 0x3a, 0x3a)),
        });
    }
    panes.push(Pane {
        title: if mv.deleted == Some(CheckSide::Incoming) {
            "INCOMING (theirs): deleted"
        } else if mv.proposal_from.is_some() {
            "INCOMING (the agent's proposal)"
        } else {
            "INCOMING (theirs)"
        },
        lines: &mv.theirs,
        scroll: mv.theirs_scroll,
        side: Some(CheckSide::Incoming),
        regions: mv
            .conflicts
            .iter()
            .enumerate()
            .map(|(i, c)| region(c.theirs_start, c.theirs.len(), i, checked_inc(c.state)))
            .collect(),
        tint: theme.ui(Color::Rgb(0x16, 0x2b, 0x44)),
        active_tint: theme.ui(Color::Rgb(0x1f, 0x41, 0x66)),
    });

    let panes_top = inner.y + 1;
    let panes_h = top_h.saturating_sub(1);
    let n = panes.len() as u16;
    let stacked = inner.width < 72;
    let mut rects: Vec<Rect> = Vec::new();
    if stacked {
        // Vertical stack: each pane gets an equal share of the rows.
        let share = panes_h / n;
        for i in 0..n {
            rects.push(Rect {
                x: inner.x,
                y: panes_top + i * share,
                width: inner.width,
                height: if i == n - 1 {
                    panes_h - share * (n - 1)
                } else {
                    share
                },
            });
        }
    } else {
        // Columns with a 1-cell seam between neighbours.
        let w = (inner.width - (n - 1)) / n;
        let mut x = inner.x;
        for i in 0..n {
            let width = if i == n - 1 {
                inner.x + inner.width - x
            } else {
                w
            };
            rects.push(Rect {
                x,
                y: panes_top,
                width,
                height: panes_h,
            });
            x += w;
            if i != n - 1 {
                for y in panes_top..panes_top + panes_h {
                    buf[(x, y)].set_symbol("\u{2502}");
                    buf[(x, y)]
                        .set_style(Style::default().fg(theme.ui(Color::Rgb(0x3a, 0x42, 0x52))));
                }
                x += 1;
            }
        }
    }

    let title_style = Style::default()
        .fg(theme.ui(Color::Rgb(0xc8, 0xd0, 0xdc)))
        .bg(theme.ui(Color::Rgb(0x20, 0x24, 0x2c)))
        .add_modifier(Modifier::BOLD);
    let text_style = Style::default().fg(theme.ui(Color::Rgb(0xb6, 0xbd, 0xc8)));
    let gutter = 4u16; // "[x] " on a region's first row
    for (pane, rect) in panes.iter().zip(&rects) {
        if rect.height < 2 || rect.width < gutter + 4 {
            continue;
        }
        for x in rect.x..rect.x + rect.width {
            buf[(x, rect.y)].set_style(title_style);
            buf[(x, rect.y)].set_symbol(" ");
        }
        buf.set_stringn(
            rect.x + 1,
            rect.y,
            pane.title,
            rect.width.saturating_sub(1) as usize,
            title_style,
        );
        let body_h = (rect.height - 1) as usize;
        let text_w = (rect.width - gutter) as usize;
        // A side pane puts a row of accept buttons above each conflict
        // (#1169), VS Code's merge editor CodeLens, so the lines below it
        // move down a row. An empty side (a deletion) still gets its row. A
        // pane too short to spare the row keeps only its checkboxes, rather
        // than pushing the conflict itself out of sight.
        let mut idx = pane.scroll;
        let mut buttons_drawn: Vec<usize> = Vec::new();
        let button_rows = body_h >= MERGE_BUTTON_ROW_MIN_BODY;
        for vis in 0..body_h {
            let y = rect.y + 1 + vis as u16;
            let buttons = pane.side.filter(|_| button_rows).and_then(|side| {
                pane.regions
                    .iter()
                    .find(|(start, _, ci, _)| *start == idx && !buttons_drawn.contains(ci))
                    .map(|&(_, _, ci, _)| (side, ci))
            });
            if let Some((side, ci)) = buttons {
                buttons_drawn.push(ci);
                let tint = if ci == mv.active {
                    pane.active_tint
                } else {
                    pane.tint
                };
                for x in rect.x..rect.x + rect.width {
                    buf[(x, y)].set_style(text_style.bg(tint));
                    buf[(x, y)].set_symbol(" ");
                }
                let state = mv.conflicts[ci].state;
                let both = matches!(state, ConflictState::Both | ConflictState::BothReverse);
                let (own, own_state) = match side {
                    CheckSide::Current => (
                        AcceptChip::new("Accept Current", "Current", ACCEPT_CURRENT_FILL)
                            .ticked(state == ConflictState::Current),
                        ConflictState::Current,
                    ),
                    CheckSide::Incoming => (
                        AcceptChip::new("Accept Incoming", "Incoming", ACCEPT_INCOMING_FILL)
                            .ticked(state == ConflictState::Incoming),
                        ConflictState::Incoming,
                    ),
                };
                let chips = [
                    own,
                    AcceptChip::new("Accept Both", "Both", ACCEPT_BOTH_FILL).ticked(both),
                ];
                let states = [own_state, ConflictState::Both];
                for (i, xs) in
                    paint_accept_chips(buf, &chips, rect.x + 1, rect.x + rect.width, y, theme)
                {
                    mv.action_spans.push((y, xs, ci, states[i]));
                }
                continue;
            }
            if idx >= pane.lines.len() {
                break;
            }
            let in_region = pane
                .regions
                .iter()
                .find(|(start, len, _, _)| *len > 0 && idx >= *start && idx < *start + *len);
            let style = match in_region {
                Some(&(_, _, ci, _)) if ci == mv.active => text_style.bg(pane.active_tint),
                Some(_) => text_style.bg(pane.tint),
                None => text_style,
            };
            if in_region.is_some() {
                for x in rect.x..rect.x + rect.width {
                    buf[(x, y)].set_style(style);
                    buf[(x, y)].set_symbol(" ");
                }
            }
            if let Some(&(start, _, ci, checked)) = in_region
                && idx == start
                && let Some(side) = pane.side
            {
                let mark = if checked { "[x]" } else { "[ ]" };
                buf.set_stringn(rect.x, y, mark, 3, style.add_modifier(Modifier::BOLD));
                mv.check_spans.push((y, rect.x..rect.x + 3, ci, side));
            }
            buf.set_stringn(
                rect.x + gutter,
                y,
                blank_tabs(&pane.lines[idx]),
                text_w,
                style,
            );
            idx += 1;
        }
    }

    Rect {
        x: inner.x,
        y: sep_y + 1,
        width: inner.width,
        height: inner.height - top_h - 1,
    }
}

/// `text` from char `skip` on, cut and space-padded to exactly `width`
/// screen cells for one side of the side-by-side diff. A double-width (CJK,
/// emoji) char takes two cells, and one that would straddle the edge is left
/// out, so the text never runs over the seam into the other column. A tab
/// takes its blank cell ([`blank_tabs`]).
pub(super) fn clip_pad_cells(text: &str, skip: usize, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let from = byte_index_of_char(text, skip);
    for (c, w) in char_cells_from(&text[from..], cells_from(&text[..from], 0)) {
        if used + w > width {
            break;
        }
        match c {
            '\t' => out.extend(std::iter::repeat_n(' ', w)),
            _ => out.push(c),
        }
        used += w;
    }
    out.extend(std::iter::repeat_n(' ', width - used));
    out
}

/// Lifts the inks laid on one diff fill (a changed row's tint, or its
/// changed characters') so each reads at 4.5:1 on a `surfaces` theme
/// ([`crate::widgets::surface::legible_ink`]). It remembers the last ink
/// it lifted, so a run of cells in one colour costs one contrast check,
/// not one per cell. Without tones (a boxed theme, an unchanged row) it
/// hands every ink back untouched.
pub(super) struct DiffInkLift {
    tones: Option<crate::theme::Tones>,
    bg: (u8, u8, u8),
    last: Option<(Color, Color)>,
}

impl DiffInkLift {
    /// A lift onto fill `bg` with `legible`'s tones; `None`, or a fill
    /// that is not an RGB colour, lifts nothing.
    pub(super) fn new(legible: Option<crate::theme::Tones>, bg: Color) -> Self {
        let (tones, bg) = match (legible, bg) {
            (Some(t), Color::Rgb(r, g, b)) => (Some(t), (r, g, b)),
            _ => (None, (0, 0, 0)),
        };
        Self {
            tones,
            bg,
            last: None,
        }
    }

    /// `fg` as it must be drawn on the fill to read.
    pub(super) fn ink(&mut self, fg: Color) -> Color {
        let (Some(t), Color::Rgb(r, g, b)) = (self.tones, fg) else {
            return fg;
        };
        if let Some((from, to)) = self.last
            && from == fg
        {
            return to;
        }
        let to =
            crate::gradient::rgb_color(crate::widgets::surface::legible_ink((r, g, b), self.bg, t));
        self.last = Some((fg, to));
        to
    }
}

/// Paint the changed characters `range` (char indices) of a diff line
/// drawn at `text_x` from char `skip`, `width` cells wide, in `bg` (#1351).
/// Cells follow display width, so a wide character before the change does
/// not shift the mark (#1248). A range wholly past either edge puts a `›`
/// or `‹` on that edge in `bg` instead, so a change off-screen still shows.
/// With `legible` (a `surfaces` theme) an ink that would not read on the
/// brighter `bg`, the code's or the edge flag's, is lifted until it does.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_intraline_range(
    buf: &mut Buffer,
    text_x: u16,
    y: u16,
    width: u16,
    text: &str,
    skip: usize,
    (start, end): (usize, usize),
    bg: Color,
    fg: Color,
    legible: Option<crate::theme::Tones>,
) {
    if start >= end || width == 0 {
        return;
    }
    let mut lift = DiffInkLift::new(legible, bg);
    let edge = Style::default()
        .fg(lift.ink(fg))
        .bg(bg)
        .add_modifier(Modifier::BOLD);
    if end <= skip {
        buf.set_string(text_x, y, "\u{2039}", edge);
        return;
    }
    use unicode_segmentation::UnicodeSegmentation;
    let mut cell = 0u16;
    let mut painted = false;
    let from = byte_index_of_char(text, skip);
    let mut col = cells_from(&text[..from], 0);
    let mut i = skip;
    // Cluster by cluster, as the text is drawn: a change to any character of
    // one (`👍🏻` to `👍🏽` changes only the skin tone) marks the cells the
    // whole cluster takes.
    for cluster in text[from..].graphemes(true) {
        let w = cluster_cells_at(cluster, col);
        let n = cluster.chars().count();
        col += w;
        let w = w as u16;
        if cell + w > width {
            break;
        }
        if start < i + n && i < end {
            for dx in 0..w {
                let slot = &mut buf[(text_x + cell + dx, y)];
                let ink = lift.ink(slot.fg);
                slot.set_bg(bg).set_fg(ink);
            }
            painted = true;
        }
        cell += w;
        i += n;
    }
    if !painted {
        buf.set_string(text_x + width - 1, y, "\u{203a}", edge);
    }
}

/// Recolour one diff line drawn at `text_x` from char `skip`, `width` cells
/// wide, in its syntax colours (#2020): each character takes its span's
/// foreground and weight, and keeps the row's background, which is what
/// marks it removed, added or unchanged. Cells follow display width, as
/// [`clip_pad_cells`] lays them down. On a changed row of a `surfaces`
/// theme `lift` raises a colour that would not read on the row's tint.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_diff_syntax(
    buf: &mut Buffer,
    text_x: u16,
    y: u16,
    width: u16,
    text: &str,
    skip: usize,
    spans: &[HiSpan],
    mut lift: DiffInkLift,
) {
    if spans.is_empty() || width == 0 {
        return;
    }
    let mut cell = 0u16;
    let mut next = 0;
    let from = byte_index_of_char(text, skip);
    let cells = char_cells_from(&text[from..], cells_from(&text[..from], 0));
    for ((byte, _), (_, w)) in text[from..].char_indices().zip(cells) {
        let byte = from + byte;
        // Spans arrive in order and do not overlap.
        while spans.get(next).is_some_and(|s| s.range().end <= byte) {
            next += 1;
        }
        let w = w as u16;
        if cell + w > width {
            break;
        }
        if let Some(span) = spans.get(next).filter(|s| s.range().contains(&byte)) {
            let style = Style {
                bg: None,
                fg: span.style.fg.map(|fg| lift.ink(fg)),
                ..span.style
            };
            for dx in 0..w {
                buf[(text_x + cell + dx, y)].set_style(style);
            }
        }
        cell += w;
    }
}

/// Blend shares of the red (removed) and the green (added) a `surfaces`
/// diff row is tinted with over the canvas, and the stronger shares its
/// changed characters take. On Croft Loch's black a row lands near 1.6:1
/// against the canvas, so a changed line is plain at a glance without
/// shouting, and its changed characters a further 1.6:1 against the row,
/// so a one-character edit is found without hunting. Croft's red and green
/// carry about the same luminance, so equal shares give the two sides the
/// same weight.
pub(super) const DIFF_ROW_TINT: (f32, f32) = (0.32, 0.32);

pub(super) const DIFF_CHANGE_TINT: (f32, f32) = (0.53, 0.53);

/// How far a `surfaces` diff tint's hue is greyed toward the body ink
/// before it is laid over the canvas: at the strength a row needs to be
/// seen, the git red and green straight would read as brick and emerald;
/// a fifth of grey keeps them plainly red and green but calm.
pub(super) const DIFF_TINT_GREY: f32 = 0.2;

/// A `surfaces` diff fill: `hue`, greyed by [`DIFF_TINT_GREY`], laid
/// `share` of the way over the canvas.
pub(super) fn diff_tint(t: crate::theme::Tones, hue: (u8, u8, u8), share: f32) -> Color {
    use crate::gradient::{lerp_rgb, rgb_color};
    let calm = lerp_rgb(hue, t.text, DIFF_TINT_GREY);
    rgb_color(lerp_rgb(t.canvas, calm, share))
}

/// The [`DiffInks`] for `theme`.
pub(super) fn diff_inks(theme: crate::theme::Theme) -> DiffInks {
    use crate::gradient::{lerp_rgb, rgb_color};
    let Some(t) = crate::theme::tones(theme) else {
        let removed_bg = theme.ui(Color::Rgb(0x4a, 0x1f, 0x1f));
        let removed_fg = theme.ui(Color::Rgb(0xff, 0xb3, 0xb3));
        let added_bg = theme.ui(Color::Rgb(0x1f, 0x42, 0x2a));
        let added_fg = theme.ui(Color::Rgb(0xb6, 0xee, 0xc4));
        let (rr, rg, rb) = crate::widgets::diff::INTRALINE_REMOVED_BG;
        let (ar, ag, ab) = crate::widgets::diff::INTRALINE_ADDED_BG;
        return DiffInks {
            removed_bg,
            added_bg,
            removed_fg,
            added_fg,
            equal_fg: theme.ui(Color::Rgb(0xc5, 0xcd, 0xd9)),
            removed_sign: removed_fg,
            added_sign: added_fg,
            sign_modifier: Modifier::BOLD,
            gutter_fg: theme.ui(Color::Rgb(0x6c, 0x7d, 0x9c)),
            changed_gutter_fg: theme.ui(Color::Rgb(0x6c, 0x7d, 0x9c)),
            intraline_removed: theme.ui(Color::Rgb(rr, rg, rb)),
            intraline_added: theme.ui(Color::Rgb(ar, ag, ab)),
            filler_removed: removed_bg,
            filler_added: added_bg,
            hatch: None,
            seam: ("\u{2502}", theme.ui(Color::Rgb(0x3a, 0x42, 0x52))),
            legible: None,
        };
    };
    let rgb = |c: Color| match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => t.text,
    };
    let (red, green) = (rgb(theme.git_deleted()), rgb(theme.git_added()));
    DiffInks {
        removed_bg: diff_tint(t, red, DIFF_ROW_TINT.0),
        added_bg: diff_tint(t, green, DIFF_ROW_TINT.1),
        removed_fg: rgb_color(lerp_rgb(t.text, red, 0.3)),
        added_fg: rgb_color(lerp_rgb(t.text, green, 0.3)),
        equal_fg: t.text(),
        removed_sign: rgb_color(red),
        added_sign: rgb_color(green),
        sign_modifier: Modifier::empty(),
        gutter_fg: t.faint(),
        changed_gutter_fg: t.muted(),
        intraline_removed: diff_tint(t, red, DIFF_CHANGE_TINT.0),
        intraline_added: diff_tint(t, green, DIFF_CHANGE_TINT.1),
        filler_removed: t.canvas(),
        filler_added: t.canvas(),
        hatch: Some(("\u{2571}", rgb_color(lerp_rgb(t.canvas, t.faint, 0.34)))),
        seam: ("\u{258f}", t.hairline()),
        legible: Some(t),
    }
}

/// Hatch the blank side of an inserted or deleted line, cells `x0..x1` of
/// row `y`, when the theme hatches filler (VS Code's diagonal fill).
pub(super) fn paint_diff_filler(buf: &mut Buffer, x0: u16, x1: u16, y: u16, inks: &DiffInks) {
    let Some((glyph, fg)) = inks.hatch else {
        return;
    };
    for x in x0..x1 {
        buf[(x, y)].set_symbol(glyph).set_fg(fg);
    }
}

/// A file label in a diff header split into the file's name and the
/// qualifier after it (`main.rs (HEAD)` is `main.rs` and ` (HEAD)`), which
/// a `surfaces` header mutes.
/// 把 `text` 中已知 commit 短 hash 的字符范围换算为自 `text_x` 起的屏幕格
/// 范围并记入 `diff.commit_hover_regions`，超过 `max_x` 的部分裁掉。匹配
/// 要求短 hash 前后不是 ASCII 字母数字，避免把文件名中碰巧相同的片段当成
/// commit 号。
fn record_commit_hover_regions(
    diff: &mut crate::widgets::diff::DiffData,
    text: &str,
    text_x: u16,
    max_x: u16,
    y: u16,
) {
    if diff.commit_infos.is_empty() || max_x <= text_x {
        return;
    }
    for info in &diff.commit_infos {
        let short = info.short.as_str();
        if short.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(rel) = text[from..].find(short) {
            let start = from + rel;
            let end = start + short.len();
            let before_ok = text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            let after_ok = text[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            if before_ok && after_ok {
                let start_cell = unicode_width::UnicodeWidthStr::width(&text[..start]) as u16;
                let width = unicode_width::UnicodeWidthStr::width(short) as u16;
                let x = text_x.saturating_add(start_cell);
                let right = x.saturating_add(width).min(max_x);
                if right > x {
                    diff.commit_hover_regions.push((
                        info.short.clone(),
                        Rect {
                            x,
                            y,
                            width: right - x,
                            height: 1,
                        },
                    ));
                }
            }
            from = end.max(start + 1);
        }
    }
}

pub(super) fn split_diff_label(label: &str) -> (&str, &str) {
    if let Some(i) = label.rfind(" (")
        && label.ends_with(')')
        && i > 0
    {
        return label.split_at(i);
    }
    if let Some(i) = label.rfind(" @ ")
        && i > 0
    {
        return label.split_at(i);
    }
    (label, "")
}

/// The notes a diff header adds after the file names: the lenses it is
/// seen through and what it could not do, each of which a reader must be
/// told about (a hidden change must never read as an absent one).
pub(super) fn diff_header_notes(diff: &crate::widgets::diff::DiffData) -> Vec<String> {
    let mut notes = Vec::new();
    if diff.bytes_differ_but_lines_equal {
        notes.push(String::from(
            "whitespace-only change (trailing newline / CRLF / BOM) \u{2014} no line-level diff",
        ));
    }
    if diff.ws_mode != crate::widgets::diff::DiffWhitespace::Off {
        notes.push(format!("ignoring whitespace: {}", diff.ws_mode.label()));
    }
    if diff.group_by_seat {
        notes.push(format!("by seat: {}", diff.seat_summary()));
    }
    if diff.coarse {
        notes.push(String::from("large change: diff stopped early"));
    }
    if diff.right_is_unsaved {
        notes.push(String::from("modified"));
    }
    notes
}

/// The diff header on a `surfaces` theme: the chrome tone instead of the
/// teal band, and the type ramp instead of one bold white line. Each side's
/// file name sits over its own column's code (the current side's in the
/// strong ink, the other in body text), a qualifier like `(HEAD)` muted,
/// `↔` faint on the seam between them, and the notes muted after; on a pane
/// too narrow for two columns, or a diff with one side, they run on from
/// the left. The text stops short of the `↗` open-file, `◧ ◨` compare,
/// `↶ ↷` history and `↑ ↓` nav buttons, which are muted at rest (history
/// glyphs faint with nothing to undo/redo), and strong on a faint chip under
/// the pointer. `show_compare` adds the two working-tree compare icons left
/// of the history pair when the pane is wide enough; `show_open` adds the
/// working-tree open-file icon left of them. Returns the buttons' hit rects
/// in `(prev, next, undo, redo, compare_left, compare_right, open_file)`
/// order, the same cells the boxed header gives them.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_surface_diff_header(
    buf: &mut Buffer,
    inner: Rect,
    t: crate::theme::Tones,
    left: &str,
    right: Option<&str>,
    notes: &[String],
    columns: Option<(u16, u16, u16)>,
    pointer: Option<(u16, u16)>,
    history_ready: (bool, bool),
    show_compare: bool,
    show_open: bool,
) -> (Rect, Rect, Rect, Rect, Rect, Rect, Rect, Rect) {
    let y = inner.y;
    let chrome = t.chrome();
    buf.set_style(
        Rect { height: 1, ..inner },
        Style::default().bg(chrome).fg(t.text()),
    );
    for x in inner.x..inner.right() {
        buf[(x, y)].set_symbol(" ");
    }
    let (prev, next, undo, redo, compare_left, compare_right, open_file) =
        paint_diff_header_buttons(inner, chrome, buf, history_ready, show_compare, show_open);
    // The header's text stops a cell before the leftmost button strip.
    let text_end = if open_file.width > 0 {
        open_file.x.saturating_sub(2)
    } else if compare_left.width > 0 {
        compare_left.x.saturating_sub(2)
    } else if undo.width > 0 {
        undo.x.saturating_sub(2)
    } else if prev.width > 0 {
        prev.x.saturating_sub(2)
    } else {
        inner.right()
    };
    let ink = |fg: Color| Style::default().fg(fg).bg(chrome);
    let label = |name: &str, strong: bool| {
        let (file, qualifier) = split_diff_label(name);
        vec![
            Span::styled(
                file.to_string(),
                ink(if strong { t.strong() } else { t.text() }),
            ),
            Span::styled(qualifier.to_string(), ink(t.muted())),
        ]
    };
    let mut tail: Vec<Span> = Vec::new();
    for note in notes {
        tail.push(Span::styled("  \u{b7}  ", ink(t.faint())));
        tail.push(Span::styled(note.clone(), ink(t.muted())));
    }
    // `end` clips a span run before the next column's content (the seam's
    // `↔` for the left label, the arrow strip for the right one), so a long
    // filename or a dragged-in narrow column can never spill into its
    // neighbour's half of the header.
    let put = |buf: &mut Buffer, x: u16, end: u16, spans: Vec<Span>| {
        let end = end.min(text_end);
        if x < end {
            buf.set_line(x, y, &Line::from(spans), end - x);
        }
    };
    let mut swap = Rect::default();
    match (right, columns) {
        (Some(right), Some((l_text_x, seam_x, r_text_x))) => {
            put(buf, l_text_x, seam_x, label(left, false));
            put(
                buf,
                seam_x,
                seam_x.saturating_add(1),
                vec![Span::styled("\u{2194}", ink(t.faint()))],
            );
            if seam_x < text_end {
                swap = Rect {
                    x: seam_x,
                    y,
                    width: 1,
                    height: 1,
                };
            }
            let mut spans = label(right, true);
            spans.extend(tail);
            // When the right column starts past the arrow strip, `put`
            // omits its label rather than painting over the arrows.
            put(buf, r_text_x, text_end, spans);
        }
        (Some(right), None) => {
            let swap_x = (inner.x + 1)
                .saturating_add(unicode_width::UnicodeWidthStr::width(left) as u16)
                .saturating_add(2);
            if swap_x < text_end {
                swap = Rect {
                    x: swap_x,
                    y,
                    width: 1,
                    height: 1,
                };
            }
            let mut spans = label(left, false);
            spans.push(Span::styled("  \u{2194}  ", ink(t.faint())));
            spans.extend(label(right, true));
            spans.extend(tail);
            put(buf, inner.x + 1, text_end, spans);
        }
        (None, _) => {
            let mut spans = label(left, true);
            spans.extend(tail);
            put(buf, inner.x + 1, text_end, spans);
        }
    }
    for (button, ready) in [
        (open_file, true),
        (compare_left, true),
        (compare_right, true),
        (prev, true),
        (next, true),
        (undo, history_ready.0),
        (redo, history_ready.1),
    ] {
        if button.width == 0 {
            continue;
        }
        let hovered = pointer == Some((button.x, button.y));
        let style = if hovered {
            Style::default().fg(t.strong()).bg(t.hover_on(t.chrome))
        } else if ready {
            Style::default().fg(t.muted()).bg(chrome)
        } else {
            Style::default().fg(t.faint()).bg(chrome)
        };
        let cell = &mut buf[(button.x, button.y)];
        cell.set_style(style);
        cell.modifier.remove(Modifier::BOLD);
    }
    // 中间 `↔` 可点击交换左右：hover 时与标题按钮一样高亮。
    if swap.width > 0 && pointer == Some((swap.x, swap.y)) {
        let cell = &mut buf[(swap.x, swap.y)];
        cell.set_style(Style::default().fg(t.strong()).bg(t.hover_on(t.chrome)));
    }
    (
        prev,
        next,
        undo,
        redo,
        compare_left,
        compare_right,
        open_file,
        swap,
    )
}

/// One hint in the surface diff footer: its full `(keys, words)` form,
/// an optional compact form used when a narrow row cannot fit the full one,
/// and (on the leading jump hint) a merged form used when the leading pair
/// cannot both fit even compact.
#[derive(Clone, Copy)]
pub(super) struct DiffFooterHint {
    keys: &'static str,
    words: &'static str,
    compact: Option<(&'static str, &'static str)>,
    merged: Option<(&'static str, &'static str)>,
}

impl DiffFooterHint {
    pub(super) const fn full(keys: &'static str, words: &'static str) -> Self {
        Self {
            keys,
            words,
            compact: None,
            merged: None,
        }
    }

    pub(super) const fn with_compact(
        keys: &'static str,
        words: &'static str,
        compact_keys: &'static str,
        compact_words: &'static str,
    ) -> Self {
        Self {
            keys,
            words,
            compact: Some((compact_keys, compact_words)),
            merged: None,
        }
    }

    /// The combined form of this hint with the following compact-capable
    /// hint, used by the footer when the two cannot fit side by side.
    pub(super) const fn with_merged(mut self, keys: &'static str, words: &'static str) -> Self {
        self.merged = Some((keys, words));
        self
    }
}

/// The diff footer on a `surfaces` theme: muted text on the chrome tone,
/// not a raised grey band, with key names as keycaps. `position` leads;
/// each hint follows whole while the row has room for it, falling back to
/// its compact form when the full form does not fit. The leading pair of
/// compact-capable hints are the two hunk-jump directions: when their full
/// forms do not both fit, both switch to compact together; when even the
/// compact pair does not fit, they merge into the leading hint's `merged`
/// form supplied by the caller, so a narrow footer keeps both directions
/// instead of showing one and dropping the other. If even that merged form
/// does not fit, no secondary hint is drawn without the jump pair. Hints
/// are never cut mid-word.
pub(super) fn paint_surface_diff_footer(
    buf: &mut Buffer,
    row: Rect,
    t: crate::theme::Tones,
    position: &str,
    hints: &[DiffFooterHint],
    right: &str,
) {
    let chrome = t.chrome();
    buf.set_style(row, Style::default().bg(chrome));
    for x in row.left()..row.right() {
        buf[(x, row.y)].set_symbol(" ");
    }
    let muted = Style::default().fg(t.muted()).bg(chrome);
    // The hunk counter stays at the row's right edge, with a one-cell
    // margin like the leading position. Hints that would run into it are
    // dropped rather than painted over it.
    let tail = if right.is_empty() {
        String::new()
    } else {
        format!("{right} ")
    };
    let tail_w = unicode_width::UnicodeWidthStr::width(tail.as_str());
    let row_w = usize::from(row.width);
    let (limit, tail_x) = if tail_w + 1 < row_w {
        (row_w - tail_w - 1, Some(row.x + (row_w - tail_w) as u16))
    } else {
        (row_w, None)
    };
    let full_gap = "   ";
    let compact_gap = " ";
    let build = |keys: &str, words: &str, gap: &str| {
        let mut hint = vec![Span::styled(gap.to_string(), muted)];
        if !keys.is_empty() {
            hint.extend(crate::widgets::surface::keycap_spans(
                keys, t, chrome, false,
            ));
        }
        if !words.is_empty() {
            hint.push(Span::styled(format!(" {words}"), muted));
        }
        hint
    };
    let width_of = |keys: &str, words: &str, gap: &str| -> usize {
        build(keys, words, gap).iter().map(|s| s.width()).sum()
    };
    let mut spans = vec![Span::styled(format!(" {position}"), muted)];
    let mut used: usize = spans.iter().map(|s| s.width()).sum();
    let jump_pair = hints.len() >= 2
        && hints[0].compact.is_some()
        && hints[1].compact.is_some()
        && hints[0].merged.is_some();
    let jump_compact = jump_pair
        && used
            + width_of(hints[0].keys, hints[0].words, full_gap)
            + width_of(hints[1].keys, hints[1].words, full_gap)
            > limit;
    let jump_merged = jump_compact && {
        let (k0, w0) = hints[0].compact.unwrap();
        let (k1, w1) = hints[1].compact.unwrap();
        used + width_of(k0, w0, compact_gap) + width_of(k1, w1, compact_gap) > limit
    };
    let start = if jump_merged {
        // Even the two compact forms do not fit together: draw the single
        // merged form supplied by the leading jump hint.
        let (keys, words) = hints[0].merged.unwrap();
        let merged = build(keys, words, compact_gap);
        let w: usize = merged.iter().map(|s| s.width()).sum();
        if used + w <= limit {
            used += w;
            spans.extend(merged);
            2
        } else {
            // The primary jump pair does not fit even merged: stop here so
            // lower-priority hints never appear without it.
            hints.len()
        }
    } else {
        0
    };
    for (i, hint) in hints.iter().enumerate().skip(start) {
        let mut forms: Vec<(&str, &str, &str)> = Vec::with_capacity(2);
        if jump_compact && i < 2 {
            if let Some((keys, words)) = hint.compact {
                forms.push((keys, words, compact_gap));
            }
        } else {
            forms.push((hint.keys, hint.words, full_gap));
            if let Some((keys, words)) = hint.compact {
                forms.push((keys, words, compact_gap));
            }
        }
        let mut placed = false;
        for (keys, words, gap) in forms {
            let hint = build(keys, words, gap);
            let w: usize = hint.iter().map(|s| s.width()).sum();
            if used + w <= limit {
                used += w;
                spans.extend(hint);
                placed = true;
                break;
            }
        }
        if !placed {
            break;
        }
    }
    buf.set_line(row.x, row.y, &Line::from(spans), row.width);
    if let Some(x) = tail_x {
        buf.set_string(x, row.y, &tail, muted);
    }
}

/// Paint a plain (non-surface) diff footer: `left` from the row's start,
/// clipped before the right-aligned `right` label when one fits.
fn paint_diff_footer_plain(
    buf: &mut Buffer,
    row: Rect,
    left: &str,
    right: &str,
    style: Style,
) {
    let width = usize::from(row.width);
    let tail = if right.is_empty() {
        String::new()
    } else {
        format!("{right} ")
    };
    let tail_w = unicode_width::UnicodeWidthStr::width(tail.as_str());
    let (limit, tail_x) = if tail_w + 1 < width {
        (width - tail_w - 1, Some(row.x + (width - tail_w) as u16))
    } else {
        (width, None)
    };
    buf.set_stringn(row.x, row.y, left, limit, style);
    if let Some(x) = tail_x {
        buf.set_string(x, row.y, &tail, style);
    }
}

/// Row/column geometry shared by the diff renderer, mouse hit-test, caret
/// placement and the diff Vim viewport, so all four agree on where a diff's
/// body, gutters and text columns land.
#[derive(Clone, Copy, Debug)]
pub struct DiffGeometry {
    pub body_top: u16,
    pub body_height: u16,
    pub half: u16,
    pub seam_x: u16,
    pub left_gutter: u16,
    pub left_sign_x: u16,
    pub left_text_x: u16,
    pub left_text_w: u16,
    pub right_gutter: u16,
    pub right_sign_x: u16,
    pub right_text_x: u16,
    pub right_text_w: u16,
    pub unified_sign_x: u16,
    pub unified_text_x: u16,
    pub unified_text_w: u16,
}

pub fn diff_geometry(
    diff: &crate::widgets::diff::DiffData,
    inner: Rect,
) -> DiffGeometry {
    let left_gutter = diff.left_gutter_width();
    let right_gutter = diff.right_gutter_width();
    let half = diff.split_half(inner.width);
    let seam_x = inner.x + half;
    let left_sign_x = inner.x + left_gutter;
    let left_text_x = left_sign_x + 2;
    let left_text_w = half.saturating_sub(left_gutter + 2 + 1);
    let right_sign_x = inner.x + half + 1 + right_gutter;
    let right_text_x = right_sign_x + 2;
    let right_text_w = inner.width.saturating_sub(half + 1 + right_gutter + 2);
    let unified_sign_x = inner.x + left_gutter;
    let unified_text_x = unified_sign_x + 2;
    let unified_text_w = inner.width.saturating_sub(left_gutter + 2);
    DiffGeometry {
        body_top: inner.y + 1,
        body_height: inner.height.saturating_sub(2),
        half,
        seam_x,
        left_gutter,
        left_sign_x,
        left_text_x,
        left_text_w,
        right_gutter,
        right_sign_x,
        right_text_x,
        right_text_w,
        unified_sign_x,
        unified_text_x,
        unified_text_w,
    }
}

/// The diff body's viewport: visible rows plus the left and right text
/// column widths (a unified deletion view has only its left width, right is
/// 0). The row count is the raw body height; callers that need at least one
/// row clamp it themselves.
pub fn diff_viewport(
    diff: &crate::widgets::diff::DiffData,
    inner: Rect,
) -> (usize, usize, usize) {
    let geo = diff_geometry(diff, inner);
    let rows = geo.body_height as usize;
    if diff.unified {
        (rows, geo.unified_text_w as usize, 0)
    } else {
        (rows, geo.left_text_w as usize, geo.right_text_w as usize)
    }
}

/// Width of the diff's right-hand hunk overview ruler when it is shown.
pub(super) const DIFF_RULER_WIDTH: u16 = 1;

/// Whether a side-by-side diff shows the right-hand overview ruler: the
/// overview-ruler toggle is on, both columns fit beside its one column at
/// the renderer's minimum width, and the visible diff has at least one
/// change hunk to mark.
fn diff_has_ruler(
    diff: &crate::widgets::diff::DiffData,
    inner: Rect,
    overview_ruler: bool,
) -> bool {
    overview_ruler
        && !diff.unified
        && inner.height >= 3
        && inner.width >= 16 + DIFF_RULER_WIDTH
        && diff
            .display_rows()
            .iter()
            .any(|row| !matches!(row, crate::diff::DiffRow::Equal { .. }))
}

/// The part of the diff's inner rect used for the side-by-side columns:
/// `inner` minus the right-hand overview ruler when it is shown. Header and
/// footer painting still uses the full rect so their arrows/counter hug the
/// pane's edge.
pub(crate) fn diff_content_rect(
    diff: &crate::widgets::diff::DiffData,
    inner: Rect,
    overview_ruler: bool,
) -> Rect {
    if diff_has_ruler(diff, inner, overview_ruler) {
        Rect {
            width: inner.width - DIFF_RULER_WIDTH,
            ..inner
        }
    } else {
        inner
    }
}

/// The track row a hunk starting at `start` maps to in an overview ruler of
/// `track_rows` cells: its own body row when the diff fits, or a proportional
/// mapping over the whole file when the diff scrolls.
fn diff_ruler_track_row(start: usize, total: usize, track_rows: u16) -> Option<u16> {
    let track_rows = usize::from(track_rows);
    if track_rows == 0 {
        return None;
    }
    let total = total.max(1);
    let row = if total <= track_rows {
        start.min(track_rows - 1)
    } else {
        (start.saturating_mul(track_rows) / total).min(track_rows - 1)
    };
    Some(row as u16)
}

/// One column of overview-ruler markers for the diff's hunks: `(track row,
/// hunk start row)` pairs, top to bottom. A diff that fits maps each hunk to
/// its actual visible row; a scrollable diff scales the whole file onto the
/// track, matching the editor's overview ruler. Two hunks compressed into
/// one track row share that row's single tick (the first wins).
fn diff_ruler_rows(
    diff: &crate::widgets::diff::DiffData,
    track_rows: u16,
    hunk_starts: &[usize],
) -> Vec<(u16, usize)> {
    if track_rows == 0 || hunk_starts.is_empty() {
        return Vec::new();
    }
    let total = diff.rows.len().max(1);
    let mut rows: Vec<(u16, usize)> = Vec::new();
    for &start in hunk_starts {
        let Some(row) = diff_ruler_track_row(start, total, track_rows) else {
            continue;
        };
        if rows.last().is_some_and(|&(last, _)| last == row) {
            continue;
        }
        rows.push((row, start));
    }
    rows
}

/// Colour of a hunk's overview-ruler tick: hunks that remove or replace a
/// line take the git-deletion red (`Replaced` has a removed left line),
/// while insertion-only hunks take the git-addition green.
fn diff_ruler_color(
    diff: &crate::widgets::diff::DiffData,
    start: usize,
    theme: crate::theme::Theme,
) -> Color {
    use crate::diff::DiffRow;
    // A hunk start is never Equal, so it has at least one Removed/Replaced
    // or Added row; any removed line makes the tick red, an insertion-only
    // hunk is green.
    let removed = diff
        .display_rows()
        .iter()
        .skip(start)
        .take_while(|row| !matches!(row, DiffRow::Equal { .. }))
        .any(|row| matches!(row, DiffRow::Removed { .. } | DiffRow::Replaced { .. }));
    if removed {
        theme.git_deleted()
    } else {
        theme.git_added()
    }
}

/// `render_diff` 的命中区域返回值：`(prev, next, undo, redo, compare_left,
/// compare_right, open_file)` 七个标题栏按钮矩形，后接缝隙 `→` / `←` 按钮与
/// 右侧概览标尺标记的 `(rect, hunk row)` 列表。
pub(super) type DiffRenderHits = (
    Rect,
    Rect,
    Rect,
    Rect,
    Rect,
    Rect,
    Rect,
    Rect,
    Vec<(Rect, usize)>,
    Vec<(Rect, usize)>,
    Vec<(Rect, usize)>,
);

/// Returns the hit-test rects of the header buttons in `(prev, next, undo,
/// redo, compare_left, compare_right, open_file)` order, plus the seam's `→`
/// revert-block buttons and `←` overwrite-left buttons as `(rect, hunk row)`
/// pairs for the visible hunks, plus the right-hand overview ruler's hunk
/// markers as `(rect, hunk row)` pairs. A rect is `Rect::default()` when the
/// header was too narrow to allocate it. `pointer` is the screen cell under
/// the mouse, which lifts a button (and the hint, seam button or ruler
/// marker) under it. `hunk_hints` is `(left_to_right, right_to_left)`: each
/// true advertises that Alt overwrite-hunk chord in the footer for a
/// direction the diff supports, independent of Vim mode. `history_ready` is
/// `(can_undo, can_redo)` for the header's `↶ ↷` buttons. `overview_ruler`
/// gates the right-hand hunk marker lane (the editor's View: Toggle Overview
/// Ruler).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_diff(
    diff: &mut crate::widgets::diff::DiffData,
    inner: Rect,
    buf: &mut Buffer,
    bg: Color,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
    hunk_hints: (bool, bool),
    history_ready: (bool, bool),
    overview_ruler: bool,
) -> DiffRenderHits {
    use crate::diff::DiffRow;
    // 每帧重新计算标题栏中 commit 短号的屏幕命中区域（悬停 tips 用）。
    diff.commit_hover_regions.clear();
    // Background fill so the diff sits on a clean canvas (see [`canvas_bg`]).
    let bg_style = Style::default().bg(bg);
    for y in inner.y..inner.y + inner.height {
        for x in inner.x..inner.x + inner.width {
            buf[(x, y)].set_style(bg_style);
            buf[(x, y)].set_symbol(" ");
        }
    }
    if inner.height < 3 || inner.width < 16 {
        return (
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }
    // A small diff colours in this frame; a large one paints plain now and
    // takes its colours when `poll_highlights` lands them.
    diff.colour_syntax(Some(HIGHLIGHT_INLINE_BUDGET));
    if diff.unified {
        let (prev, next, undo, redo, compare_left, compare_right, open_file, swap_button) =
            render_unified_deletion(diff, inner, buf, bg, theme, pointer, history_ready);
        return (
            prev,
            next,
            undo,
            redo,
            compare_left,
            compare_right,
            open_file,
            swap_button,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }
    // The side-by-side columns give up the rightmost column to the hunk
    // overview ruler; the header and footer keep the full width.
    let content = diff_content_rect(diff, inner, overview_ruler);
    let ruler_x = (content.width < inner.width).then(|| inner.x + content.width);
    let content_right = content.right();
    let left_name = diff.left_title.clone().unwrap_or_else(|| {
        diff.left_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| diff.left_path.display().to_string())
    });
    let right_is_real = diff.right_path != std::path::Path::new("/dev/null")
        && !diff.right_path.as_os_str().is_empty();
    let right_name = if let Some(title) = diff.right_title.as_ref() {
        Some(title.clone())
    } else if right_is_real {
        Some(
            diff.right_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| diff.right_path.display().to_string()),
        )
    } else {
        None
    };
    // Two columns split exactly down the middle of the content rect. Each
    // column has a small line-number gutter on its left and a 1-cell sign
    // column showing -, +, or space.
    let geo = diff_geometry(diff, content);
    let half = geo.half;
    let l_gutter = geo.left_gutter;
    let r_gutter = geo.right_gutter;
    // Per-column layout: gutter + sign + content.
    let l_x = inner.x;
    let l_sign_x = geo.left_sign_x;
    let l_text_x = geo.left_text_x;
    let l_text_w = geo.left_text_w;
    let r_x = inner.x + half + 1;
    let r_sign_x = geo.right_sign_x;
    let r_text_x = geo.right_text_x;
    let r_text_w = geo.right_text_w;
    let seam_x = geo.seam_x;
    let inks = diff_inks(theme);
    let tones = crate::theme::tones(theme);
    let show_compare = diff.shows_working_compare_buttons();
    let show_open = diff.shows_working_open_button();
    let columns = (half >= 8).then_some((l_text_x, seam_x, r_text_x));

    let (
        prev_arrow,
        next_arrow,
        undo_button,
        redo_button,
        compare_left_button,
        compare_right_button,
        open_file_button,
        swap_button,
    ) = if let Some(t) = tones {
        paint_surface_diff_header(
            buf,
            inner,
            t,
            &left_name,
            right_name.as_deref(),
            &diff_header_notes(diff),
            columns,
            pointer,
            history_ready,
            show_compare,
            show_open,
        )
    } else {
        let header = match (&right_name, diff.bytes_differ_but_lines_equal) {
            (Some(r), true) => format!(
                " diff: {left_name}  \u{2194}  {r}   \u{2022} whitespace-only change (trailing newline / CRLF / BOM) — no line-level diff "
            ),
            (Some(r), false) => format!(" diff: {left_name}  \u{2194}  {r} "),
            // Synthetic git-diff text view: no real right-side path, so the
            // header reads as the diff command instead of trailing "↔ null".
            (None, _) => format!(" {left_name} "),
        };
        // Ignore-whitespace is a lens over the real diff, so say so in the header:
        // a reader must never mistake a hidden change for an absent one.
        let header = match diff.ws_mode {
            crate::widgets::diff::DiffWhitespace::Off => header,
            mode => format!("{header}\u{2022} ignoring whitespace: {} ", mode.label()),
        };
        // Same reason as the whitespace lens: a reader seeing coloured bars must
        // be told what they mean and who is in them (#349).
        let header = if diff.group_by_seat {
            format!("{header}\u{2022} by seat: {} ", diff.seat_summary())
        } else {
            header
        };
        let header = if diff.coarse {
            format!("{header}\u{2022} large change: diff stopped early ")
        } else {
            header
        };
        let header = if diff.right_is_unsaved {
            format!("{header}\u{2022} modified ")
        } else {
            header
        };
        let head_bg = if diff.bytes_differ_but_lines_equal {
            theme.ui(Color::Rgb(0x8a, 0x4a, 0x10))
        } else {
            theme.ui(Color::Rgb(0x09, 0x4d, 0x77))
        };
        let head_style = Style::default()
            .fg(Color::White)
            .bg(head_bg)
            .add_modifier(Modifier::BOLD);
        for x in inner.x..inner.x + inner.width {
            buf[(x, inner.y)].set_style(head_style);
            buf[(x, inner.y)].set_symbol(" ");
        }
        buf.set_string(inner.x, inner.y, &header, head_style);
        let buttons =
            paint_diff_header_buttons(inner, head_bg, buf, history_ready, show_compare, show_open);
        let text_end = if buttons.6.width > 0 {
            buttons.6.x.saturating_sub(2)
        } else if buttons.4.width > 0 {
            buttons.4.x.saturating_sub(2)
        } else if buttons.2.width > 0 {
            buttons.2.x.saturating_sub(2)
        } else if buttons.0.width > 0 {
            buttons.0.x.saturating_sub(2)
        } else {
            inner.right()
        };
        let swap_x = inner
            .x
            .saturating_add(7)
            .saturating_add(unicode_width::UnicodeWidthStr::width(left_name.as_str()) as u16)
            .saturating_add(2);
        let swap = if right_name.is_some() && swap_x < text_end {
            Rect {
                x: swap_x,
                y: inner.y,
                width: 1,
                height: 1,
            }
        } else {
            Rect::default()
        };
        (
            buttons.0, buttons.1, buttons.2, buttons.3, buttons.4, buttons.5, buttons.6, swap,
        )
    };

    // 记录标题行里 commit 短号的屏幕命中区域：鼠标悬停时显示 commit 消息、
    // 提交人与北京时间 tips。命中区域与标题实际绘制位置和截断边界一致。
    if !diff.commit_infos.is_empty() {
        let header_text_end = if open_file_button.width > 0 {
            open_file_button.x.saturating_sub(2)
        } else if compare_left_button.width > 0 {
            compare_left_button.x.saturating_sub(2)
        } else if undo_button.width > 0 {
            undo_button.x.saturating_sub(2)
        } else if prev_arrow.width > 0 {
            prev_arrow.x.saturating_sub(2)
        } else {
            inner.right()
        };
        let gap = unicode_width::UnicodeWidthStr::width("  \u{2194}  ") as u16;
        let left_w = unicode_width::UnicodeWidthStr::width(left_name.as_str()) as u16;
        match (tones.is_some(), columns) {
            (true, Some((l_text_x, seam_x, r_text_x))) => {
                record_commit_hover_regions(
                    diff,
                    &left_name,
                    l_text_x,
                    seam_x.min(header_text_end),
                    inner.y,
                );
                if let Some(right) = right_name.as_deref() {
                    record_commit_hover_regions(diff, right, r_text_x, header_text_end, inner.y);
                }
            }
            (true, None) => {
                let left_x = inner.x + 1;
                record_commit_hover_regions(diff, &left_name, left_x, header_text_end, inner.y);
                if let Some(right) = right_name.as_deref() {
                    record_commit_hover_regions(
                        diff,
                        right,
                        left_x.saturating_add(left_w).saturating_add(gap),
                        header_text_end,
                        inner.y,
                    );
                }
            }
            (false, _) => {
                let left_x = inner.x + 7;
                record_commit_hover_regions(diff, &left_name, left_x, header_text_end, inner.y);
                if let Some(right) = right_name.as_deref() {
                    record_commit_hover_regions(
                        diff,
                        right,
                        left_x.saturating_add(left_w).saturating_add(gap),
                        header_text_end,
                        inner.y,
                    );
                }
            }
        }
    }

    let body_top = inner.y + 1;
    let body_height = inner.height.saturating_sub(2);
    let status_y = inner.y + inner.height - 1;
    if body_height == 0 {
        return (
            prev_arrow,
            next_arrow,
            undo_button,
            redo_button,
            compare_left_button,
            compare_right_button,
            open_file_button,
            swap_button,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }
    if half < 8 {
        return (
            prev_arrow,
            next_arrow,
            undo_button,
            redo_button,
            compare_left_button,
            compare_right_button,
            open_file_button,
            swap_button,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }

    // Vertical seam between the two columns.
    for y in body_top..body_top + body_height {
        buf[(seam_x, y)].set_symbol(inks.seam.0);
        buf[(seam_x, y)].set_style(Style::default().fg(inks.seam.1));
    }

    let total = diff.display_rows().len();
    let viewport = body_height as usize;
    diff.viewport_rows = viewport;
    diff.apply_pending_center();
    let max_scroll = total.saturating_sub(viewport);
    if diff.scroll > max_scroll {
        diff.scroll = max_scroll;
    }

    let DiffInks {
        removed_bg,
        added_bg,
        removed_fg,
        added_fg,
        equal_fg,
        gutter_fg,
        ..
    } = inks;

    let find_needle = diff.find.needle.clone();
    let find_opts = diff.find.opts;
    let find_active = diff.find.active;
    // VS Code-style selection highlight: when a single word/run is selected,
    // every OTHER occurrence on screen gets a muted-blue box, mirroring the
    // plain editor. Painted per row below, under the brighter active band.
    let occ_needle = diff.selection_occurrence_needle();

    let end = (diff.scroll + viewport).min(total);
    for (vis_row, row_idx) in (diff.scroll..end).enumerate() {
        let y = body_top + vis_row as u16;
        // Paint what the ignore-whitespace toggle says; staging reads the real
        // rows independently (see DiffData::display_rows).
        let row = diff.display_rows()[row_idx];
        // Unnumbered metadata / file-header / hunk-header rows in raw git
        // patch diffs paint once full-width without line numbers or a center
        // seam, so commit preambles and `diff --git` / `@@` headers read as
        // structure rather than duplicated file lines (#964).
        if diff.is_meta_row(row_idx)
            && let DiffRow::Equal { left, .. } = row
        {
            let text = diff.left_lines[left].as_str();
            let is_file_hdr = text.starts_with("diff --git")
                || text.starts_with("diff --cc ")
                || text.starts_with("diff --combined ");
            let is_hunk_hdr = text.starts_with("@@");
            let banner_bg = if is_file_hdr || is_hunk_hdr {
                tones.map_or_else(|| theme.ui(Color::Rgb(0x1b, 0x22, 0x30)), |t| t.chrome())
            } else {
                bg
            };
            let banner_fg = if is_file_hdr {
                tones.map_or_else(|| theme.ui(Color::Rgb(0x88, 0xc0, 0xd0)), |t| t.strong())
            } else if is_hunk_hdr {
                tones.map_or_else(|| theme.ui(Color::Rgb(0x7c, 0xa8, 0xd6)), |t| t.accent())
            } else {
                equal_fg
            };
            let mut banner_style = Style::default().fg(banner_fg).bg(banner_bg);
            if is_file_hdr {
                banner_style = banner_style.add_modifier(Modifier::BOLD);
            }
            for x in inner.x..inner.x + inner.width {
                buf[(x, y)].set_symbol(" ").set_style(banner_style);
            }
            let banner_w = inner.right().saturating_sub(l_text_x);
            if banner_w > 0 {
                let padded = clip_pad_cells(text, diff.scroll_x, banner_w as usize);
                buf.set_string(l_text_x, y, &padded, banner_style);
                if let Some(needle) = find_needle.as_deref() {
                    use crate::widgets::diff::DiffSide;
                    let active = find_active
                        .filter(|a| a.row == row_idx && a.side == DiffSide::Left)
                        .map(|a| (a.col_chars, a.len_chars));
                    paint_search_highlight(
                        buf,
                        l_text_x,
                        y,
                        banner_w,
                        text,
                        needle,
                        find_opts,
                        &RowCells::of_line(text, diff.scroll_x),
                        active,
                        None,
                        None,
                        theme,
                    );
                }
            }
            continue;
        }
        let (l_cell_bg, l_sign, l_text) = match row {
            DiffRow::Equal { left, .. } => (
                bg,
                ' ',
                diff.left_lines.get(left).cloned().unwrap_or_default(),
            ),
            DiffRow::Removed { left } => (
                removed_bg,
                '-',
                diff.left_lines.get(left).cloned().unwrap_or_default(),
            ),
            DiffRow::Replaced { left, .. } => (
                removed_bg,
                '-',
                diff.left_lines.get(left).cloned().unwrap_or_default(),
            ),
            DiffRow::Added { .. } => (inks.filler_added, ' ', String::new()),
        };
        let (r_cell_bg, r_sign, r_text) = match row {
            DiffRow::Equal { right, .. } => (
                bg,
                ' ',
                diff.right_lines.get(right).cloned().unwrap_or_default(),
            ),
            DiffRow::Added { right } => (
                added_bg,
                '+',
                diff.right_lines.get(right).cloned().unwrap_or_default(),
            ),
            DiffRow::Replaced { right, .. } => (
                added_bg,
                '+',
                diff.right_lines.get(right).cloned().unwrap_or_default(),
            ),
            DiffRow::Removed { .. } => (inks.filler_removed, ' ', String::new()),
        };

        // Left column.
        let l_left_idx = match row {
            DiffRow::Equal { left, .. }
            | DiffRow::Removed { left }
            | DiffRow::Replaced { left, .. } => Some(left),
            DiffRow::Added { .. } => None,
        };
        let l_changed = l_cell_bg == removed_bg;
        let l_label = l_left_idx
            .and_then(|i| diff.left_line_number(i))
            .map(|n| format!("{:>width$} ", n, width = l_gutter as usize - 1))
            .unwrap_or_else(|| " ".repeat(l_gutter as usize));
        buf.set_string(
            l_x,
            y,
            &l_label,
            Style::default()
                .fg(if l_changed {
                    inks.changed_gutter_fg
                } else {
                    gutter_fg
                })
                .bg(l_cell_bg),
        );
        buf.set_string(
            l_sign_x,
            y,
            format!("{l_sign} "),
            Style::default()
                .fg(if l_cell_bg == removed_bg {
                    inks.removed_sign
                } else {
                    equal_fg
                })
                .bg(l_cell_bg)
                .add_modifier(inks.sign_modifier),
        );
        let l_padded = clip_pad_cells(&l_text, diff.scroll_x, l_text_w as usize);
        buf.set_string(
            l_text_x,
            y,
            &l_padded,
            Style::default()
                .fg(if l_cell_bg == removed_bg {
                    removed_fg
                } else {
                    equal_fg
                })
                .bg(l_cell_bg),
        );
        if let Some(i) = l_left_idx {
            paint_diff_syntax(
                buf,
                l_text_x,
                y,
                l_text_w,
                &l_text,
                diff.scroll_x,
                diff.syntax.left(i),
                DiffInkLift::new(inks.legible.filter(|_| l_changed), l_cell_bg),
            );
        }
        // The changed characters of a replaced line (#1351), on both sides.
        let intraline = match row {
            DiffRow::Replaced { .. } => crate::diff::changed_char_ranges(&l_text, &r_text),
            _ => None,
        };
        if let Some((range, _)) = intraline {
            paint_intraline_range(
                buf,
                l_text_x,
                y,
                l_text_w,
                &l_text,
                diff.scroll_x,
                range,
                inks.intraline_removed,
                inks.removed_sign,
                inks.legible,
            );
        }
        if l_left_idx.is_none() {
            paint_diff_filler(buf, l_x, seam_x, y, &inks);
        } else if tones.is_some() {
            // The spacer before the seam takes the row's tint, so a changed
            // row's band runs right up to the hairline.
            buf[(seam_x - 1, y)].set_bg(l_cell_bg);
        }
        if tones.is_some() {
            // The seam's glyph hugs its cell's left edge; the rest of the
            // cell belongs to the right column's row.
            buf[(seam_x, y)].set_bg(r_cell_bg);
        }

        // Right column.
        let r_right_idx = match row {
            DiffRow::Equal { right, .. }
            | DiffRow::Added { right }
            | DiffRow::Replaced { right, .. } => Some(right),
            DiffRow::Removed { .. } => None,
        };
        let r_changed = r_cell_bg == added_bg;
        let r_label = r_right_idx
            .and_then(|i| diff.right_line_number(i))
            .map(|n| format!("{:>width$} ", n, width = r_gutter as usize - 1))
            .unwrap_or_else(|| " ".repeat(r_gutter as usize));
        buf.set_string(
            r_x,
            y,
            &r_label,
            Style::default()
                .fg(if r_changed {
                    inks.changed_gutter_fg
                } else {
                    gutter_fg
                })
                .bg(r_cell_bg),
        );
        // The group-by-seat lens (#349): a bar in this row's own hue, in the
        // gutter's last cell, on the lines this change ADDS. An unchanged
        // line's seat describes work the change did not do, and a line with
        // no record paints nothing rather than being guessed.
        // The REAL row, the basis `added_lines_by_seat` counts on: the
        // whitespace lens realigns and reclassifies re-indented lines as
        // Equal, and a line this change wrote must not lose its bar while
        // the header still counts it (#1014).
        if diff.group_by_seat
            && let Some(i) = r_right_idx
            && diff.right_line_is_real_change(row_idx, i)
            && let Some(seat) = diff.seats.seat(i)
        {
            let (sr, sg, sb) = seat.hue();
            buf.set_string(
                r_x + r_gutter - 1,
                y,
                "\u{258e}",
                Style::default()
                    .fg(theme.ui(Color::Rgb(sr, sg, sb)))
                    .bg(r_cell_bg),
            );
        }
        buf.set_string(
            r_sign_x,
            y,
            format!("{r_sign} "),
            Style::default()
                .fg(if r_cell_bg == added_bg {
                    inks.added_sign
                } else {
                    equal_fg
                })
                .bg(r_cell_bg)
                .add_modifier(inks.sign_modifier),
        );
        let r_padded = clip_pad_cells(&r_text, diff.scroll_x, r_text_w as usize);
        buf.set_string(
            r_text_x,
            y,
            &r_padded,
            Style::default()
                .fg(if r_cell_bg == added_bg {
                    added_fg
                } else {
                    equal_fg
                })
                .bg(r_cell_bg),
        );
        if let Some(i) = r_right_idx {
            paint_diff_syntax(
                buf,
                r_text_x,
                y,
                r_text_w,
                &r_text,
                diff.scroll_x,
                diff.syntax.right(i),
                DiffInkLift::new(inks.legible.filter(|_| r_changed), r_cell_bg),
            );
        }
        if let Some((_, range)) = intraline {
            paint_intraline_range(
                buf,
                r_text_x,
                y,
                r_text_w,
                &r_text,
                diff.scroll_x,
                range,
                inks.intraline_added,
                inks.added_sign,
                inks.legible,
            );
        }
        if r_right_idx.is_none() {
            paint_diff_filler(buf, r_x, content_right, y, &inks);
        }

        // Inline-find highlight: overpaint every occurrence of the needle
        // on top of the text just laid down, lighting the active match in
        // a stronger colour. Reuses the plain editor's painter so the diff
        // and text views look identical under Cmd+F.
        if let Some(needle) = find_needle.as_deref() {
            use crate::widgets::diff::DiffSide;
            if l_left_idx.is_some() && l_text_w > 0 {
                let active = find_active
                    .filter(|a| a.row == row_idx && a.side == DiffSide::Left)
                    .map(|a| (a.col_chars, a.len_chars));
                paint_search_highlight(
                    buf,
                    l_text_x,
                    y,
                    l_text_w,
                    &l_text,
                    needle,
                    find_opts,
                    &RowCells::of_line(&l_text, diff.scroll_x),
                    active,
                    None,
                    None,
                    theme,
                );
            }
            if r_right_idx.is_some() && r_text_w > 0 {
                let active = find_active
                    .filter(|a| a.row == row_idx && a.side == DiffSide::Right)
                    .map(|a| (a.col_chars, a.len_chars));
                paint_search_highlight(
                    buf,
                    r_text_x,
                    y,
                    r_text_w,
                    &r_text,
                    needle,
                    find_opts,
                    &RowCells::of_line(&r_text, diff.scroll_x),
                    active,
                    None,
                    None,
                    theme,
                );
            }
        }

        // Selection-occurrence highlight: muted-blue box over every match of
        // the selected word on both columns. Painted after the find pass so
        // the two layers compose like the plain editor; the active selection
        // band overpaints these in a brighter blue below the row loop.
        if let Some(needle) = occ_needle.as_deref() {
            if l_left_idx.is_some() && l_text_w > 0 {
                paint_selection_occurrences(
                    buf,
                    l_text_x,
                    y,
                    l_text_w,
                    &l_text,
                    needle,
                    &RowCells::of_line(&l_text, diff.scroll_x),
                    theme,
                );
            }
            if r_right_idx.is_some() && r_text_w > 0 {
                paint_selection_occurrences(
                    buf,
                    r_text_x,
                    y,
                    r_text_w,
                    &r_text,
                    needle,
                    &RowCells::of_line(&r_text, diff.scroll_x),
                    theme,
                );
            }
        }
    }

    paint_diff_selection_band(
        diff,
        body_top,
        body_height,
        l_text_x,
        l_text_w,
        r_text_x,
        r_text_w,
        end,
        buf,
        theme,
    );

    // Seam hunk buttons: a Source Control working-tree diff gets `→` to
    // revert the right side of a hunk (left over right); a diff whose left
    // side is a writable real file (a two-file diff) gets `←` to overwrite
    // the left file from the right (right over left). One button per visible
    // hunk; hovering lifts the cell and names it in the tooltip, clicking
    // acts on that hunk's recorded row immediately (no confirm dialog).
    let mut revert_buttons = Vec::new();
    let mut overwrite_left_buttons = Vec::new();
    let can_revert = !diff.swapped
        && (diff.left_is_git_head
            || matches!(
                diff.source,
                crate::widgets::diff::DiffSource::WorkingCompare { .. }
            ))
        && !diff.right_is_unsaved
        && diff.text_encoding == encoding_rs::UTF_8;
    let can_overwrite_left = diff.left_is_real_file
        && !diff.right_is_unsaved
        && diff.text_encoding == encoding_rs::UTF_8;
    let hunk_starts = diff.hunk_starts();
    if can_revert || can_overwrite_left {
        for &start in &hunk_starts {
            if start < diff.scroll || start >= end {
                continue;
            }
            let y = body_top + (start - diff.scroll) as u16;
            let hovered = pointer == Some((seam_x, y));
            let style = if hovered {
                Style::default()
                    .fg(theme.accent_contrast_fg())
                    .bg(theme.accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(inks.gutter_fg).bg(bg)
            };
            let cell = &mut buf[(seam_x, y)];
            let buttons = if can_revert {
                cell.set_symbol("\u{2192}");
                &mut revert_buttons
            } else {
                cell.set_symbol("\u{2190}");
                &mut overwrite_left_buttons
            };
            cell.set_style(style);
            buttons.push((
                Rect {
                    x: seam_x,
                    y,
                    width: 1,
                    height: 1,
                },
                start,
            ));
        }
    }

    // Right-hand overview ruler: one heavy tick per change hunk over the
    // body height, so off-screen hunks are visible; clicking a tick jumps
    // to that hunk (the hit rects are returned for App's mouse routing).
    // The current hunk (the one the footer counter reports) is lifted with
    // the accent chip so it stands out among the red/green hunk ticks.
    let (hunk_cur, hunk_total) = diff.hunk_position_at(diff.action_row());
    let active_ruler_row = hunk_cur.checked_sub(1).and_then(|index| {
        let start = *hunk_starts.get(index)?;
        diff_ruler_track_row(start, diff.rows.len(), body_height)
    });
    let mut ruler_marks = Vec::new();
    if let Some(rx) = ruler_x {
        for (row, start) in diff_ruler_rows(diff, body_height, &hunk_starts) {
            let y = body_top + row;
            let hovered = pointer == Some((rx, y));
            let active = active_ruler_row == Some(row);
            let style = if hovered || active {
                Style::default()
                    .fg(theme.accent_contrast_fg())
                    .bg(theme.accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(diff_ruler_color(diff, start, theme))
                    .bg(bg)
            };
            let cell = &mut buf[(rx, y)];
            cell.set_symbol("\u{2501}");
            cell.set_style(style);
            ruler_marks.push((
                Rect {
                    x: rx,
                    y,
                    width: 1,
                    height: 1,
                },
                start,
            ));
        }
    }

    // Status footer.
    let visible_first = diff.scroll + 1;
    let visible_last = end;
    let hunk_count = format!(": {hunk_cur}/{hunk_total}");
    if let Some(t) = tones {
        let hints: Vec<DiffFooterHint> = if diff.is_editing_right() {
            vec![
                DiffFooterHint::full("Ctrl/Cmd+S", "save"),
                DiffFooterHint::full("Alt+S/U/R", "hunk"),
                DiffFooterHint::full("F7", "next change"),
                DiffFooterHint::full("Esc", "view"),
            ]
        } else {
            let mut h = vec![
                DiffFooterHint::with_compact("Alt+\u{2193}", "next", "Alt+\u{2193}", "next")
                    .with_merged("Alt+\u{2193} Alt+\u{2191}", "next/prev"),
                DiffFooterHint::with_compact("Alt+\u{2191}", "prev", "Alt+\u{2191}", "prev"),
            ];
            if hunk_hints.0 {
                h.push(DiffFooterHint::with_compact(
                    "Alt+\u{2192}",
                    "left over right",
                    "Alt+\u{2192}",
                    "left\u{2192}right",
                ));
            }
            if hunk_hints.1 {
                h.push(DiffFooterHint::with_compact(
                    "Alt+\u{2190}",
                    "right over left",
                    "Alt+\u{2190}",
                    "right\u{2192}left",
                ));
            }
            h.push(DiffFooterHint::full("PgUp PgDn", "scroll"));
            h
        };
        paint_surface_diff_footer(
            buf,
            Rect {
                y: status_y,
                height: 1,
                ..inner
            },
            t,
            &format!("{visible_first}\u{2013}{visible_last} of {total}"),
            &hints,
            &hunk_count,
        );
        return (
            prev_arrow,
            next_arrow,
            undo_button,
            redo_button,
            compare_left_button,
            compare_right_button,
            open_file_button,
            swap_button,
            revert_buttons,
            overwrite_left_buttons,
            ruler_marks,
        );
    }
    let status = if diff.is_editing_right() {
        format!(
            " {visible_first}–{visible_last} of {total}  ·  Editing right side  ·  Ctrl/Cmd+S save  ·  Alt+S/U/R hunk  ·  Esc view "
        )
    } else {
        let mut overwrite_parts: Vec<&str> = Vec::new();
        if hunk_hints.0 {
            overwrite_parts.push("Alt+→ left over right");
        }
        if hunk_hints.1 {
            overwrite_parts.push("Alt+← right over left");
        }
        let overwrite_hints_text = if overwrite_parts.is_empty() {
            String::new()
        } else {
            format!("  ·  {}", overwrite_parts.join("  ·  "))
        };
        // Hunk-jump hints lead so a narrow footer keeps the primary navigation
        // before the Alt overwrite hints and scroll reminder.
        format!(
            " {visible_first}–{visible_last} of {total}  ·  Alt+\u{2193} next  ·  Alt+\u{2191} prev{overwrite_hints_text}  ·  ↑/↓ PgUp/PgDn scroll  ·  ↑/↓ click arrows"
        )
    };
    paint_diff_footer_plain(
        buf,
        Rect {
            y: status_y,
            height: 1,
            ..inner
        },
        &status,
        &hunk_count,
        Style::default()
            .fg(theme.ui(Color::Gray))
            .bg(theme.ui(Color::Rgb(0x14, 0x18, 0x22))),
    );
    (
        prev_arrow,
        next_arrow,
        undo_button,
        redo_button,
        compare_left_button,
        compare_right_button,
        open_file_button,
        swap_button,
        revert_buttons,
        overwrite_left_buttons,
        ruler_marks,
    )
}

/// Overlay the diff's drag-select highlight on top of whatever the row
/// loop just painted. Walks the visible window once and paints the same
/// `paint_selection_band` overlay the regular text editor uses, so the
/// user sees an identical blue band over selected cells on whichever
/// column they're dragging in.
// Render helper: each argument is an independent painting input (data,
// geometry, target buffer); bundling them into a struct would add indirection
// without improving clarity.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_diff_selection_band(
    diff: &crate::widgets::diff::DiffData,
    body_top: u16,
    body_height: u16,
    l_text_x: u16,
    l_text_w: u16,
    r_text_x: u16,
    r_text_w: u16,
    end: usize,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
) {
    use crate::widgets::diff::DiffSide;
    let Some(sel) = diff.selection else {
        return;
    };
    if !sel.has_area() {
        return;
    }
    let (start, stop) = sel.normalized();
    let (text_x, text_w) = match sel.side {
        DiffSide::Left => (l_text_x, l_text_w),
        DiffSide::Right => (r_text_x, r_text_w),
    };
    if text_w == 0 {
        return;
    }
    let first_visible = diff.scroll;
    let last_visible = end;
    let row_start = start.0.max(first_visible);
    let row_end = stop.0.min(last_visible.saturating_sub(1));
    if row_end < row_start {
        return;
    }
    for row_idx in row_start..=row_end {
        let y = body_top + (row_idx - first_visible) as u16;
        if y >= body_top + body_height {
            break;
        }
        let (text_x, text_w) = if diff.is_meta_row(row_idx) {
            (
                l_text_x,
                r_text_x.saturating_add(r_text_w).saturating_sub(l_text_x),
            )
        } else {
            (text_x, text_w)
        };
        let (cs, ce) = if start.0 == stop.0 {
            (start.1, stop.1)
        } else if row_idx == start.0 {
            (start.1, usize::MAX)
        } else if row_idx == stop.0 {
            (0, stop.1)
        } else {
            (0, usize::MAX)
        };
        // The band is in cells: a tab inside the selection is Tab Size wide.
        let line = diff_side_line(diff, row_idx, sel.side);
        let to_cell = |col: usize| {
            if col == usize::MAX {
                return usize::MAX;
            }
            let from = byte_index_of_char(line, diff.scroll_x);
            let to = byte_index_of_char(line, col.max(diff.scroll_x));
            let drawn = cells_from(&line[from..to], cells_from(&line[..from], 0));
            drawn + col.saturating_sub(line.chars().count().max(diff.scroll_x))
        };
        let cs_screen = to_cell(cs);
        let ce_screen = to_cell(ce);
        paint_selection_band(buf, text_x, y, text_w, cs_screen, ce_screen, theme);
    }
}

/// Hit-test a click against the side-by-side diff body. Returns
/// `Some((side, diff_row_idx, char_col))` when the click landed inside
/// either column's text area; `None` when the click was in the header,
/// status footer, seam, gutter outside the body, or when the diff isn't
/// renderable at this size. The math mirrors `render_diff` exactly so a
/// click on a character returns the char column the user can see at that
/// cell.
pub fn diff_hit_test(
    diff: &crate::widgets::diff::DiffData,
    last_inner: Rect,
    col: u16,
    row: u16,
) -> Option<(crate::widgets::diff::DiffSide, usize, usize)> {
    use crate::widgets::diff::DiffSide;
    if last_inner.width < 16 || last_inner.height < 3 {
        return None;
    }
    if col < last_inner.x || col >= last_inner.x + last_inner.width {
        return None;
    }
    let geo = diff_geometry(diff, last_inner);
    let body_top = geo.body_top;
    let body_height = geo.body_height;
    if body_height == 0 {
        return None;
    }
    if row < body_top || row >= body_top + body_height {
        return None;
    }
    let vis_row = (row - body_top) as usize;
    if diff.unified {
        let row_idx = diff.scroll + vis_row;
        if row_idx >= diff.rows.len() {
            return None;
        }
        let text_x = geo.unified_text_x;
        let text_w = geo.unified_text_w;
        let screen_col = if col >= text_x {
            (col - text_x).min(text_w.saturating_sub(1)) as usize
        } else {
            0
        };
        let line = diff.side_line(row_idx, DiffSide::Left);
        let char_col = char_at_cell_from(line, diff.scroll_x, screen_col);
        return Some((DiffSide::Left, row_idx, char_col));
    }
    let half = geo.half;
    if half < 8 {
        return None;
    }
    let seam_x = geo.seam_x;

    let row_idx = diff.scroll + vis_row;
    if row_idx >= diff.display_rows().len() {
        return None;
    }

    let (side, text_x, text_w) = if diff.is_meta_row(row_idx) {
        (
            DiffSide::Left,
            geo.left_text_x,
            last_inner.right().saturating_sub(geo.left_text_x),
        )
    } else if col < seam_x {
        (DiffSide::Left, geo.left_text_x, geo.left_text_w)
    } else if col > seam_x {
        (DiffSide::Right, geo.right_text_x, geo.right_text_w)
    } else {
        return None;
    };
    let screen_col = if col >= text_x {
        (col - text_x).min(text_w.saturating_sub(1)) as usize
    } else {
        0
    };
    // The text is drawn with each tab as its Tab Size cells, so a cell maps to
    // the char drawn on it, not to `cell + scroll_x`.
    let line = diff_side_line(diff, row_idx, side);
    let char_col = char_at_cell_from(line, diff.scroll_x, screen_col);
    Some((side, row_idx, char_col))
}

/// The text a diff row draws in `side`'s column, `""` when that side has no
/// line on the row (an added or removed line's other half).
pub(super) fn diff_side_line(
    diff: &crate::widgets::diff::DiffData,
    row_idx: usize,
    side: crate::widgets::diff::DiffSide,
) -> &str {
    diff.side_line(row_idx, side)
}

/// The char index of `text` drawn on screen cell `cell` when the row starts
/// at char `skip` (cells as [`char_cells_from`] counts them). A cell past the
/// end of the text counts on from its length, one char per cell, as before
/// tabs had width.
pub(super) fn char_at_cell_from(text: &str, skip: usize, cell: usize) -> usize {
    let mut at = 0;
    let from = byte_index_of_char(text, skip);
    // Chars up to the row's first: `skip`, or the whole line when it is
    // scrolled past its end.
    let mut i = text[..from].chars().count();
    for (_, w) in char_cells_from(&text[from..], cells_from(&text[..from], 0)) {
        if cell < at + w {
            return i;
        }
        at += w;
        i += 1;
    }
    i.max(skip) + cell.saturating_sub(at)
}

/// Paint the diff header's right-hand button strip: optional `↗` working-tree
/// open-file icon, optional `◧ ◨` working compare icons, `↶ ↷` undo/redo hunk
/// edits, then `↑ ↓` previous/next change. Returns `(prev, next, undo, redo,
/// compare_left, compare_right, open_file)` hit-test rects (empty when the pane
/// is too narrow). The arrow positions are unchanged from the earlier two-glyph
/// strip; a pane at least 15 cells wide also gets the undo/redo pair on their
/// left, when `show_compare` is set a pane at least 19 cells wide gets the two
/// compare icons left of history, and `show_open` adds the open-file icon left
/// of them at 21 cells (or left of history at 17 when no compare pair is
/// shown). When the pane is 11–14 cells wide only the arrows are painted;
/// narrower panes get none. `history_ready` dims `↶` / `↷` when their stack is
/// empty.
pub(super) fn paint_diff_header_buttons(
    inner: Rect,
    head_bg: Color,
    buf: &mut Buffer,
    history_ready: (bool, bool),
    show_compare: bool,
    show_open: bool,
) -> (Rect, Rect, Rect, Rect, Rect, Rect, Rect) {
    let y = inner.y;
    let strip_right = inner.x + inner.width;
    let rect = |x: u16| Rect {
        x,
        y,
        width: 1,
        height: 1,
    };
    let arrow_style = Style::default()
        .fg(Color::White)
        .bg(head_bg)
        .add_modifier(Modifier::BOLD);
    // Reserve the full strip " ↗ ◧ ◨ ↶ ↷ ↑  ↓  " when every icon is shown,
    // " ↶ ↷ ↑  ↓  " otherwise, always keeping a usable title margin; fall
    // back to the original 7-cell arrow strip on narrower panes.
    if inner.width >= 15 {
        let prev_x = strip_right - 6;
        let next_x = strip_right - 3;
        let redo_x = prev_x - 2;
        let undo_x = redo_x - 2;
        let history_style = |ready: bool| {
            Style::default()
                .fg(if ready { Color::White } else { Color::Gray })
                .bg(head_bg)
                .add_modifier(if ready {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                })
        };
        buf.set_string(undo_x, y, "\u{21b6}", history_style(history_ready.0));
        buf.set_string(redo_x, y, "\u{21b7}", history_style(history_ready.1));
        buf.set_string(prev_x, y, "\u{2191}", arrow_style);
        buf.set_string(next_x, y, "\u{2193}", arrow_style);
        let mut compare_left = Rect::default();
        let mut compare_right = Rect::default();
        let mut open_file = Rect::default();
        if show_compare && inner.width >= 19 {
            let compare_right_x = undo_x - 2;
            let compare_left_x = compare_right_x - 2;
            buf.set_string(compare_left_x, y, "\u{25e7}", arrow_style);
            buf.set_string(compare_right_x, y, "\u{25e8}", arrow_style);
            compare_left = rect(compare_left_x);
            compare_right = rect(compare_right_x);
            if show_open && inner.width >= 21 {
                let open_x = compare_left_x - 2;
                buf.set_string(open_x, y, "\u{2197}", arrow_style);
                open_file = rect(open_x);
            }
        } else if show_open && inner.width >= 17 {
            let open_x = undo_x - 2;
            buf.set_string(open_x, y, "\u{2197}", arrow_style);
            open_file = rect(open_x);
        }
        return (
            rect(prev_x),
            rect(next_x),
            rect(undo_x),
            rect(redo_x),
            compare_left,
            compare_right,
            open_file,
        );
    }
    if inner.width < 11 {
        return (
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
            Rect::default(),
        );
    }
    let prev_x = strip_right - 6;
    let next_x = strip_right - 3;
    buf.set_string(prev_x, y, "\u{2191}", arrow_style);
    buf.set_string(next_x, y, "\u{2193}", arrow_style);
    (
        rect(prev_x),
        rect(next_x),
        Rect::default(),
        Rect::default(),
        Rect::default(),
        Rect::default(),
        Rect::default(),
    )
}

/// One-column unified diff for a deleted file. Every visible row is a
/// `Removed` row painted with a red band, `-` sign, and the HEAD line
/// number in the gutter — visually identical to `git diff` for a
/// removed file, but rendered inside the editor pane. Returns the
/// header-button hit rects the same way `render_diff` does so the click
/// handler can navigate deletion-view changes too.
pub(super) fn render_unified_deletion(
    diff: &mut crate::widgets::diff::DiffData,
    inner: Rect,
    buf: &mut Buffer,
    bg: Color,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
    history_ready: (bool, bool),
) -> (Rect, Rect, Rect, Rect, Rect, Rect, Rect, Rect) {
    use crate::diff::DiffRow;
    diff.commit_hover_regions.clear();
    let name = diff
        .left_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| diff.left_path.display().to_string());
    let inks = diff_inks(theme);
    let tones = crate::theme::tones(theme);
    let show_compare = diff.shows_working_compare_buttons();
    let show_open = diff.shows_working_open_button();
    let (
        prev_arrow,
        next_arrow,
        undo_button,
        redo_button,
        compare_left_button,
        compare_right_button,
        open_file_button,
        swap_button,
    ) = if let Some(t) = tones {
        let note = [String::from("deleted (HEAD \u{2192} /dev/null)")];
        paint_surface_diff_header(
            buf,
            inner,
            t,
            &name,
            None,
            &note,
            None,
            pointer,
            history_ready,
            show_compare,
            show_open,
        )
    } else {
        let header = format!(" diff: {name}  \u{2022} deleted (HEAD \u{2192} /dev/null) ");
        let head_style = Style::default()
            .fg(Color::White)
            .bg(theme.ui(Color::Rgb(0x6b, 0x1f, 0x1f)))
            .add_modifier(Modifier::BOLD);
        for x in inner.x..inner.x + inner.width {
            buf[(x, inner.y)].set_style(head_style);
            buf[(x, inner.y)].set_symbol(" ");
        }
        buf.set_string(inner.x, inner.y, &header, head_style);
        let buttons = paint_diff_header_buttons(
            inner,
            theme.ui(Color::Rgb(0x6b, 0x1f, 0x1f)),
            buf,
            history_ready,
            show_compare,
            show_open,
        );
        (
            buttons.0,
            buttons.1,
            buttons.2,
            buttons.3,
            buttons.4,
            buttons.5,
            buttons.6,
            Rect::default(),
        )
    };

    let geo = diff_geometry(diff, inner);
    let body_top = geo.body_top;
    let body_height = geo.body_height;
    let status_y = inner.y + inner.height - 1;
    if body_height == 0 {
        return (
            prev_arrow,
            next_arrow,
            undo_button,
            redo_button,
            compare_left_button,
            compare_right_button,
            open_file_button,
            swap_button,
        );
    }
    let gutter = geo.left_gutter;
    let sign_x = geo.unified_sign_x;
    let text_x = geo.unified_text_x;
    let text_w = geo.unified_text_w;

    let total = diff.display_rows().len();
    let viewport = body_height as usize;
    diff.viewport_rows = viewport;
    diff.apply_pending_center();
    let max_scroll = total.saturating_sub(viewport);
    if diff.scroll > max_scroll {
        diff.scroll = max_scroll;
    }

    let DiffInks {
        removed_bg,
        removed_fg,
        gutter_fg,
        ..
    } = inks;

    let find_needle = diff.find.needle.clone();
    let find_opts = diff.find.opts;
    let find_active = diff.find.active;
    let end = (diff.scroll + viewport).min(total);
    for (vis_row, row_idx) in (diff.scroll..end).enumerate() {
        let y = body_top + vis_row as u16;
        // Paint what the ignore-whitespace toggle says; staging reads the real
        // rows independently (see DiffData::display_rows).
        let row = diff.display_rows()[row_idx];
        let (left_idx, sign, cell_bg) = match row {
            DiffRow::Removed { left } | DiffRow::Replaced { left, .. } => {
                (Some(left), '-', removed_bg)
            }
            DiffRow::Equal { left, .. } => (Some(left), ' ', bg),
            DiffRow::Added { .. } => (None, ' ', bg),
        };
        let changed = cell_bg == removed_bg;
        let label = left_idx
            .map(|i| format!("{:>width$} ", i + 1, width = gutter as usize - 1))
            .unwrap_or_else(|| " ".repeat(gutter as usize));
        buf.set_string(
            inner.x,
            y,
            &label,
            Style::default()
                .fg(if changed {
                    inks.changed_gutter_fg
                } else {
                    gutter_fg
                })
                .bg(cell_bg),
        );
        buf.set_string(
            sign_x,
            y,
            format!("{sign} "),
            Style::default()
                .fg(if cell_bg == removed_bg {
                    inks.removed_sign
                } else {
                    gutter_fg
                })
                .bg(cell_bg)
                .add_modifier(inks.sign_modifier),
        );
        let text = left_idx
            .and_then(|i| diff.left_lines.get(i).cloned())
            .unwrap_or_default();
        let padded = clip_pad_cells(&text, diff.scroll_x, text_w as usize);
        buf.set_string(
            text_x,
            y,
            &padded,
            Style::default()
                .fg(if cell_bg == removed_bg {
                    removed_fg
                } else {
                    inks.equal_fg
                })
                .bg(cell_bg),
        );
        if let Some(i) = left_idx {
            paint_diff_syntax(
                buf,
                text_x,
                y,
                text_w,
                &text,
                diff.scroll_x,
                diff.syntax.left(i),
                DiffInkLift::new(inks.legible.filter(|_| changed), cell_bg),
            );
        }
        if let Some(needle) = find_needle.as_deref() {
            if left_idx.is_some() && text_w > 0 {
                let active = find_active
                    .filter(|a| {
                        a.row == row_idx && a.side == crate::widgets::diff::DiffSide::Left
                    })
                    .map(|a| (a.col_chars, a.len_chars));
                paint_search_highlight(
                    buf,
                    text_x,
                    y,
                    text_w,
                    &text,
                    needle,
                    find_opts,
                    &RowCells::of_line(&text, diff.scroll_x),
                    active,
                    None,
                    None,
                    theme,
                );
            }
        }
    }

    paint_diff_selection_band(
        diff,
        body_top,
        body_height,
        text_x,
        text_w,
        text_x,
        text_w,
        end,
        buf,
        theme,
    );

    let visible_first = diff.scroll + 1;
    let visible_last = end;
    let (hunk_cur, hunk_total) = diff.hunk_position_at(diff.action_row());
    let hunk_count = format!(": {hunk_cur}/{hunk_total}");
    if let Some(t) = tones {
        paint_surface_diff_footer(
            buf,
            Rect {
                y: status_y,
                height: 1,
                ..inner
            },
            t,
            &format!("{visible_first}\u{2013}{visible_last} of {total}"),
            &[
                DiffFooterHint::full("", "every line removed at HEAD"),
                DiffFooterHint::full("PgUp PgDn", "scroll"),
            ],
            &hunk_count,
        );
        return (
            prev_arrow,
            next_arrow,
            undo_button,
            redo_button,
            compare_left_button,
            compare_right_button,
            open_file_button,
            swap_button,
        );
    }
    let status = format!(
        " {visible_first}\u{2013}{visible_last} of {total}  \u{00b7}  every line removed at HEAD  \u{00b7}  \u{2191}/\u{2193} PgUp/PgDn to scroll "
    );
    paint_diff_footer_plain(
        buf,
        Rect {
            y: status_y,
            height: 1,
            ..inner
        },
        &status,
        &hunk_count,
        Style::default()
            .fg(theme.ui(Color::Gray))
            .bg(theme.ui(Color::Rgb(0x14, 0x18, 0x22))),
    );
    (
        prev_arrow,
        next_arrow,
        undo_button,
        redo_button,
        compare_left_button,
        compare_right_button,
        open_file_button,
        swap_button,
    )
}

impl Editor {
    /// The buffer's merge-conflict blocks, rescanned only when the buffer
    /// changed since the last call — cheap enough for the render loop and
    /// every cursor-position query.
    pub fn conflicts(&mut self) -> &[crate::merge::ConflictBlock] {
        if self.conflicts_seq != self.edit_seq {
            self.conflicts_seq = self.edit_seq;
            self.conflicts = crate::merge::find_conflicts(&self.lines);
        }
        &self.conflicts
    }

    /// Resolve the conflict containing `row` (VS Code's Accept Current /
    /// Incoming / Both): one undo step replacing the whole marker block.
    /// Returns false when `row` is not inside a conflict.
    pub fn resolve_conflict_at(&mut self, row: usize, res: crate::merge::Resolution) -> bool {
        let Some(block) = crate::merge::conflict_containing(self.conflicts(), row) else {
            return false;
        };
        let replacement = crate::merge::resolution_lines(&self.lines, &block, res);
        self.undoable_edit(EditKind::Replace, |this| {
            this.clear_selection();
            this.lines
                .splice(block.ours_start..=block.theirs_end, replacement);
            if this.lines.is_empty() {
                this.lines.push(String::new());
            }
            this.cursor_row = block.ours_start.min(this.lines.len() - 1);
            this.cursor_col = this.cursor_col.min(this.line_char_len(this.cursor_row));
        });
        true
    }

    /// Replace Result rows `[start, end)` with `replacement` as ONE undo
    /// step — the merge editor's accept-action primitive (#253), and (with
    /// the full range) the transform that turns a marker buffer into the
    /// initial Result, leaving the markers one Undo away. Mirrors
    /// `resolve_conflict_at`'s splice discipline.
    pub fn splice_result_rows(&mut self, start: usize, end: usize, replacement: Vec<String>) {
        let start = start.min(self.lines.len());
        let end = end.clamp(start, self.lines.len());
        self.undoable_edit(EditKind::Replace, |this| {
            this.clear_selection();
            this.lines.splice(start..end, replacement);
            if this.lines.is_empty() {
                this.lines.push(String::new());
            }
            this.cursor_row = start.min(this.lines.len() - 1);
            this.cursor_col = this.cursor_col.min(this.line_char_len(this.cursor_row));
        });
    }

    /// A read-only view of `path` as it was at some commit (#371): `text` is
    /// the file then, `baseline` the parent commit's version, so the git
    /// gutter shows that commit's own change (a root commit, or a file the
    /// commit added, has an empty baseline and marks every line added).
    pub fn historical(path: &Path, text: &str, baseline: Vec<String>) -> Editor {
        let mut e = Editor::new();
        e.path = Some(path.to_path_buf());
        e.lines = split_into_lines(text);
        if e.lines.is_empty() {
            e.lines.push(String::new());
        }
        e.lang = crate::highlight::lang_for_path(path);
        // Built off the UI thread, and no tick polls a scrubber view: take
        // the whole pass here rather than leaving it to land later.
        e.recompute_highlights_within(None);
        e.set_git_head_lines(path.to_path_buf(), Some(PackedLines::from(baseline)));
        // Never edited, so the marks are computed once, here.
        // History views are built off-thread and are never polled as live tabs.
        e.refresh_git_marks_with(false);
        e.warm_render_caches();
        e
    }

    /// [`Self::historical`] without the expensive parts: the text alone, no
    /// highlighting and no gutter marks. What the history scrubber shows for
    /// the frame or two until the full view is built off the UI thread
    /// (#371); cheap enough for every step of a held arrow key.
    pub fn historical_plain(path: &Path, text: &str) -> Editor {
        let mut e = Editor::new();
        e.path = Some(path.to_path_buf());
        e.lines = split_into_lines(text);
        if e.lines.is_empty() {
            e.lines.push(String::new());
        }
        e.highlights = vec![Vec::new(); e.lines.len()];
        e.warm_render_caches();
        e
    }
}

impl Editor {
    /// Whether `(col, row)` is on the draggable divider between the two
    /// columns of a side-by-side diff. The grab zone is two cells wide — the
    /// seam column and the left-column padding cell beside it (the cell just
    /// past `left_text_w`, which never carries text) — on body rows only,
    /// not the header, footer or hunk buttons. Only a diff whose pane can
    /// hold both columns at their minimum widths is draggable.
    pub fn diff_seam_at(&self, col: u16, row: u16) -> bool {
        let Some(diff) = self.diff.as_ref() else {
            return false;
        };
        if diff.unified {
            return false;
        }
        let inner = self.last_inner;
        if inner.width < 16 || inner.height < 3 || !diff.can_drag_split(inner.width) {
            return false;
        }
        let geo = diff_geometry(diff, inner);
        (col == geo.seam_x || col == geo.seam_x.saturating_sub(1))
            && row >= geo.body_top
            && row < geo.body_top + geo.body_height
    }

    /// Screen cell of the diff view's caret (its selection head),
    /// clamped to the viewport. The exact inverse of `diff_hit_test`: feed
    /// it the same layout (`last_inner`, gutters, seam, scroll) so the
    /// blinking caret lands on the cell a click there would map back to.
    /// `None` when there's no diff, no caret, or the caret is scrolled out.
    pub fn diff_caret_screen_pos(&self) -> Option<(u16, u16)> {
        use crate::widgets::diff::DiffSide;
        let diff = self.diff.as_ref()?;
        let (side, row_idx, char_col) = diff.caret()?;
        let inner = self.last_inner;
        if inner.width < 16 || inner.height < 3 {
            return None;
        }
        let geo = diff_geometry(diff, inner);
        let body_top = geo.body_top;
        let body_height = geo.body_height;
        if body_height == 0 || row_idx < diff.scroll {
            return None;
        }
        let vis_row = row_idx - diff.scroll;
        if vis_row as u16 >= body_height {
            return None;
        }
        let (text_x, text_w) = if diff.unified {
            (geo.unified_text_x, geo.unified_text_w)
        } else {
            if geo.half < 8 {
                return None;
            }
            match side {
                DiffSide::Left => (geo.left_text_x, geo.left_text_w),
                DiffSide::Right => (geo.right_text_x, geo.right_text_w),
            }
        };
        if text_w == 0 || char_col < diff.scroll_x {
            return None;
        }
        // Cells, not chars: a tab before the caret is Tab Size cells wide.
        self.sync_tab_cells();
        let line = diff_side_line(diff, row_idx, side);
        let from = byte_index_of_char(line, diff.scroll_x);
        let to = byte_index_of_char(line, char_col.max(diff.scroll_x));
        let drawn = cells_from(&line[from..to], cells_from(&line[..from], 0));
        let line_len = line.chars().count();
        // Past the end of the text the caret counts one cell per char.
        let vis_col = drawn + char_col.saturating_sub(line_len.max(diff.scroll_x));
        if vis_col >= usize::from(text_w) {
            return None;
        }
        Some((text_x + vis_col as u16, body_top + vis_row as u16))
    }
}

pub(super) fn conflict_row_tint(
    blocks: &[crate::merge::ConflictBlock],
    row: usize,
    theme: crate::theme::Theme,
) -> Option<Color> {
    let block = blocks.iter().find(|b| b.contains(row))?;
    let ours_end = block.base_start.unwrap_or(block.sep);
    Some(if row == block.ours_start {
        theme.ui(Color::Rgb(0x2a, 0x4f, 0x33))
    } else if row < ours_end {
        theme.ui(Color::Rgb(0x1b, 0x33, 0x22))
    } else if row < block.sep {
        theme.ui(Color::Rgb(0x2a, 0x2a, 0x2a))
    } else if row == block.sep {
        theme.ui(Color::Rgb(0x28, 0x28, 0x28))
    } else if row == block.theirs_end {
        theme.ui(Color::Rgb(0x1f, 0x41, 0x66))
    } else {
        theme.ui(Color::Rgb(0x16, 0x2b, 0x44))
    })
}

impl AcceptChip {
    pub(super) fn new(label: &str, short: &str, fill: Color) -> Self {
        Self {
            label: label.to_string(),
            short: short.to_string(),
            fill,
        }
    }

    /// The button for `state`, ticked when the conflict is already resolved
    /// that way, in both its full and short forms.
    pub(super) fn ticked(mut self, ticked: bool) -> Self {
        if ticked {
            self.label = format!("\u{2713} {}", self.label);
            self.short = format!("\u{2713} {}", self.short);
        }
        self
    }
}

/// The accept buttons' fills, in the hues of the conflict tints they sit
/// on: green for current, blue for incoming, grey for both.
pub(super) const ACCEPT_CURRENT_FILL: Color = Color::Rgb(0x2f, 0x6b, 0x3e);

pub(super) const ACCEPT_INCOMING_FILL: Color = Color::Rgb(0x1f, 0x5a, 0x96);

pub(super) const ACCEPT_BOTH_FILL: Color = Color::Rgb(0x4b, 0x52, 0x63);

/// Lay `chips` out from column `x0`, ending at or before `limit`, a cell
/// apart: every full label when they all fit, else every short one, else as
/// many short ones as fit. Each placed chip comes back, in order, with its
/// column and the padded text to paint.
pub(super) fn lay_out_accept_chips(
    chips: &[AcceptChip],
    x0: u16,
    limit: u16,
) -> Vec<(u16, String)> {
    let place = |short: bool| {
        let mut out = Vec::new();
        let mut x = x0;
        for c in chips {
            let text = format!(" {} ", if short { &c.short } else { &c.label });
            let w = text.chars().count() as u16;
            if x.saturating_add(w) > limit {
                break;
            }
            out.push((x, text));
            x += w + 1;
        }
        out
    };
    let full = place(false);
    if full.len() == chips.len() {
        return full;
    }
    place(true)
}

/// Paint the accept buttons laid out for row `y`, returning each painted
/// button's index in `chips` and its column range for the click map.
pub(super) fn paint_accept_chips(
    buf: &mut Buffer,
    chips: &[AcceptChip],
    x0: u16,
    limit: u16,
    y: u16,
    theme: crate::theme::Theme,
) -> Vec<(usize, std::ops::Range<u16>)> {
    let mut spans = Vec::new();
    for (i, (x, text)) in lay_out_accept_chips(chips, x0, limit)
        .into_iter()
        .enumerate()
    {
        let w = text.chars().count() as u16;
        let style = Style::default()
            .fg(theme.ui(Color::Rgb(0xff, 0xff, 0xff)))
            .bg(theme.ui(chips[i].fill))
            .add_modifier(Modifier::BOLD);
        buf.set_stringn(x, y, &text, w as usize, style);
        spans.push((i, x..x + w));
    }
    spans
}
