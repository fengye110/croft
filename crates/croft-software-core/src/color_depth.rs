//! The terminal's colour depth, and the pass that fits a frame to it
//! (#1433). Themes, syntax colours and terminal panes all paint
//! `Color::Rgb`, which ratatui writes as 24-bit SGR (`38;2;r;g;b`). A
//! terminal that only knows the 256-colour palette (Terminal.app before
//! macOS 26, `screen`, PuTTY's defaults) or the 16 ANSI colours (the Linux
//! console) draws those wrong or not at all, so below truecolor every
//! `Rgb` in the frame is mapped to the nearest colour the terminal has.
//!
//! The same pass drops underline colours where the terminal cannot read
//! them (#2661): see [`underline_colors_supported`].

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

/// xterm's default RGB for the 16 ANSI colours, in SGR order: black, red,
/// green, yellow, blue, magenta, cyan, white, then their bright variants.
const ANSI16: [(Color, (u8, u8, u8)); 16] = [
    (Color::Black, (0, 0, 0)),
    (Color::Red, (205, 0, 0)),
    (Color::Green, (0, 205, 0)),
    (Color::Yellow, (205, 205, 0)),
    (Color::Blue, (0, 0, 238)),
    (Color::Magenta, (205, 0, 205)),
    (Color::Cyan, (0, 205, 205)),
    (Color::Gray, (229, 229, 229)),
    (Color::DarkGray, (127, 127, 127)),
    (Color::LightRed, (255, 0, 0)),
    (Color::LightGreen, (0, 255, 0)),
    (Color::LightYellow, (255, 255, 0)),
    (Color::LightBlue, (92, 92, 255)),
    (Color::LightMagenta, (255, 0, 255)),
    (Color::LightCyan, (0, 255, 255)),
    (Color::White, (255, 255, 255)),
];

/// WCAG 2 relative luminance of an sRGB color (0.0 black ..= 1.0 white).
fn relative_luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let lin = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.039_28 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// WCAG 2 contrast ratio between two colors (1.0 ..= 21.0).
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// The minimum contrast ratio a replacement foreground must keep against the
/// fitted background when a pair that was distinct in truecolor would
/// otherwise quantize to the same palette slot.
const MIN_FG_CONTRAST: f64 = 3.0;

/// WCAG AA contrast for body text painted over a fitted row band.
pub const MIN_TEXT_CONTRAST: f64 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDepth {
    TrueColor,
    Ansi256,
    Ansi16,
}

