//! Font-free icon atlas rendering (docs/ICONS.md): the final terminal frame
//! carries no croft PUA icon tokens, Kitty gets one transparent strip per
//! icon column, iTerm2 gets opaque strips only over contiguous icon rows, and
//! an unchanged frame sends nothing.

use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::icon_render;
use crate::iterm2_inline::InlineImageProtocol;

fn icon_workspace() -> (tempfile::TempDir, App) {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("src")).unwrap();
    std::fs::write(tmp.path().join("src").join("main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(tmp.path().join("README.md"), "# demo\n").unwrap();
    let app = App::new(tmp.path().to_path_buf()).unwrap();
    (tmp, app)
}

fn draw_for_terminal(
    app: &mut App,
    w: u16,
    h: u16,
) -> ratatui::Terminal<ratatui::backend::TestBackend> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| app.render_for_terminal(f)).unwrap();
    term
}

fn atlas_pua_in(buf: &ratatui::buffer::Buffer) -> Option<(u16, u16, char)> {
    for y in buf.area.y..buf.area.bottom() {
        for x in buf.area.x..buf.area.right() {
            let cell = &buf[(x, y)];
            for ch in cell.symbol().chars() {
                if crate::icon_atlas::CODEPOINTS.contains(&(ch as u32)) {
                    return Some((x, y, ch));
                }
            }
        }
    }
    None
}

fn frame_text(buf: &ratatui::buffer::Buffer) -> String {
    (buf.area.y..buf.area.bottom())
        .map(|y| {
            (buf.area.x..buf.area.right())
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

/// Valid slots (their blank cell survived overdraw) grouped by column, with
/// each column split into contiguous row runs: exactly the iTerm2 pictures
/// the flush should emit.
fn expected_iterm_runs(
    slots: &[icon_render::IconSlot],
    buf: &ratatui::buffer::Buffer,
) -> BTreeMap<(u16, u16), u16> {
    let mut by_col: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
    for s in slots {
        if buf[(s.x, s.y)].symbol() == " " && buf[(s.x, s.y)].style() == s.style {
            by_col.entry(s.x).or_default().push(s.y);
        }
    }
    let mut runs = BTreeMap::new();
    for (x, mut rows) in by_col {
        rows.sort_unstable();
        rows.dedup();
        let mut start = 0;
        while start < rows.len() {
            let mut end = start + 1;
            while end < rows.len() && rows[end] == rows[end - 1] + 1 {
                end += 1;
            }
            runs.insert((x, rows[start]), (end - start) as u16);
            start = end;
        }
    }
    runs
}

/// Parse the `(x, y, rows)` of each iTerm2 OSC-1337 picture in a flush's
/// output, alongside whether its `preserveAspectRatio=0` was sent.
fn iterm_images(payload: &str) -> Vec<(u16, u16, u16)> {
    let mut found = Vec::new();
    let mut rest = payload;
    while let Some(pos) = rest.find("1337;File=inline=1;") {
        // The CUP written just before the OSC addresses the cell.
        let before = &rest[..pos];
        let mut x = 0u16;
        let mut y = 0u16;
        if let Some(cup) = before.rfind("\x1b[") {
            let seq = &before[cup + 2..];
            if let Some(end) = seq.find('H')
                && let Some((row, col)) = seq[..end].split_once(';')
            {
                y = row.parse::<u16>().unwrap_or(1).saturating_sub(1);
                x = col.parse::<u16>().unwrap_or(1).saturating_sub(1);
            }
        }
        let head_end = rest[pos..].find(':').map(|i| pos + i).unwrap_or(rest.len());
        let head = &rest[pos..head_end];
        let height = head
            .split(';')
            .find_map(|kv| kv.strip_prefix("height="))
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0);
        assert!(head.contains("preserveAspectRatio=0"), "head: {head}");
        found.push((x, y, height));
        rest = &rest[pos + 1..];
    }
    found
}

#[test]
fn the_terminal_frame_replaces_every_croft_icon_with_a_non_pua_fallback() {
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::None;
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer();
    assert_eq!(
        atlas_pua_in(buf),
        None,
        "an icon token leaked into the frame"
    );
    // The Explorer tree is on screen and paints its folder icons as the
    // plain fallback symbols.
    let text = frame_text(buf);
    assert!(
        text.contains(icon_render::fallback(0xEA83)),
        "folder fallback missing from the sidebar:\n{text}"
    );
    assert!(
        text.contains(icon_render::fallback(0xEA7B))
            || text.contains(icon_render::fallback(0xEABE)),
        "file fallback missing from the sidebar:\n{text}"
    );
}

#[test]
fn unknown_cell_pixels_fall_back_instead_of_blanking_icons() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    // A picture protocol alone is not enough: without the measured cell
    // pixel size the flush cannot place a picture, so the frame must draw
    // fallbacks rather than blank spaces.
    app.inline_protocol = InlineImageProtocol::Kitty;
    app.cell_pixel = None;
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer();
    assert_eq!(atlas_pua_in(buf), None);
    assert!(
        icon_render::frame_slots().is_empty(),
        "no picture slots without cell pixels"
    );
    assert!(
        frame_text(buf).contains(icon_render::fallback(0xEA83)),
        "the folder fallback must still show"
    );
    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(buf, &mut out);
    assert!(out.is_empty(), "nothing can be sent without cell pixels");
}

#[test]
fn kitty_mode_sends_one_strip_per_column_and_nothing_when_unchanged() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::Kitty;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    assert_eq!(
        atlas_pua_in(&buf),
        None,
        "an icon token leaked into the frame"
    );

    let slots = icon_render::frame_slots();
    assert!(!slots.is_empty(), "picture mode recorded no icon slots");
    for s in &slots {
        assert_eq!(buf[(s.x, s.y)].symbol(), " ", "slot cell is not blank");
    }
    let cols: HashSet<u16> = slots
        .iter()
        .filter(|s| buf[(s.x, s.y)].symbol() == " " && buf[(s.x, s.y)].style() == s.style)
        .map(|s| s.x)
        .collect();
    assert!(!cols.is_empty());

    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut out);
    let payload = String::from_utf8_lossy(&out);
    assert!(
        payload.contains("f=100,a=T"),
        "no Kitty image sequence: {payload:?}"
    );
    assert_eq!(
        payload.matches("f=100,a=T").count(),
        cols.len(),
        "expected one strip picture per icon column"
    );
    // Kitty keeps each strip on its own transparent layer over the text.
    assert!(payload.contains("r=32"), "strips span the screen height");

    // Same finished frame again: signature cache sends nothing.
    let mut again = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut again);
    assert!(
        again.is_empty(),
        "unchanged frame re-sent {} bytes",
        again.len()
    );
}