impl ColorDepth {
    /// The `color_depth` setting's value, when it names a depth.
    pub fn from_setting(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "truecolor" | "24bit" => Some(Self::TrueColor),
            "256" => Some(Self::Ansi256),
            "16" => Some(Self::Ansi16),
            _ => None,
        }
    }

    /// The depth the terminal advertises through its environment. Truecolor
    /// when `COLORTERM` says so, for a terminal known to draw 24-bit colour
    /// (by `TERM_PROGRAM` or `TERM`, which outlive an SSH hop where
    /// `COLORTERM` often does not), and inside tmux, which converts colours
    /// for the terminal outside it. Otherwise 256 colours for a `256color`
    /// `TERM`, and 16 for anything else.
    pub fn detect(env: impl Fn(&str) -> Option<String>) -> Self {
        let var = |name: &str| env(name).unwrap_or_default().to_ascii_lowercase();
        let colorterm = var("COLORTERM");
        if colorterm == "truecolor" || colorterm == "24bit" {
            return Self::TrueColor;
        }
        const TRUECOLOR_PROGRAMS: &[&str] = &[
            "iterm.app",
            "wezterm",
            "ghostty",
            "vscode",
            "tmux",
            "hyper",
            "tabby",
            "warpterminal",
            "rio",
        ];
        if TRUECOLOR_PROGRAMS.contains(&var("TERM_PROGRAM").as_str()) {
            return Self::TrueColor;
        }
        // Windows Terminal names itself only through this variable.
        if env("WT_SESSION").is_some_and(|s| !s.is_empty()) {
            return Self::TrueColor;
        }
        let term = var("TERM");
        const TRUECOLOR_TERMS: &[&str] = &[
            "kitty",
            "ghostty",
            "alacritty",
            "wezterm",
            "foot",
            "contour",
            "rio",
            "direct",
            "truecolor",
            "24bit",
        ];
        if TRUECOLOR_TERMS.iter().any(|t| term.contains(t)) {
            return Self::TrueColor;
        }
        if term.contains("256color") {
            return Self::Ansi256;
        }
        Self::Ansi16
    }

    /// `color` as this depth can show it. Named and indexed colours pass
    /// through, except a 256-palette index on a 16-colour terminal.
    pub fn fit(self, color: Color) -> Color {
        match (self, color) {
            (Self::TrueColor, c) => c,
            (Self::Ansi256, Color::Rgb(r, g, b)) => Color::Indexed(nearest_256(r, g, b)),
            (Self::Ansi16, Color::Rgb(r, g, b)) => nearest_16(r, g, b),
            (Self::Ansi16, Color::Indexed(i)) if i >= 16 => {
                let (r, g, b) = palette_256(i);
                nearest_16(r, g, b)
            }
            (_, c) => c,
        }
    }

    /// Fit every colour of a finished frame to this depth, before ratatui
    /// writes it out. One pass covers the chrome, syntax colours and the
    /// cells terminal panes copied from their programs.
    ///
    /// Fitting foreground and background independently can collapse two
    /// colours that were distinct in truecolor onto the same small-palette
    /// slot (for example a dark theme's status-bar navy and its grey labels
    /// both become ANSI bright black), leaving the text invisible. When that
    /// happens the foreground moves to the nearest palette colour that still
    /// keeps contrast against the fitted background.
    pub fn fit_buffer(self, buffer: &mut Buffer) {
        if self == Self::TrueColor {
            return;
        }
        for cell in &mut buffer.content {
            let (orig_fg, orig_bg) = (cell.fg, cell.bg);
            let fg = self.fit(orig_fg);
            let bg = self.fit(orig_bg);
            cell.underline_color = self.fit(cell.underline_color);
            cell.fg = fg;
            cell.bg = bg;
            // Only rescue a pair that was actually legible before fitting:
            // two equal colours were deliberately invisible (a blanked cell,
            // a solid block) and a hidden cell stays hidden on purpose.
            // Blank cells and fill/separator glyphs (Powerline caps, wide
            // block elements) use the foreground as a fill too; rescuing
            // them would add a stray half-block next to a collapsed pill
            // instead of the seamless edge the theme intends. One-eighth
            // seam strokes (`▁▔▏▕`) are lines, not fills, so they stay
            // eligible: otherwise a surfaces theme loses its panel and
            // side-bar borders on 16-colour terminals.
            if fg == bg
                && orig_fg != orig_bg
                && orig_fg != Color::Reset
                && orig_bg != Color::Reset
                && !cell.modifier.contains(Modifier::HIDDEN)
                && !cell.symbol().trim().is_empty()
                && !is_fill_glyph(cell.symbol())
                && let Some(fixed) = self.readable_fg(orig_fg, bg)
            {
                cell.fg = fixed;
            }
        }
    }

    /// The RGB a terminal at this depth paints for `color` after fitting;
    /// `None` for `Color::Reset` or terminal-owned slots.
    pub fn shown_rgb(self, color: Color) -> Option<(u8, u8, u8)> {
        fitted_rgb(self.fit(color))
    }

    /// Fit `fg` to this depth and, for a cell on `bg`, choose the closest
    /// colour at this depth that keeps at least `min_contrast` against `bg`
    /// as this depth paints both. A near-neutral ink prefers a neutral
    /// candidate so grey text does not acquire a hue merely to clear the
    /// threshold. Used by surfaces rows that adopt a named ANSI band in
    /// 16-colour mode, where the regular truecolor ink lift cannot predict
    /// the final fitted contrast.
    pub fn readable_fg_against(self, fg: Color, bg: Color, min_contrast: f64) -> Color {
        let fitted = self.fit(fg);
        let Some(bg_rgb) = self.shown_rgb(bg) else {
            return fitted;
        };
        let Some(fg_rgb) = self.shown_rgb(fg) else {
            return fitted;
        };
        if contrast_ratio(fg_rgb, bg_rgb) >= min_contrast {
            return fitted;
        }
        let neutral_orig = {
            let max = fg_rgb.0.max(fg_rgb.1).max(fg_rgb.2);
            let min = fg_rgb.0.min(fg_rgb.1).min(fg_rgb.2);
            max - min <= 24
        };
        let mut best: Option<(u32, Color)> = None;
        let mut best_neutral: Option<(u32, Color)> = None;
        let mut consider = |cand: Color, cand_rgb: (u8, u8, u8)| {
            if contrast_ratio(cand_rgb, bg_rgb) < min_contrast {
                return;
            }
            let d = distance(fg_rgb, cand_rgb);
            if best.is_none_or(|(best_d, _)| d < best_d) {
                best = Some((d, cand));
            }
            if cand_rgb.0 == cand_rgb.1
                && cand_rgb.1 == cand_rgb.2
                && best_neutral.is_none_or(|(best_d, _)| d < best_d)
            {
                best_neutral = Some((d, cand));
            }
        };
        match self {
            Self::TrueColor => {}
            Self::Ansi16 => {
                for &(cand, cand_rgb) in &ANSI16 {
                    consider(cand, cand_rgb);
                }
            }
            Self::Ansi256 => {
                for i in 16..=255u8 {
                    consider(Color::Indexed(i), palette_256(i));
                }
            }
        }
        if neutral_orig {
            best_neutral.or(best).map_or(fitted, |(_, color)| color)
        } else {
            best.map_or(fitted, |(_, color)| color)
        }
    }

    /// The palette colour closest to `orig` that keeps at least
    /// [`MIN_FG_CONTRAST`] against the already-fitted `bg`, used when both
    /// sides of a cell quantized to the same slot. `None` when `bg` is a
    /// terminal-themed colour whose RGB this depth cannot know.
    fn readable_fg(self, orig: Color, bg: Color) -> Option<Color> {
        let bg_rgb = fitted_rgb(bg)?;
        let orig_rgb = color_rgb(orig)?;
        let mut best: Option<(u32, Color)> = None;
        let mut consider = |cand: Color, cand_rgb: (u8, u8, u8)| {
            if contrast_ratio(cand_rgb, bg_rgb) < MIN_FG_CONTRAST {
                return;
            }
            let d = distance(orig_rgb, cand_rgb);
            if best.is_none_or(|(best_d, _)| d < best_d) {
                best = Some((d, cand));
            }
        };
        match self {
            Self::TrueColor => return None,
            Self::Ansi16 => {
                for &(cand, cand_rgb) in &ANSI16 {
                    consider(cand, cand_rgb);
                }
            }
            Self::Ansi256 => {
                for i in 16..=255u8 {
                    consider(Color::Indexed(i), palette_256(i));
                }
            }
        }
        best.map(|(_, color)| color)
    }
}

/// The known RGB of a colour after fitting: xterm's default for a named
/// ANSI colour, or the standard cube/ramp for an indexed colour >= 16.
/// Indexed 0..16 and Reset belong to the terminal's own palette and are
/// unknowable here.
fn fitted_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Indexed(i) if i >= 16 => Some(palette_256(i)),
        other => ANSI16
            .iter()
            .find(|(name, _)| *name == other)
            .map(|(_, rgb)| *rgb),
    }
}

/// The RGB to measure a pre-fit colour's distance from.
fn color_rgb(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        Color::Indexed(i) if i >= 16 => Some(palette_256(i)),
        other => fitted_rgb(other),
    }
}

/// Whether `sym` is a fill or separator glyph whose foreground is a surface
/// colour rather than text ink: Powerline separators (U+E0B0..=U+E0D4) and
/// block elements (U+2580..=U+259F), except the one-eighth hairline strokes
/// (`▁▔▏▕`), whose foreground is the seam line itself. The icon atlas keeps
/// its Powerline caps as PUA tokens until after colour fitting, so both the
/// token and its plain block fallback are covered.
fn is_fill_glyph(sym: &str) -> bool {
    sym.chars().any(|c| {
        matches!(c, '\u{e0b0}'..='\u{e0d4}')
            || (matches!(c, '\u{2580}'..='\u{259f}')
                && !matches!(c, '\u{2581}' | '\u{2594}' | '\u{258f}' | '\u{2595}'))
    })
}

/// The variable that carries [`underline_colors_supported`]'s answer to a
/// croft that draws into the same terminal from elsewhere: over SSH or in a
/// dev container, where the terminal's own variables do not follow. `1` or
/// `0`; a user may also set it for a terminal the list below leaves out.
pub const UNDERLINE_COLORS_ENV: &str = "CROFT_UNDERLINE_COLORS";

/// Whether the terminal reads underline colours (SGR 58, #2661). One that
/// does not skips the 58 and reads the numbers after it as codes of its own:
/// in xterm `58;5;8` turns on blink and hides the text (code 8) for the rest
/// of the frame. So underline colours go only to terminals known to read
/// them: [`UNDERLINE_COLORS_ENV`] when set, then `TERM_PROGRAM` or `TERM`,
/// tmux (which converts them for the terminal outside it), and VTE 0.52 or
/// newer (GNOME Terminal and others). `COLORTERM` says nothing here: xterm
/// draws 24-bit colour but not underline colours.
pub fn underline_colors_supported(env: impl Fn(&str) -> Option<String>) -> bool {
    match env(UNDERLINE_COLORS_ENV).as_deref().map(str::trim) {
        Some("1") => return true,
        Some("0") => return false,
        _ => {}
    }
    let var = |name: &str| env(name).unwrap_or_default().to_ascii_lowercase();
    const PROGRAMS: &[&str] = &[
        "iterm.app",
        "wezterm",
        "ghostty",
        "vscode",
        "tmux",
        "rio",
        "croft",
    ];
    if PROGRAMS.contains(&var("TERM_PROGRAM").as_str()) {
        return true;
    }
    const TERMS: &[&str] = &[
        "kitty",
        "ghostty",
        "alacritty",
        "wezterm",
        "foot",
        "contour",
        "rio",
        "tmux",
    ];
    let term = var("TERM");
    if TERMS.iter().any(|t| term.contains(t)) {
        return true;
    }
    var("VTE_VERSION").parse::<u32>().is_ok_and(|v| v >= 5200)
}

/// Clear every underline colour in a finished frame, for a terminal that
/// cannot read them: the underline stays, in the text's own colour.
pub fn drop_underline_colors(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        cell.underline_color = Color::Reset;
    }
}

/// Removes underline colours (SGR 58) from a byte stream on its way to a
/// terminal that cannot read them (#2661), for the bytes croft does not draw
/// itself: a persistent session's output, shared by every attached client,
/// is filtered per client. Only `ESC [ … m` sequences change; everything
/// else, pictures and OSC strings included, passes through byte for byte.
/// A sequence split across two writes is held until its end arrives.
#[derive(Default)]
pub struct UnderlineColorFilter {
    pending: Vec<u8>,
}

impl UnderlineColorFilter {
    /// A sequence longer than this without its final byte is not one croft
    /// writes; it is passed on as it came.
    const LONGEST: usize = 256;