#[test]
fn iterm2_mode_sends_opaque_strips_only_over_contiguous_icon_rows() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    assert_eq!(atlas_pua_in(&buf), None);
    let slots = icon_render::frame_slots();
    let expected = expected_iterm_runs(&slots, &buf);
    assert!(!expected.is_empty());

    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut out);
    let payload = String::from_utf8_lossy(&out);
    assert!(
        payload.contains("1337;File=inline=1;"),
        "no iTerm2 inline file: {payload:?}"
    );
    assert!(
        payload.contains("width=1;height="),
        "iTerm2 strips must be one column wide: {payload:?}"
    );
    let images = iterm_images(&payload);
    assert_eq!(
        images.len(),
        expected.len(),
        "one picture per contiguous run"
    );
    let got: BTreeMap<(u16, u16), u16> = images.iter().map(|&(x, y, h)| ((x, y), h)).collect();
    // No picture may span a row without an icon: cell-buffer pictures wipe
    // every cell they cover, so a gap row's text would disappear.
    assert_eq!(
        got, expected,
        "iTerm2 picture rectangles must match the icon runs"
    );
    assert!(
        got.values().any(|&rows| rows < 32),
        "a strip must not cover the whole column across non-icon rows"
    );

    // The cache is quiet when nothing changed, but adjacent text changes
    // re-send the run (iTerm2 evicts picture cells under nearby SGR).
    let mut again = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut again);
    assert!(
        again.is_empty(),
        "unchanged frame re-sent {} bytes",
        again.len()
    );

    // Repaint a non-icon cell in the one-cell halo around the first run and
    // flush again: the fingerprint change must re-send that run.
    let occupied: HashSet<(u16, u16)> = slots.iter().map(|s| (s.x, s.y)).collect();
    let (&(x, y), &rows) = got.iter().next().unwrap();
    let mut changed = buf.clone();
    let mut painted = false;
    'halo: for dx in [-1i32, 1] {
        for dy in -1i32..=i32::from(rows) {
            let nx = i32::from(x) + dx;
            let ny = i32::from(y) + dy;
            if nx < 0
                || ny < 0
                || nx >= i32::from(changed.area.width)
                || ny >= i32::from(changed.area.height)
            {
                continue;
            }
            let (nx, ny) = (nx as u16, ny as u16);
            if occupied.contains(&(nx, ny)) {
                continue;
            }
            let sym = if changed[(nx, ny)].symbol() == "Z" {
                "Q"
            } else {
                "Z"
            };
            changed[(nx, ny)].set_symbol(sym);
            painted = true;
            break 'halo;
        }
    }
    assert!(painted, "the run has a non-icon halo cell to repaint");
    let mut resent = Vec::new();
    app.flush_icon_strip_overlays_to(&changed, &mut resent);
    assert!(
        !resent.is_empty(),
        "a neighbouring text change must re-send"
    );
}

#[test]
fn iterm2_resize_wipes_once_then_repaints_instead_of_looping() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    let mut first = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut first);
    assert!(!first.is_empty(), "the first frame paints the icons");
    assert!(!app.consume_icon_strip_image_clear());

    // Font zoom / cell resize changes every picture's pixel box.
    app.cell_pixel = Some((10, 20));
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    let mut wipe = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut wipe);
    assert!(
        wipe.is_empty(),
        "the geometry-change frame only arms the wipe"
    );
    assert!(
        app.consume_icon_strip_image_clear(),
        "a resize must arm the one-shot screen wipe"
    );
    // The main loop wipes and forgets sent pictures, then redraws.
    app.forget_sent_images();
    let mut repaint = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut repaint);
    assert!(
        !repaint.is_empty(),
        "the frame after the wipe must paint the icons again, not loop"
    );
    assert!(
        !app.consume_icon_strip_image_clear(),
        "the settled geometry must not arm another wipe"
    );
    let mut settled = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut settled);
    assert!(settled.is_empty(), "geometry is now settled");
}

#[test]
fn iterm2_vanished_run_with_text_overdraw_does_not_wipe_or_resend() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    let mut first = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut first);
    assert!(!first.is_empty());

    // A new frame where every icon cell was overdrawn with text: ratatui's
    // diff already writes those cells, evicting the cached pictures, so the
    // flush only drops the strips and must not wipe the screen or re-send.
    let mut emptied = buf.clone();
    for s in &icon_render::frame_slots() {
        emptied[(s.x, s.y)].set_symbol("x");
    }
    app.prime_icon_strip_clear(&emptied);
    assert!(
        !app.icon_strip_clear_pending(),
        "overdrawn picture cells must not arm a full-screen wipe"
    );
    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(&emptied, &mut out);
    assert!(
        out.is_empty(),
        "overdrawn cells need no picture rewrite: {out:?}"
    );
    assert!(!app.icon_strip_clear_pending());
    assert!(!app.consume_icon_strip_image_clear());
    let mut settled = Vec::new();
    app.flush_icon_strip_overlays_to(&emptied, &mut settled);
    assert!(settled.is_empty());
    assert!(!app.consume_icon_strip_image_clear());
}