    /// Append `input` to `out` with every underline colour removed.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let joined;
        let data: &[u8] = if self.pending.is_empty() {
            input
        } else {
            self.pending.extend_from_slice(input);
            joined = std::mem::take(&mut self.pending);
            &joined
        };
        let mut at = 0;
        while let Some(found) = memchr::memchr(0x1b, &data[at..]) {
            let esc = at + found;
            out.extend_from_slice(&data[at..esc]);
            if esc + 1 == data.len() {
                self.pending.extend_from_slice(&data[esc..]);
                return;
            }
            if data[esc + 1] != b'[' {
                out.push(0x1b);
                at = esc + 1;
                continue;
            }
            let body = esc + 2;
            let Some(end) = data[body..].iter().position(|b| (0x40..=0x7e).contains(b)) else {
                if data.len() - esc > Self::LONGEST {
                    out.extend_from_slice(&data[esc..]);
                } else {
                    self.pending.extend_from_slice(&data[esc..]);
                }
                return;
            };
            let fin = body + end;
            let params = &data[body..fin];
            match (data[fin], without_underline_color(params)) {
                (b'm', Some(kept)) if kept.is_empty() => {}
                (b'm', Some(kept)) => {
                    out.extend_from_slice(b"\x1b[");
                    out.extend_from_slice(&kept);
                    out.push(b'm');
                }
                _ => out.extend_from_slice(&data[esc..=fin]),
            }
            at = fin + 1;
        }
        out.extend_from_slice(&data[at..]);
    }
}

/// `params` of an SGR sequence with its underline colours removed, or `None`
/// when it holds none (or is not plain SGR parameters). `58;5;n` and
/// `58;2;r;g;b` take their arguments with them; `38` and `48` keep theirs, so
/// a `58` that is a colour index (`38;5;58`) stays.
fn without_underline_color(params: &[u8]) -> Option<Vec<u8>> {
    if !params
        .iter()
        .all(|b| b.is_ascii_digit() || *b == b';' || *b == b':')
    {
        return None;
    }
    let fields: Vec<&[u8]> = params.split(|b| *b == b';').collect();
    let mut kept: Vec<&[u8]> = Vec::with_capacity(fields.len());
    let mut changed = false;
    let mut i = 0;
    while i < fields.len() {
        let field = fields[i];
        let head = field.split(|b| *b == b':').next().unwrap_or_default();
        let span = if field.contains(&b':') {
            1
        } else {
            match (head, fields.get(i + 1).copied()) {
                (b"38" | b"48" | b"58", Some(b"5")) => 3,
                (b"38" | b"48" | b"58", Some(b"2")) => 5,
                _ => 1,
            }
        };
        let group = &fields[i..(i + span).min(fields.len())];
        if head == b"58" {
            changed = true;
        } else {
            kept.extend_from_slice(group);
        }
        i += span;
    }
    changed.then(|| kept.join(&b';'))
}

/// The xterm colour cube's six levels per channel.
const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

fn distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2) as u32;
    d(a.0, b.0) + d(a.1, b.1) + d(a.2, b.2)
}

/// The index of the closest colour among the 6×6×6 cube (16-231) and the
/// grey ramp (232-255). The 16 system colours are left out: terminals
/// theme them, so their RGB is not known.
fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    let level = |v: u8| {
        (0..6)
            .min_by_key(|&i| (i32::from(CUBE[i]) - i32::from(v)).abs())
            .unwrap_or(0)
    };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube_index = 16 + 36 * ri + 6 * gi + bi;
    let cube = (CUBE[ri], CUBE[gi], CUBE[bi]);
    let avg = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let grey_step = ((avg.saturating_sub(8) + 5) / 10).min(23) as u8;
    let grey_level = 8 + 10 * grey_step;
    let grey = (grey_level, grey_level, grey_level);
    if distance((r, g, b), grey) < distance((r, g, b), cube) {
        232 + grey_step
    } else {
        cube_index as u8
    }
}

/// The RGB of a 256-palette index from 16 up.
pub fn palette_256(i: u8) -> (u8, u8, u8) {
    if i >= 232 {
        let v = 8 + 10 * (i - 232);
        return (v, v, v);
    }
    let i = i.saturating_sub(16) as usize;
    (CUBE[i / 36], CUBE[(i / 6) % 6], CUBE[i % 6])
}

/// The closest of the 16 ANSI colours, by xterm's default values for them.
///
/// Plain RGB distance sends every bright pastel syntax ink to ANSI grey:
/// Vim Desert's green functions and variables, yellow keywords, red strings
/// and cyan comments all sit closer to `#7f7f7f`/`#e5e5e5` than to any of
/// the saturated ANSI slots, so a 16-colour terminal paints the whole file
/// monochrome. Vivid inks pick their nearest hue family first, then the
/// closer normal/bright slot in that family. Dark and near-neutral chrome
/// (backgrounds, muted labels, `#ebdbb2`-like inks) still take the plain
/// nearest match and stay on the grey ramp.
fn nearest_16(r: u8, g: u8, b: u8) -> Color {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let chroma = u16::from(max) - u16::from(min);
    if max >= 160 && chroma >= 64 {
        if let Some(c) = nearest_16_vivid(r, g, b) {
            return c;
        }
    }
    ANSI16
        .iter()
        .min_by_key(|(_, rgb)| distance((r, g, b), *rgb))
        .map_or(Color::Reset, |(c, _)| *c)
}

/// Pick the ANSI family at the input's hue (red, yellow, green, cyan, blue,
/// magenta — the normal/bright pair indexes into [`ANSI16`]), then the slot
/// in that pair closest to the original RGB. Only called for vivid colours by
/// [`nearest_16`].
fn nearest_16_vivid(r: u8, g: u8, b: u8) -> Option<Color> {
    const HUES: [[usize; 2]; 6] = [[1, 9], [3, 11], [2, 10], [6, 14], [4, 12], [5, 13]];
    let rf = f32::from(r) / 255.0;
    let gf = f32::from(g) / 255.0;
    let bf = f32::from(b) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let chroma = max - min;
    if chroma <= 0.0 {
        return None;
    }
    let h6 = if max == rf {
        ((gf - bf) / chroma).rem_euclid(6.0)
    } else if max == gf {
        (bf - rf) / chroma + 2.0
    } else {
        (rf - gf) / chroma + 4.0
    };
    let family = ((h6 + 0.5).floor() as usize) % 6;
    HUES[family]
        .iter()
        .map(|&i| (distance((r, g, b), ANSI16[i].1), ANSI16[i].0))
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::contrast_ratio;
    use super::{
        ColorDepth, MIN_FG_CONTRAST, UNDERLINE_COLORS_ENV, UnderlineColorFilter,
        drop_underline_colors, fitted_rgb, underline_colors_supported,
    };
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier};

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    fn filtered(chunks: &[&[u8]]) -> Vec<u8> {
        let mut filter = UnderlineColorFilter::default();
        let mut out = Vec::new();
        for chunk in chunks {
            filter.feed(chunk, &mut out);
        }
        out
    }

    /// #1433: environment detection and `color_depth` setting resolution cover
    /// truecolor (`COLORTERM`, known terminals, tmux, `WT_SESSION`), 256-color
    /// terminals, and 16-color/unknown fallbacks.
    #[test]
    fn detect_and_setting_resolve_color_depth() {
        let cases: &[(&[(&str, &str)], ColorDepth)] = &[
            (
                &[("COLORTERM", "truecolor"), ("TERM", "xterm-256color")],
                ColorDepth::TrueColor,
            ),
            (
                &[("COLORTERM", "24bit"), ("TERM", "xterm-256color")],
                ColorDepth::TrueColor,
            ),
            (
                &[("COLORTERM", "TrueColor"), ("TERM", "xterm-256color")],
                ColorDepth::TrueColor,
            ),
            (&[("TERM", "xterm-ghostty")], ColorDepth::TrueColor),
            (&[("TERM", "xterm-kitty")], ColorDepth::TrueColor),
            (&[("TERM", "alacritty")], ColorDepth::TrueColor),
            (
                &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "iTerm.app")],
                ColorDepth::TrueColor,
            ),
            (
                &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "WezTerm")],
                ColorDepth::TrueColor,
            ),
            (
                &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "vscode")],
                ColorDepth::TrueColor,
            ),
            (
                &[("TERM", "tmux-256color"), ("TERM_PROGRAM", "tmux")],
                ColorDepth::TrueColor,
            ),
            (
                &[("TERM", "xterm-256color"), ("WT_SESSION", "abc")],
                ColorDepth::TrueColor,
            ),
            (&[("TERM", "xterm-256color")], ColorDepth::Ansi256),
            (
                &[
                    ("TERM", "xterm-256color"),
                    ("TERM_PROGRAM", "Apple_Terminal"),
                ],
                ColorDepth::Ansi256,
            ),
            (&[("TERM", "screen-256color")], ColorDepth::Ansi256),
            (&[("TERM", "linux")], ColorDepth::Ansi16),
            (&[], ColorDepth::Ansi16),
        ];
        for (vars, expected) in cases {
            assert_eq!(ColorDepth::detect(env(vars)), *expected, "{vars:?}");
        }

        for (setting, expected) in [
            ("truecolor", Some(ColorDepth::TrueColor)),
            ("24bit", Some(ColorDepth::TrueColor)),
            ("256", Some(ColorDepth::Ansi256)),
            ("16", Some(ColorDepth::Ansi16)),
            ("auto", None),
            ("88", None),
        ] {
            assert_eq!(ColorDepth::from_setting(setting), expected, "{setting}");
        }
    }

    /// #1433: `ColorDepth::fit` maps RGB to the nearest 256-palette index or
    /// 16-color ANSI name while passing native/reset colors through untouched.
    #[test]
    fn fit_maps_rgb_and_preserves_native_colors() {
        let cases = [
            (
                ColorDepth::Ansi256,
                Color::Rgb(0x1e, 0x1e, 0x1e),
                Color::Indexed(234),
            ),
            (ColorDepth::Ansi256, Color::Rgb(0, 0, 0), Color::Indexed(16)),
            (
                ColorDepth::Ansi256,
                Color::Rgb(255, 255, 255),
                Color::Indexed(231),
            ),
            (
                ColorDepth::Ansi256,
                Color::Rgb(255, 0, 0),
                Color::Indexed(196),
            ),
            (
                ColorDepth::Ansi256,
                Color::Rgb(0x56, 0x9c, 0xd6),
                Color::Indexed(74),
            ),
            (
                ColorDepth::Ansi256,
                Color::Indexed(200),
                Color::Indexed(200),
            ),
            (
                ColorDepth::Ansi16,
                Color::Rgb(0x1e, 0x1e, 0x1e),
                Color::Black,
            ),
            (ColorDepth::Ansi16, Color::Rgb(250, 10, 10), Color::LightRed),
            (ColorDepth::Ansi16, Color::Indexed(231), Color::White),
            (ColorDepth::Ansi16, Color::Indexed(1), Color::Indexed(1)),
            (
                ColorDepth::TrueColor,
                Color::Rgb(1, 2, 3),
                Color::Rgb(1, 2, 3),
            ),
        ];
        for (depth, input, expected) in cases {
            assert_eq!(depth.fit(input), expected, "{depth:?} {input:?}");
        }
        for depth in [ColorDepth::Ansi256, ColorDepth::Ansi16] {
            for c in [Color::Reset, Color::Red, Color::Indexed(7)] {
                assert_eq!(depth.fit(c), c, "{depth:?} {c:?}");
            }
        }
    }

    /// 16-color fitting keeps vivid syntax hues instead of collapsing every
    /// pastel ink into ANSI grey: Vim Desert256's green functions/variables,
    /// yellow keywords/types, red strings and cyan comments stay distinct,
    /// while grey text and dark chrome keep the grey ramp.
    #[test]
    fn ansi16_keeps_vivid_syntax_hues() {
        for (input, expected, label) in [
            (
                Color::Rgb(0x98, 0xfb, 0x98),
                Color::LightGreen,
                "Desert256 function/variable",
            ),
            (
                Color::Rgb(0xf0, 0xe6, 0x8c),
                Color::LightYellow,
                "Desert256 keyword",
            ),
            (
                Color::Rgb(0xff, 0xa0, 0xa0),
                Color::LightRed,
                "Desert256 string",
            ),
            (
                Color::Rgb(0x87, 0xce, 0xeb),
                Color::Cyan,
                "Desert256 comment",
            ),
            (
                Color::Rgb(0xbd, 0xb7, 0x6b),
                Color::Yellow,
                "Desert256 type",
            ),
            (Color::Rgb(0xcc, 0xcc, 0xcc), Color::Gray, "plain fg"),
            (Color::Rgb(0xff, 0xff, 0xff), Color::White, "white"),
            (
                Color::Rgb(0xeb, 0xdb, 0xb2),
                Color::Gray,
                "near-neutral cream ink keeps grey",
            ),
        ] {
            assert_eq!(ColorDepth::Ansi16.fit(input), expected, "{label}");
        }
        // Dark/near-neutral chrome stays on the grey ramp: backgrounds and
        // muted labels do not turn vivid.
        assert_eq!(
            ColorDepth::Ansi16.fit(Color::Rgb(0x1e, 0x3a, 0x6e)),
            Color::DarkGray
        );
        assert_eq!(
            ColorDepth::Ansi16.fit(Color::Rgb(0x9a, 0xa4, 0xb8)),
            Color::DarkGray
        );
    }

    /// 16-colour fitting keeps the one-eighth hairline strokes a `surfaces`
    /// theme draws pane seams and borders with. Dark 2026's #2a2b2c hairline
    /// and #121314 canvas both quantize to ANSI black; rescuing the seam ink
    /// turns those borders into ANSI dark grey instead of making the panel
    /// and side-bar borders disappear.
    #[test]
    fn ansi16_keeps_hairline_seams_visible() {
        let canvas = Color::Rgb(0x12, 0x13, 0x14);
        let hairline = Color::Rgb(0x2a, 0x2b, 0x2c);
        assert_eq!(ColorDepth::Ansi16.fit(canvas), Color::Black);
        assert_eq!(ColorDepth::Ansi16.fit(hairline), Color::Black);
        let strokes = ["\u{2581}", "\u{2594}", "\u{258f}", "\u{2595}"];
        let mut buf = Buffer::empty(Rect::new(0, 0, strokes.len() as u16, 1));
        for (i, sym) in strokes.iter().enumerate() {
            let cell = &mut buf[(i as u16, 0)];
            cell.set_symbol(sym);
            cell.fg = hairline;
            cell.bg = canvas;
        }
        ColorDepth::Ansi16.fit_buffer(&mut buf);
        for (i, sym) in strokes.iter().enumerate() {
            let cell = &buf[(i as u16, 0)];
            assert_ne!(cell.fg, cell.bg, "{sym:?} seam vanished into its surface");
            assert_eq!(cell.fg, Color::DarkGray, "{sym:?}");
        }

        // Wider block fills stay merged with the surface they paint: only
        // the one-eighth seam strokes are lines.
        let mut fill = Buffer::empty(Rect::new(0, 0, 2, 1));
        for (i, sym) in ["\u{2580}", "\u{258c}"].iter().enumerate() {
            let cell = &mut fill[(i as u16, 0)];
            cell.set_symbol(sym);
            cell.fg = hairline;
            cell.bg = canvas;
        }
        ColorDepth::Ansi16.fit_buffer(&mut fill);
        for cell in &fill.content {
            assert_eq!(cell.fg, cell.bg);
        }
    }

    /// Fitting fg and bg independently used to collapse One Dark Pro's
    /// status-bar navy and its muted/dim label greys onto the same ANSI
    /// bright black, making the labels vanish. A pair that was distinct in
    /// truecolor must stay distinct and readable after fitting.
    #[test]
    fn fit_buffer_keeps_collapsed_foreground_readable() {
        let bg = Color::Rgb(0x1e, 0x3a, 0x6e);
        let labels = [
            Color::Rgb(0x9a, 0xa4, 0xb8), // muted
            Color::Rgb(0x50, 0x64, 0x8c), // dim
        ];
        assert_eq!(ColorDepth::Ansi16.fit(bg), Color::DarkGray);
        for label in labels {
            assert_eq!(ColorDepth::Ansi16.fit(label), Color::DarkGray);
        }
        let mut buf = Buffer::empty(Rect::new(0, 0, labels.len() as u16, 1));
        for (i, label) in labels.into_iter().enumerate() {
            let cell = &mut buf[(i as u16, 0)];
            cell.set_symbol("x");
            cell.fg = label;
            cell.bg = bg;
        }
        ColorDepth::Ansi16.fit_buffer(&mut buf);
        let bg_rgb = fitted_rgb(Color::DarkGray).unwrap();
        for cell in &buf.content {
            assert_ne!(cell.fg, cell.bg, "label collapsed into status bar");
            let fg_rgb = fitted_rgb(cell.fg).expect("fitted fg has known RGB");
            assert!(
                contrast_ratio(fg_rgb, bg_rgb) >= MIN_FG_CONTRAST,
                "label {:?} lacks contrast on {:?}",
                cell.fg,
                cell.bg
            );
        }

        // The same rescue applies to the 256-colour palette when two
        // distinct RGBs land on the same cube slot.
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        let bg = Color::Rgb(0x1e, 0x3a, 0x6e);
        let fg = Color::Rgb(0x1e, 0x3a, 0x6f);
        assert_eq!(ColorDepth::Ansi256.fit(bg), ColorDepth::Ansi256.fit(fg));
        buf[(0, 0)].set_symbol("x");
        buf[(0, 0)].fg = fg;
        buf[(0, 0)].bg = bg;
        ColorDepth::Ansi256.fit_buffer(&mut buf);
        assert_ne!(buf[(0, 0)].fg, buf[(0, 0)].bg);

        // Equal colours are intentional invisibility (a fill block, a blanked
        // cell) and must not be rescued; nor is a hidden password cell.
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        buf[(0, 0)].fg = bg;
        buf[(0, 0)].bg = bg;
        buf[(1, 0)].fg = Color::Rgb(0x9a, 0xa4, 0xb8);
        buf[(1, 0)].bg = bg;
        buf[(1, 0)].modifier = Modifier::HIDDEN;
        ColorDepth::Ansi16.fit_buffer(&mut buf);
        assert_eq!(buf[(0, 0)].fg, buf[(0, 0)].bg);
        assert_eq!(buf[(1, 0)].fg, buf[(1, 0)].bg);

        // Fill/separator glyphs (Powerline caps, block elements) and blank
        // cells keep their collapsed foreground so no stray half-block is
        // painted beside a pill; ordinary text and icon tokens are rescued.
        let selection = Color::Rgb(0x3e, 0x44, 0x51);
        let cells: [(&str, bool); 5] = [
            ("\u{e0b4}", false),
            ("\u{258c}", false),
            ("x", true),
            (" ", false),
            ("\u{ea87}", true),
        ];
        let mut buf = Buffer::empty(Rect::new(0, 0, cells.len() as u16, 1));
        for (i, (sym, _)) in cells.iter().enumerate() {
            let cell = &mut buf[(i as u16, 0)];
            cell.set_symbol(sym);
            cell.fg = selection;
            cell.bg = bg;
        }
        ColorDepth::Ansi16.fit_buffer(&mut buf);
        for (i, (sym, rescued)) in cells.iter().enumerate() {
            let cell = &buf[(i as u16, 0)];
            assert_eq!(
                cell.fg != cell.bg,
                *rescued,
                "{sym:?} rescue state on {:?}/{:?}",
                cell.fg,
                cell.bg
            );
        }
    }

    /// #1433 / #2661: frame buffer passes leave truecolor untouched, fit RGB
    /// channels below truecolor, and clear underline colors without dropping
    /// the underline modifier or foreground.
    #[test]
    fn buffer_passes_fit_colors_and_drop_underline_colors() {
        let mut tc = Buffer::empty(Rect::new(0, 0, 2, 1));
        tc.content[0].fg = Color::Rgb(1, 2, 3);
        let before = tc.clone();
        ColorDepth::TrueColor.fit_buffer(&mut tc);
        assert_eq!(tc, before);

        let mut ul = Buffer::empty(Rect::new(0, 0, 2, 1));
        ul.content[0].underline_color = Color::Rgb(0x4f, 0xb1, 0xa6);
        ul.content[0].modifier = Modifier::UNDERLINED;
        ul.content[0].fg = Color::Rgb(1, 2, 3);
        drop_underline_colors(&mut ul);
        assert_eq!(ul.content[0].underline_color, Color::Reset);
        assert_eq!(ul.content[0].modifier, Modifier::UNDERLINED);
        assert_eq!(ul.content[0].fg, Color::Rgb(1, 2, 3));

        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        for cell in &mut buf.content {
            cell.fg = Color::Rgb(0x1e, 0x1e, 0x1e);
            cell.bg = Color::Rgb(0, 0, 0);
            cell.underline_color = Color::Rgb(255, 0, 0);
        }
        ColorDepth::Ansi256.fit_buffer(&mut buf);
        for cell in &buf.content {
            assert_eq!(cell.fg, Color::Indexed(234));
            assert_eq!(cell.bg, Color::Indexed(16));
            assert_eq!(cell.underline_color, Color::Indexed(196));
        }
    }

    /// #2661: underline color support checks the explicit carried env override
    /// first, then known terminals and VTE >= 0.52 (ignoring `COLORTERM`).
    #[test]
    fn underline_colors_supported_checks_override_and_terminal_env() {
        let cases: &[(&[(&str, &str)], bool)] = &[
            (&[("TERM", "xterm")], false),
            (
                &[("TERM", "xterm-256color"), ("COLORTERM", "truecolor")],
                false,
            ),
            (&[("TERM", "linux")], false),
            (&[("TERM", "screen-256color")], false),
            (
                &[
                    ("TERM_PROGRAM", "Apple_Terminal"),
                    ("TERM", "xterm-256color"),
                ],
                false,
            ),
            (&[], false),
            (&[("TERM_PROGRAM", "iTerm.app")], true),
            (&[("TERM_PROGRAM", "WezTerm")], true),
            (&[("TERM_PROGRAM", "ghostty")], true),
            (&[("TERM_PROGRAM", "vscode")], true),
            (&[("TERM_PROGRAM", "tmux")], true),
            (&[("TERM_PROGRAM", "croft")], true),
            (&[("TERM", "xterm-kitty")], true),
            (&[("TERM", "alacritty")], true),
            (&[("TERM", "foot")], true),
            (&[("TERM", "tmux-256color")], true),
            (&[("TERM", "xterm-256color"), ("VTE_VERSION", "7600")], true),
            (
                &[("TERM", "xterm-256color"), ("VTE_VERSION", "5000")],
                false,
            ),
            (&[("TERM", "xterm"), (UNDERLINE_COLORS_ENV, "1")], true),
            (
                &[("TERM_PROGRAM", "ghostty"), (UNDERLINE_COLORS_ENV, "0")],
                false,
            ),
            (
                &[("TERM_PROGRAM", "ghostty"), (UNDERLINE_COLORS_ENV, "maybe")],
                true,
            ),
        ];
        for (vars, expected) in cases {
            assert_eq!(underline_colors_supported(env(vars)), *expected, "{vars:?}");
        }
    }

    #[test]
    fn the_filter_removes_underline_colours_and_nothing_else() {
        let cases: &[(&[u8], &[u8])] = &[
            (b"a\x1b[58;5;8mb", b"ab"),
            (b"a\x1b[58;2;1;2;3mb", b"ab"),
            (b"a\x1b[58:2::1:2:3mb", b"ab"),
            (b"\x1b[4;58;5;8mx", b"\x1b[4mx"),
            (b"\x1b[1;58;2;9;9;9;3mx", b"\x1b[1;3mx"),
            // A colour index of 58 is a colour, not code 58.
            (b"\x1b[38;5;58mx", b"\x1b[38;5;58mx"),
            (b"\x1b[48;2;58;58;58mx", b"\x1b[48;2;58;58;58mx"),
            // Resetting the underline colour, a reset and other sequences.
            (b"\x1b[59m\x1b[m\x1b[0m", b"\x1b[59m\x1b[m\x1b[0m"),
            (b"\x1b[58;5H\x1b[?2026h", b"\x1b[58;5H\x1b[?2026h"),
            // Pictures and OSC strings pass byte for byte.
            (
                b"\x1bP0;1;0q#58;2;1;2;3~\x1b\\",
                b"\x1bP0;1;0q#58;2;1;2;3~\x1b\\",
            ),
            (
                b"\x1b]1337;File=inline=1:AAAA\x07",
                b"\x1b]1337;File=inline=1:AAAA\x07",
            ),
            (
                "caf\u{e9} \u{2014}".as_bytes(),
                "caf\u{e9} \u{2014}".as_bytes(),
            ),
        ];
        for (input, want) in cases {
            assert_eq!(
                filtered(&[input]).as_slice(),
                *want,
                "{}",
                String::from_utf8_lossy(input)
            );
        }
    }

    /// A write may end anywhere, even inside a sequence: the result is the
    /// same however the stream is cut.
    #[test]
    fn the_filter_gives_the_same_bytes_however_the_stream_is_cut() {
        let stream: &[u8] =
            b"tab \x1b[3m\x1b[4m\x1b[58;5;8mname\x1b[24m\x1b[59m rest\x1b[38;5;58m!\x1b[0m\x1b";
        let whole = filtered(&[stream]);
        assert!(
            !String::from_utf8_lossy(&whole).contains("[58;"),
            "{whole:?}"
        );
        for cut in 0..=stream.len() {
            let (a, b) = stream.split_at(cut);
            assert_eq!(filtered(&[a, b]), whole, "cut at {cut}");
        }
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(filtered(&bytes), whole, "one byte at a time");
    }
}