#[test]
fn iterm2_vanished_blank_cell_is_rewritten_and_other_runs_stay_cached() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let before = term.backend().buffer().clone();
    let slots = icon_render::frame_slots();
    let before_runs = expected_iterm_runs(&slots, &before);
    assert!(
        before_runs.len() > 1,
        "the frame needs several runs for the cache assertion"
    );
    let mut first = Vec::new();
    app.flush_icon_strip_overlays_to(&before, &mut first);
    assert!(!first.is_empty());

    // Pick a one-cell-tall run (for example a tab or header action icon) and
    // make its blank cell stop matching the slot without turning it into
    // text: the icon vanished while ratatui's diff leaves that blank cell
    // unchanged, exactly what can leave a cached picture behind in iTerm2.
    let (&(x, top), _) = before_runs
        .iter()
        .find(|&(_, &rows)| rows == 1)
        .expect("a one-row icon run");
    let mut after = before.clone();
    after[(x, top)].fg = ratatui::style::Color::Rgb(1, 2, 3);
    let after_runs = expected_iterm_runs(&slots, &after);
    assert!(!after_runs.contains_key(&(x, top)), "the run vanished");
    assert_eq!(
        after[(x, top)].symbol(),
        " ",
        "the cell stays blank, so ratatui may skip writing it"
    );

    app.prime_icon_strip_clear(&after);
    assert!(
        !app.icon_strip_clear_pending(),
        "a vanished blank cell must not arm a full-screen wipe"
    );
    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(&after, &mut out);
    let payload = String::from_utf8_lossy(&out);
    assert!(
        payload.contains(&format!("\x1b[{};{}H", top + 1, x + 1)) && payload.contains(" \x1b[0m"),
        "the vanished blank cell must be rewritten in place: {payload:?}"
    );
    assert!(
        payload.contains("\x1b[?25l\x1b[s") && payload.contains("\x1b[u"),
        "the rewrite must restore the cursor: {payload:?}"
    );
    assert!(
        !payload.contains("\x1b[2J"),
        "no full-screen wipe for a vanished icon: {payload:?}"
    );
    assert!(
        iterm_images(&payload).len() < before_runs.len(),
        "unchanged runs must stay cached: sent {:?} of {}",
        iterm_images(&payload),
        before_runs.len()
    );
    assert!(!app.icon_strip_clear_pending());
    assert!(!app.consume_icon_strip_image_clear());

    let mut settled = Vec::new();
    app.flush_icon_strip_overlays_to(&after, &mut settled);
    assert!(
        settled.is_empty(),
        "settled frame re-sent {}",
        settled.len()
    );
    assert!(!app.consume_icon_strip_image_clear());
}

#[test]
fn iterm2_resize_is_primed_before_the_frame_clear() {
    icon_render::warm_atlas();
    let (_tmp, mut app) = icon_workspace();
    app.inline_protocol = InlineImageProtocol::ITerm2;
    app.cell_pixel = Some((8, 16));
    app.focus = Pane::Tree;
    let term = draw_for_terminal(&mut app, 120, 32);
    let buf = term.backend().buffer().clone();
    let mut first = Vec::new();
    app.flush_icon_strip_overlays_to(&buf, &mut first);
    assert!(!first.is_empty());

    app.cell_pixel = Some((10, 20));
    let term = draw_for_terminal(&mut app, 120, 32);
    let resized = term.backend().buffer().clone();
    app.prime_icon_strip_clear(&resized);
    assert!(
        app.icon_strip_clear_pending(),
        "a font zoom/resize must arm the wipe before the clear pass"
    );
    assert!(app.consume_icon_strip_image_clear());
    app.forget_sent_images();
    let mut out = Vec::new();
    app.flush_icon_strip_overlays_to(&resized, &mut out);
    assert!(
        !out.is_empty(),
        "the same frame must repaint after the primed wipe"
    );
    assert!(!app.icon_strip_clear_pending());
    assert!(!app.consume_icon_strip_image_clear());

    // The new geometry is settled: subsequent frames neither wipe nor resend.
    let mut quiet = Vec::new();
    app.flush_icon_strip_overlays_to(&resized, &mut quiet);
    assert!(quiet.is_empty());
}
