use base64::Engine;
use image::{ImageBuffer, Rgba, RgbaImage};

// Activity-bar codicons, kept as their upstream `microsoft/vscode-codicons`
// SVG sources and rasterised at the exact icon pixel size in `compose_icon_svg`
// (see `App::init_graphics`). Shipping the vector source rather than a 192×192
// raster keeps the glyphs crisp at any cell size and avoids decoding a
// heavyweight PNG for a 4×2-cell icon (the Source Control icon previously
// reused the 2.18 MB no-repo illustration, which dominated cold-start time).
/// Codicon `file` (single page), the File menu activity-bar icon.
pub const FILE_MENU_SRC_SVG: &[u8] = include_bytes!("../assets/icons/file.svg");
pub const EXPLORER_SRC_SVG: &[u8] = include_bytes!("../assets/icons/files.svg");
pub const SEARCH_SRC_SVG: &[u8] = include_bytes!("../assets/icons/search.svg");
pub const SOURCE_CONTROL_SRC_SVG: &[u8] = include_bytes!("../assets/icons/source-control.svg");
pub const REMOTE_SRC_SVG: &[u8] = include_bytes!("../assets/icons/remote-explorer.svg");
/// Codicon `debug-alt` (bug + play triangle), the Run and Debug activity icon.
pub const RUN_DEBUG_SRC_SVG: &[u8] = include_bytes!("../assets/icons/debug-alt.svg");
/// Codicon `extensions` (four squares, one detached), the Extensions activity icon.
pub const EXTENSIONS_SRC_SVG: &[u8] = include_bytes!("../assets/icons/extensions.svg");
/// Codicon `beaker`, the Testing activity icon.
pub const TESTING_SRC_SVG: &[u8] = include_bytes!("../assets/icons/beaker.svg");
/// The QL mark (#578): the letters QL in a rounded square, croft's own
/// drawing in the codicon outline style, for the CodeQL activity icon.
pub const CODEQL_SRC_SVG: &[u8] = include_bytes!("../assets/icons/ql.svg");
/// Codicon `gear`, the bottom-anchored "Manage" button (Color Theme picker).
pub const SETTINGS_GEAR_SRC_SVG: &[u8] = include_bytes!("../assets/icons/settings_gear.svg");
/// VS Code's title-bar layout codicons for the Customize Layout toolbar.
/// `layout-sidebar-left` / `-off` toggle the primary side bar (filled vs.
/// hollow left pane), `layout-panel` / `-off` toggle the bottom panel, and
/// `layout` is the Customize Layout grid. Rasterised at the toolbar cell box so
/// they render twice the size of a font glyph and match the activity bar.
pub const LAYOUT_SIDEBAR_ON_SRC_SVG: &[u8] =
    include_bytes!("../assets/icons/layout-sidebar-left.svg");
pub const LAYOUT_SIDEBAR_OFF_SRC_SVG: &[u8] =
    include_bytes!("../assets/icons/layout-sidebar-left-off.svg");
pub const LAYOUT_PANEL_ON_SRC_SVG: &[u8] = include_bytes!("../assets/icons/layout-panel.svg");
pub const LAYOUT_PANEL_OFF_SRC_SVG: &[u8] = include_bytes!("../assets/icons/layout-panel-off.svg");
pub const LAYOUT_CUSTOMIZE_SRC_SVG: &[u8] = include_bytes!("../assets/icons/layout.svg");
/// 192x192 white-on-transparent rasterisation of `assets/icons/debug-alt.svg`.
/// Still drives the Run and Debug panel's headline illustration (composed via
/// the PNG path); the activity-bar icon now rasterises the SVG directly.
pub const RUN_DEBUG_SRC_PNG: &[u8] = include_bytes!("../assets/icons/run_debug_src.png");
pub const WELCOME_LOGO_PNG: &[u8] = include_bytes!("../assets/logo-tight-removebg-preview.png");
/// Square (512x512) croft logo, used as the source for the macOS launcher
/// app-bundle icon (`croft install-launcher` rasterises it into an `.icns`).
pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/logo.png");
/// Hero illustration shown in the Source Control sidebar when the
/// workspace isn't a git repo: a stylised file silhouette with the Git
/// Y-fork (three blue rings + curved branch) and a dashed circle, framed
/// by decorative `+` and dot motifs. Bundled as a raster so it renders
/// identically across terminals that support OSC-1337 inline images.
pub const NO_REPO_HERO_PNG: &[u8] = include_bytes!("../assets/icons/no_repo_src.png");
/// Illustration shown inside the Remote Explorer panel's SSH section when
/// no Host entries are present: three stylised server units stacked
/// vertically with a dashed connector to a small terminal box, framed by
/// decorative `+` motifs. Same teal/cyan palette as the rest of the
/// empty-state card. Bundled as a raster so we can paint it via OSC-1337
/// instead of fighting box-drawing characters that never look quite right.
pub const SSH_EMPTY_STATE_PNG: &[u8] = include_bytes!("../assets/icons/ssh_empty_state.png");

/// Share of the 4×2-cell canvas's shorter side an activity-bar icon's glyph
/// fills. The default SVG fit fills ~80%, which leaves almost no bar
/// background between stacked icons at small cell sizes; two fifths keeps a
/// clear gap while staying centred in the unchanged hit block.
pub const ACTIVITY_ICON_GLYPH_PCT: u32 = 40;

const ACTIVE_PILL: Rgba<u8> = Rgba([0x4e, 0x9a, 0xff, 0xff]);
const ACTIVE_TINT: Rgba<u8> = Rgba([0xff, 0xff, 0xff, 0xff]);
const INACTIVE_TINT: Rgba<u8> = Rgba([0x9d, 0xa5, 0xb4, 0xff]);

/// Ink for the activity-bar icon family: the glyph tint in each
/// [`IconState`] plus the selection pill. A baked icon picks its colors here
/// rather than at the render call site, so unlike a styled cell it cannot
/// route through `Theme::ui` on the way out; the caller resolves the active
/// theme's values and passes them in. [`IconInk::default`] is the dark
/// chrome every dark theme renders with. Hardcoding it was issue #225: on a
/// light bar the selected icon came out white on white.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct IconInk {
    /// Resting, unselected glyph (VS Code `activityBar.inactiveForeground`).
    pub inactive: Rgba<u8>,
    /// Selected glyph (`activityBar.foreground`).
    pub active: Rgba<u8>,
    /// A glyph under the pointer. The active ink unless a theme sets a step
    /// of its own ([`IconInk::with_hover`]), so hovered and selected can
    /// differ by more than the pill.
    pub hover: Rgba<u8>,
    /// The selection bar down the icon's left edge
    /// (`activityBar.activeBorder`).
    pub pill: Rgba<u8>,
}

impl Default for IconInk {
    fn default() -> Self {
        Self {
            inactive: INACTIVE_TINT,
            active: ACTIVE_TINT,
            hover: ACTIVE_TINT,
            pill: ACTIVE_PILL,
        }
    }
}

impl IconInk {
    /// Build from the active theme's opaque sRGB values.
    pub fn new(inactive: (u8, u8, u8), active: (u8, u8, u8), pill: (u8, u8, u8)) -> Self {
        let opaque = |(r, g, b): (u8, u8, u8)| Rgba([r, g, b, 0xff]);
        Self {
            inactive: opaque(inactive),
            active: opaque(active),
            hover: opaque(active),
            pill: opaque(pill),
        }
    }

    /// The same ink with its own hover step: Croft Loch lifts a hovered
    /// icon to body text and keeps the brighter ink for the selected one.
    pub fn with_hover(self, (r, g, b): (u8, u8, u8)) -> Self {
        Self {
            hover: Rgba([r, g, b, 0xff]),
            ..self
        }
    }

    /// The glyph tint for `state`: hovered takes the hover ink (the active
    /// one unless a theme set its own, as VS Code lifts a hovered icon to
    /// the foreground color), and the pill tells selected apart.
    fn tint(self, state: IconState) -> Rgba<u8> {
        match state {
            IconState::Active => self.active,
            IconState::Hovered => self.hover,
            IconState::Inactive => self.inactive,
        }
    }
}

/// Compose a runtime-sized icon canvas matching the iTerm2 cell viewport
/// exactly: width × height in physical pixels, bar-bg fill, codicon scaled
/// to a square area centred inside the canvas, optional active blue pill on
/// the left edge. The codicon stays visually square because we sit it in a
/// `min(w,h)` square sub-area; the canvas extra space along the longer
/// axis is filled with bar bg, so the rendered cell area shows zero
/// terminal-default-bg leftover.
/// `off_y_bias` nudges the composed glyph vertically by a pixel count, on top
/// of the default vertical centering, and is clamped so the glyph can never
/// clip past the canvas edges. Positive shifts down, negative up. View icons
/// pass `0`; the bottom-anchored settings gear passes a small positive bias so
/// it sits a touch lower within its cell block (sub-cell precision the
/// whole-cell block anchor can't express).
pub fn compose_icon(
    src_codicon_png: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    is_active: bool,
    ink: IconInk,
    bg: Rgba<u8>,
    off_y_bias: i64,
) -> Result<Vec<u8>, image::ImageError> {
    let codicon =
        image::load_from_memory_with_format(src_codicon_png, image::ImageFormat::Png)?.to_rgba8();
    let (src_w, src_h) = (codicon.width().max(1), codicon.height().max(1));
    let (icon_w, icon_h) = fit_icon_dims(canvas_w, canvas_h, src_w, src_h);
    let scaled = image::imageops::resize(
        &codicon,
        icon_w,
        icon_h,
        image::imageops::FilterType::Lanczos3,
    );
    let tint = ink.tint(if is_active {
        IconState::Active
    } else {
        IconState::Inactive
    });
    let tinted = tint_rgba(&scaled, tint);
    Ok(finish_icon(
        &tinted, canvas_w, canvas_h, is_active, ink.pill, bg, off_y_bias,
    ))
}

/// Visual state of an activity-bar icon, mirroring VS Code's activity bar:
/// `Inactive` is the muted grey resting glyph, `Hovered` brightens it to the
/// active foreground while the pointer is over it (no selection bar), and
/// `Active` is the selected view: bright glyph plus the blue left pill.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconState {
    Inactive,
    Hovered,
    Active,
}

impl IconState {
    /// Whether the blue left selection pill is painted. Only the active
    /// (selected-view) state shows it, so a merely-hovered icon stays
    /// distinguishable from the selected one.
    fn pill(self) -> bool {
        matches!(self, IconState::Active)
    }
}

/// Like [`compose_icon`], but rasterises an SVG codicon directly at the target
/// icon pixel size instead of decoding-then-downscaling a raster source. The
/// glyph is rendered crisp at the exact cell size, tinted, and composed onto
/// the bar-bg canvas identically to the raster path. Returns `None` if the SVG
/// fails to parse or a zero-sized pixmap is requested.
pub fn compose_icon_svg(
    src_svg: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    state: IconState,
    ink: IconInk,
    bg: Rgba<u8>,
    off_y_bias: i64,
) -> Option<Vec<u8>> {
    compose_icon_svg_fit(
        src_svg, canvas_w, canvas_h, state, ink, bg, off_y_bias, None,
    )
}

/// Like [`compose_icon_svg`], but sizes the glyph to `scale_pct` percent of
/// the canvas's shorter side, centred. The activity bar uses this to keep a
/// clear gap between its stacked 4×2-cell icons at small cell sizes, where the
/// default nearly-full fit leaves only a few pixels of bar background between
/// neighbours. Layout toolbar icons keep the default fit.
#[allow(clippy::too_many_arguments)]
pub fn compose_icon_svg_scaled(
    src_svg: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    state: IconState,
    ink: IconInk,
    bg: Rgba<u8>,
    off_y_bias: i64,
    scale_pct: u32,
) -> Option<Vec<u8>> {
    compose_icon_svg_fit(
        src_svg,
        canvas_w,
        canvas_h,
        state,
        ink,
        bg,
        off_y_bias,
        Some(scale_pct),
    )
}

#[allow(clippy::too_many_arguments)]
fn compose_icon_svg_fit(
    src_svg: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    state: IconState,
    ink: IconInk,
    bg: Rgba<u8>,
    off_y_bias: i64,
    scale_pct: Option<u32>,
) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(src_svg, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let (src_w, src_h) = (
        size.width().ceil().max(1.0) as u32,
        size.height().ceil().max(1.0) as u32,
    );
    let (icon_w, icon_h) = match scale_pct {
        Some(pct) => fit_icon_dims_scaled(canvas_w, canvas_h, src_w, src_h, pct),
        None => fit_icon_dims(canvas_w, canvas_h, src_w, src_h),
    };
    let mut pixmap = resvg::tiny_skia::Pixmap::new(icon_w, icon_h)?;
    // Independent x/y scale fills the icon rect exactly; because `fit_icon_dims`
    // preserves the source aspect, the two factors are equal up to rounding, so
    // there is no visible distortion.
    let transform = resvg::tiny_skia::Transform::from_scale(
        icon_w as f32 / size.width(),
        icon_h as f32 / size.height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // Keep only the coverage alpha from the rasterised glyph and stamp the tint
    // colour on top, mirroring `tint_rgba` for the raster path. tiny-skia stores
    // premultiplied RGBA but the alpha byte itself is straight, which is all the
    // alpha-composited overlay below needs.
    let tint = ink.tint(state);
    let data = pixmap.data();
    let mut glyph: RgbaImage = ImageBuffer::new(icon_w, icon_h);
    for (i, px) in glyph.pixels_mut().enumerate() {
        *px = Rgba([tint.0[0], tint.0[1], tint.0[2], data[i * 4 + 3]]);
    }
    Some(finish_icon(
        &glyph,
        canvas_w,
        canvas_h,
        state.pill(),
        ink.pill,
        bg,
        off_y_bias,
    ))
}

/// Size the glyph to a square-ish area inside the canvas while preserving the
/// source aspect ratio: at most 90% of the shorter canvas axis, never taller or
/// wider than the canvas less a 2px margin.
fn fit_icon_dims(canvas_w: u32, canvas_h: u32, src_w: u32, src_h: u32) -> (u32, u32) {
    let target_max = (canvas_w.min(canvas_h).saturating_sub(4) * 9 / 10).max(8);
    fit_icon_dims_to(canvas_w, canvas_h, src_w, src_h, target_max)
}

/// Size the glyph to `scale_pct` percent of the canvas's shorter side, still
/// preserving the source aspect ratio and keeping the 2px edge margin.
fn fit_icon_dims_scaled(
    canvas_w: u32,
    canvas_h: u32,
    src_w: u32,
    src_h: u32,
    scale_pct: u32,
) -> (u32, u32) {
    let short = canvas_w.min(canvas_h);
    let target_max = (short * scale_pct / 100).max(8);
    fit_icon_dims_to(canvas_w, canvas_h, src_w, src_h, target_max)
}

fn fit_icon_dims_to(
    canvas_w: u32,
    canvas_h: u32,
    src_w: u32,
    src_h: u32,
    target_max: u32,
) -> (u32, u32) {
    let (src_w, src_h) = (src_w.max(1), src_h.max(1));
    if src_w <= src_h {
        let scaled_h = ((target_max * src_h) / src_w).max(1);
        let capped_h = scaled_h.min(canvas_h.saturating_sub(2).max(1));
        let final_w = ((capped_h * src_w) / src_h).max(1);
        (final_w, capped_h)
    } else {
        let scaled_w = ((target_max * src_w) / src_h).max(1);
        let capped_w = scaled_w.min(canvas_w.saturating_sub(2).max(1));
        let final_h = ((capped_w * src_h) / src_w).max(1);
        (capped_w, final_h)
    }
}

/// Centre an already-sized, already-tinted glyph on a bar-bg canvas, apply the
/// optional active blue pill on the left edge, and PNG-encode the result.
/// `off_y_bias` nudges the glyph vertically, clamped so it never clips.
fn finish_icon(
    tinted: &RgbaImage,
    canvas_w: u32,
    canvas_h: u32,
    is_active: bool,
    pill_color: Rgba<u8>,
    bg: Rgba<u8>,
    off_y_bias: i64,
) -> Vec<u8> {
    let (icon_w, icon_h) = (tinted.width(), tinted.height());
    let mut canvas: RgbaImage = ImageBuffer::from_pixel(canvas_w, canvas_h, bg);
    let off_x = ((canvas_w.saturating_sub(icon_w)) / 2) as i64;
    let centered_off_y = (canvas_h.saturating_sub(icon_h)) / 2;
    // Clamp the bias so the glyph stays fully inside the canvas: it can travel
    // at most as far as the centering padding in either direction.
    let max_off_y = canvas_h.saturating_sub(icon_h) as i64;
    let off_y = (centered_off_y as i64 + off_y_bias).clamp(0, max_off_y);
    image::imageops::overlay(&mut canvas, tinted, off_x, off_y);
    if is_active {
        let pill_w: u32 = if canvas_w >= 8 { 2 } else { 1 };
        let pill_y_start = off_y.max(0) as u32;
        let pill_y_end = (pill_y_start + icon_h).min(canvas_h);
        for y in pill_y_start..pill_y_end {
            for x in 0..pill_w {
                canvas.put_pixel(x, y, pill_color);
            }
        }
    }
    let mut out = Vec::with_capacity(2048);
    // Encoding a tiny RGBA canvas to PNG is ~0.01ms; the cost that used to
    // dominate startup was decoding the multi-MB raster *source*, not this.
    let _ = image::DynamicImage::ImageRgba8(canvas)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

/// Activity-bar cells wide the source-control change badge occupies for a given
/// change count. One- and two-digit counts use a square-ish 2-cell pill (a
/// circle on the typical ~1:2 cell); the "99+" overflow needs three.
pub fn count_badge_cells_w(count: usize) -> u16 {
    if count > 99 { 3 } else { 2 }
}

/// 3×5 pixel-font rows for the digits and '+', one byte per row with bit 2 = the
/// left column. Drawn white over the accent pill so the badge needs no font
/// database (resvg's text support is compiled out, see `Cargo.toml`).
const BADGE_GLYPHS: [(char, [u8; 5]); 11] = [
    ('0', [0b111, 0b101, 0b101, 0b101, 0b111]),
    ('1', [0b010, 0b110, 0b010, 0b010, 0b111]),
    ('2', [0b111, 0b001, 0b111, 0b100, 0b111]),
    ('3', [0b111, 0b001, 0b111, 0b001, 0b111]),
    ('4', [0b101, 0b101, 0b111, 0b001, 0b001]),
    ('5', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('6', [0b111, 0b100, 0b111, 0b101, 0b111]),
    ('7', [0b111, 0b001, 0b010, 0b010, 0b010]),
    ('8', [0b111, 0b101, 0b111, 0b101, 0b111]),
    ('9', [0b111, 0b101, 0b111, 0b001, 0b111]),
    ('+', [0b000, 0b010, 0b111, 0b010, 0b000]),
];

/// Rasterise the source-control change-count badge: a rounded accent pill with
/// the count in white, sized to `count_badge_cells_w(count)`×1 activity-bar
/// cells. Composited onto `bg` (the bar background) so the iTerm2 path, which
/// can't render alpha, has no transparent edge to ghost. Mirrors VS Code's
/// `activityBarBadge`. Returns PNG bytes, or `None` on a zero-sized request.
pub fn compose_count_badge(
    count: usize,
    cell_w: u32,
    cell_h: u32,
    accent: (u8, u8, u8),
    bg: Rgba<u8>,
) -> Option<Vec<u8>> {
    let label = if count > 99 {
        String::from("99+")
    } else {
        count.to_string()
    };
    let (w, h) = (cell_w * count_badge_cells_w(count) as u32, cell_h);
    if w == 0 || h == 0 {
        return None;
    }
    let mut canvas: RgbaImage = ImageBuffer::from_pixel(w, h, bg);
    // Stadium pill: radius = half the shorter side, centred on the canvas. A
    // circle when the pill is roughly square; on a cell narrower than 1:2 the
    // 2-cell width is the shorter side, so the circle shrinks to fit instead of
    // being cut off at the left and right edges.
    let accent_px = Rgba([accent.0, accent.1, accent.2, 0xff]);
    let r = w.min(h) as f32 / 2.0;
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(r, (w as f32 - r).max(r));
            let cy = if h as f32 > 2.0 * r {
                h as f32 / 2.0
            } else {
                fy.clamp(r, (h as f32 - r).max(r))
            };
            if (fx - cx).hypot(fy - cy) <= r {
                canvas.put_pixel(x, y, accent_px);
            }
        }
    }
    // Count digits, white, nearest-neighbour scaled and centred over the pill.
    let glyphs: Vec<&[u8; 5]> = label
        .chars()
        .filter_map(|c| {
            BADGE_GLYPHS
                .iter()
                .find(|(g, _)| *g == c)
                .map(|(_, rows)| rows)
        })
        .collect();
    let n = glyphs.len() as u32;
    if n > 0 {
        let grid_w = n * 3 + (n - 1); // 3 cols per glyph + a 1-col gap between
        let scale = ((h * 6 / 10) / 5).min((w * 8 / 10) / grid_w).max(1);
        let off_x = w.saturating_sub(grid_w * scale) / 2;
        let off_y = h.saturating_sub(5 * scale) / 2;
        let white = Rgba([0xff, 0xff, 0xff, 0xff]);
        for (gi, rows) in glyphs.iter().enumerate() {
            let gx = off_x + gi as u32 * 4 * scale;
            for (ry, row) in rows.iter().enumerate() {
                for col in 0..3u32 {
                    if row & (0b100 >> col) == 0 {
                        continue;
                    }
                    let (px0, py0) = (gx + col * scale, off_y + ry as u32 * scale);
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let (px, py) = (px0 + dx, py0 + dy);
                            if px < w && py < h {
                                canvas.put_pixel(px, py, white);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity(1024);
    let _ = image::DynamicImage::ImageRgba8(canvas)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png);
    Some(out)
}

fn tint_rgba(src: &RgbaImage, tint: Rgba<u8>) -> RgbaImage {
    let mut out = src.clone();
    for px in out.pixels_mut() {
        let a = px.0[3];
        px.0 = [tint.0[0], tint.0[1], tint.0[2], a];
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineImageProtocol {
    ITerm2,
    Kitty,
    /// DEC sixel graphics. Unlike iTerm2/Kitty there is no env var that
    /// advertises it, so it is detected at runtime via a DA1 probe
    /// (`ask_host`) rather than by `inline_image_protocol_for`.
    /// Painted as explicit truecolor like Kitty (it is not iTerm2, so no
    /// `SetColors`), but its cells live in the normal cell buffer like the
    /// iTerm2 path: a `\x1b[2J` evicts them and writing spaces erases them, so
    /// it needs neither the Kitty delete-all-on-clear nor delete-by-id.
    Sixel,
    None,
}

pub fn inline_image_protocol_for(
    term_program: Option<&str>,
    term: Option<&str>,
) -> InlineImageProtocol {
    match term_program {
        Some("iTerm.app") | Some("WezTerm") => InlineImageProtocol::ITerm2,
        Some("ghostty") => InlineImageProtocol::Kitty,
        // A croft terminal pane (#1453): it captures OSC 1337 and draws the
        // picture through whatever the outer terminal speaks. Whether that
        // terminal draws images at all is `CROFT_INLINE_IMAGES`, which
        // `detect_inline_image_protocol` checks before trusting this.
        Some(CROFT_TERM_PROGRAM) => InlineImageProtocol::ITerm2,
        // SSH forwards `TERM` (Ghostty advertises `xterm-ghostty`, Kitty
        // `xterm-kitty`) but not `TERM_PROGRAM` unless the remote sshd opts in
        // via `AcceptEnv`, so a remote croft must key Kitty detection off `TERM`
        // too or it falls back to text glyphs over SSH.
        _ if term.is_some_and(|t| t.contains("kitty") || t.contains("ghostty")) => {
            InlineImageProtocol::Kitty
        }
        _ => InlineImageProtocol::None,
    }
}

/// True when croft should nudge the user to switch to a richer terminal:
/// the resolved inline-image `protocol` is `None` (no iTerm2/Kitty/sixel
/// rendering, so the activity bar and file icons fall back to plain symbols)
/// AND this is not Termux. Termux renders no images either, but it is an
/// intentional Android target where the recommended terminals (iTerm2 on
/// macOS, Ghostty on macOS/Linux) don't exist, so it is never warned.
///
/// Must be evaluated AFTER the sixel DA1 probe has promoted `protocol`, so a
/// sixel host (foot, contour, xterm) is correctly treated as supported.
pub fn terminal_warrants_switch_warning(protocol: InlineImageProtocol, termux: bool) -> bool {
    protocol == InlineImageProtocol::None && !termux
}

/// `TERM_PROGRAM` in a croft terminal pane (#1453), as `vscode` is in VS
/// Code's: programs in the pane talk to croft's emulator, not the host's.
pub const CROFT_TERM_PROGRAM: &str = "croft";

/// Set to `1` in a croft pane whose croft can show the pane's images, `0`
/// when the outer terminal draws none and a program must print text instead.
pub const CROFT_INLINE_IMAGES_ENV: &str = "CROFT_INLINE_IMAGES";

/// The protocol a program should write with, from its `TERM_PROGRAM`,
/// `TERM` and `CROFT_INLINE_IMAGES`. In a croft pane an image only shows
/// when the croft around it can draw one; otherwise `croft plot` would
/// print blank rows where its braille chart belongs (#1453).
pub fn inline_image_protocol_in(
    term_program: Option<&str>,
    term: Option<&str>,
    croft_inline_images: Option<&str>,
) -> InlineImageProtocol {
    if term_program == Some(CROFT_TERM_PROGRAM) && croft_inline_images != Some("1") {
        return InlineImageProtocol::None;
    }
    inline_image_protocol_for(term_program, term)
}

/// The inline-image protocol this croft writes with, from the terminal's
/// environment: `TERM_PROGRAM`, `TERM` and `CROFT_INLINE_IMAGES`, then
/// `CROFT_FORCE_INLINE_IMAGES` for a terminal that advertises none. Read
/// once per process: croft sets none of them while it runs, and frames ask
/// for this many times a second.
pub fn detect_inline_image_protocol() -> InlineImageProtocol {
    #[cfg(any(test, feature = "test-hooks"))]
    if PLAIN_HOST_FRAMES.with(std::cell::Cell::get) {
        return InlineImageProtocol::None;
    }
    static PROTOCOL: std::sync::OnceLock<InlineImageProtocol> = std::sync::OnceLock::new();
    *PROTOCOL.get_or_init(read_inline_image_protocol)
}

/// 通过辅助环境变量识别直接运行在 Kitty 或 Ghostty（非 tmux/screen、
/// 非其它明确 `TERM_PROGRAM` 嵌套终端）中的宿主。返回 `Some(true)` 表示
/// Ghostty，`Some(false)` 表示 Kitty，`None` 表示不满足直接推断条件。
///
/// 由 [`resolve_inline_image_protocol`] 与 [`known_host_probe_for_env`]
/// 共用，确保“跳过 DA1/Sixel 探测”与“启用 Kitty 图片协议”的判定 100% 同源，
/// 不会再出现跳过了 Sixel 却未启用 Kitty，或在 VS Code / Apple Terminal /
/// tmux 继承外部环境变量时误发 Kitty 序列的问题。
///
/// 显式 `TERM_PROGRAM=ghostty`/`kitty` 优先决定宿主；辅助环境变量仅在
/// `TERM_PROGRAM` 未指定时参与推断，避免泄漏的对侧变量把 Kitty 误判为
/// Ghostty（或反之），进而错误开启 Kitty 不支持的 DECLRMM。
pub(crate) fn known_kitty_or_ghostty_from_env(
    term_program: Option<&str>,
    term: Option<&str>,
    in_tmux_or_screen: bool,
    kitty_window_id: Option<&str>,
    ghostty_resources_dir: Option<&str>,
) -> Option<bool> {
    if in_tmux_or_screen || term.is_some_and(|t| t.starts_with("screen") || t.starts_with("tmux")) {
        return None;
    }
    // 若 TERM_PROGRAM 已明确声明为宿主，直接按其判定：ghostty/kitty 优先于
    // 辅助变量；其它终端（vscode、Apple_Terminal、croft、iTerm.app、WezTerm 等）
    // 不得根据父进程泄漏的 KITTY_WINDOW_ID / GHOSTTY_RESOURCES_DIR 强行推断。
    let tp = term_program.map(str::trim).filter(|s| !s.is_empty());
    match tp {
        Some("ghostty") => return Some(true),
        Some("kitty") => return Some(false),
        Some(_) => return None,
        None => {}
    }
    let has_ghostty = ghostty_resources_dir.is_some_and(|v| !v.is_empty());
    let has_kitty = kitty_window_id.is_some_and(|v| !v.is_empty());
    if has_ghostty {
        Some(true)
    } else if has_kitty {
        Some(false)
    } else {
        None
    }
}

/// croft 终端面板显式关闭图片时，门控优先于 force：`TERM_PROGRAM=croft`
/// 且 `CROFT_INLINE_IMAGES` 存在且非 `"1"`。远程启动命令只导出 force 与
/// `TERM_PROGRAM=croft` 而不带该门控，因此门控缺省时不阻断。
fn croft_pane_inline_images_disabled(
    term_program: Option<&str>,
    croft_inline_images: Option<&str>,
) -> bool {
    term_program == Some(CROFT_TERM_PROGRAM) && croft_inline_images.is_some_and(|gate| gate != "1")
}

/// 综合 `TERM_PROGRAM`、`TERM`、`CROFT_INLINE_IMAGES`、显式强制开关与
/// Kitty/Ghostty 宿主环境变量推断内联图片协议（纯函数，便于单测全分支）。
pub(crate) fn resolve_inline_image_protocol(
    term_program: Option<&str>,
    term: Option<&str>,
    croft_inline_images: Option<&str>,
    in_tmux_or_screen: bool,
    kitty_window_id: Option<&str>,
    ghostty_resources_dir: Option<&str>,
    force_env: Option<&str>,
) -> InlineImageProtocol {
    let protocol = inline_image_protocol_in(term_program, term, croft_inline_images);
    if protocol != InlineImageProtocol::None {
        return protocol;
    }
    // 嵌套在 croft 终端面板内且外层显式关闭图片（CROFT_INLINE_IMAGES 非 "1"）时，
    // 严格保持关闭；但远程启动命令只导出 `CROFT_FORCE_INLINE_IMAGES=1
    // TERM_PROGRAM=croft` 而不带面板的 `CROFT_INLINE_IMAGES`，此时须让显式 force
    // 生效，否则本地 croft 面板内发起的远程会话会丢失图片能力。
    if croft_pane_inline_images_disabled(term_program, croft_inline_images) {
        return InlineImageProtocol::None;
    }
    // 显式 CROFT_FORCE_INLINE_IMAGES=1 优先于辅助环境变量的自动推断。
    if force_inline_images(force_env) {
        return InlineImageProtocol::ITerm2;
    }
    if known_kitty_or_ghostty_from_env(
        term_program,
        term,
        in_tmux_or_screen,
        kitty_window_id,
        ghostty_resources_dir,
    )
    .is_some()
    {
        return InlineImageProtocol::Kitty;
    }
    InlineImageProtocol::None
}

/// [`detect_inline_image_protocol`]'s answer, read from the environment.
fn read_inline_image_protocol() -> InlineImageProtocol {
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let term = std::env::var("TERM").ok();
    let croft_inline_images = std::env::var(CROFT_INLINE_IMAGES_ENV).ok();
    let in_multiplexer = detect_tmux() || std::env::var_os("STY").is_some_and(|v| !v.is_empty());
    let kitty_window_id = std::env::var("KITTY_WINDOW_ID").ok();
    let ghostty_resources_dir = std::env::var("GHOSTTY_RESOURCES_DIR").ok();
    let force_env = std::env::var("CROFT_FORCE_INLINE_IMAGES").ok();
    resolve_inline_image_protocol(
        term_program.as_deref(),
        term.as_deref(),
        croft_inline_images.as_deref(),
        in_multiplexer,
        kitty_window_id.as_deref(),
        ghostty_resources_dir.as_deref(),
        force_env.as_deref(),
    )
}

/// What the host terminal answered to [`ask_host`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostProbe {
    /// It answered DA1, so a missing kitty keyboard reply means it has no
    /// such protocol rather than that nothing answered.
    pub answered: bool,
    /// DA1 lists sixel (attribute `4`).
    pub sixel: bool,
    /// It answered the kitty keyboard query (`\x1b[?<flags>u`). With the
    /// protocol pushed it reports Ctrl+/ and Ctrl+7 apart; without it both
    /// are the byte 0x1F (#1007).
    pub kitty_keyboard: bool,
    /// It answered DECRQM for DEC mode 69 (`\x1b[?69;1$y` or `\x1b[?69;2$y`),
    /// proving support for `DECLRMM` left/right scroll margins on split panes.
    pub declrmm: bool,
    /// One cell's pixel size as (width, height), from an XTWINOPS reply:
    /// `CSI 6 ; height ; width t` (the answer to `CSI 16 t`), or derived from
    /// `CSI 4 ; height ; width t` (`CSI 14 t`) and `CSI 8 ; rows ; cols t`
    /// (`CSI 18 t`). Sixel needs this to bake fixed-pixel icons that line up
    /// with the cell grid when TIOCGWINSZ reports no window pixel geometry.
    pub cell_pixel: Option<(u32, u32)>,
}

impl HostProbe {
    /// Read the replies in `reply`, ignoring bytes around them.
    pub fn parse(reply: &[u8]) -> Self {
        let text = String::from_utf8_lossy(reply);
        let mut probe = HostProbe::default();
        for (at, _) in text.match_indices("\x1b[?") {
            let tail = &text[at + 3..];
            let params = tail
                .find(|c: char| !c.is_ascii_digit() && c != ';')
                .unwrap_or(tail.len());
            let params_text = &tail[..params];
            match &tail.as_bytes()[params..] {
                [b'u', ..] if !params_text.contains(';') => probe.kitty_keyboard = true,
                [b'$', b'y', ..] if matches!(params_text, "69;1" | "69;2") => {
                    probe.declrmm = true;
                }
                [b'c', ..] => {
                    probe.answered = true;
                    probe.sixel = da1_advertises_sixel(&text.as_bytes()[at..]);
                }
                _ => {}
            }
        }
        probe.cell_pixel = xtwinops_cell_pixel(&text);
        probe
    }
}

/// Parse the XTWINOPS geometry replies in `text` into one cell's `(width,
/// height)` in pixels. Prefers `CSI 6 ; h ; w t` (the `CSI 16 t` reply) and
/// falls back to dividing the `CSI 14 t` text-area pixels by the `CSI 18 t`
/// rows/columns. Malformed or zero-sized reports are ignored.
pub fn xtwinops_cell_pixel(text: &str) -> Option<(u32, u32)> {
    let mut cell = None;
    let mut screen_px = None;
    let mut screen_cells = None;
    for (at, _) in text.match_indices("\x1b[") {
        let tail = &text[at + 2..];
        if tail.starts_with('?') {
            continue;
        }
        let end = tail
            .find(|c: char| !c.is_ascii_digit() && c != ';')
            .unwrap_or(tail.len());
        if !tail[end..].starts_with('t') {
            continue;
        }
        let mut parts = tail[..end].split(';');
        let Some(Ok(code)) = parts.next().map(str::parse::<u32>) else {
            continue;
        };
        let Some(Ok(first)) = parts.next().map(str::parse::<u32>) else {
            continue;
        };
        let Some(Ok(second)) = parts.next().map(str::parse::<u32>) else {
            continue;
        };
        if parts.next().is_some() || first == 0 || second == 0 {
            continue;
        }
        match code {
            // CSI 6 ; height ; width t (reply to CSI 16 t, cell pixels).
            6 => cell = Some((second, first)),
            // CSI 4 ; height ; width t (reply to CSI 14 t, text-area pixels).
            4 => screen_px = Some((second, first)),
            // CSI 8 ; rows ; cols t (reply to CSI 18 t, text-area cells).
            8 => screen_cells = Some((second, first)),
            _ => {}
        }
    }
    cell.or_else(|| {
        let ((pw, ph), (cols, rows)) = (screen_px?, screen_cells?);
        Some(((pw / cols).max(1), (ph / rows).max(1)))
    })
}

/// True when a Primary Device Attributes (DA1) reply advertises sixel support.
/// A DA1 reply looks like `\x1b[?62;1;4;6c`; sixel is attribute `4`, declared as
/// a standalone `;`-separated token (so it must not match the `4` inside `14`,
/// `64`, etc.). Bytes outside the `\x1b[?` … `c` envelope are ignored, which
/// tolerates stray input that arrived alongside the reply.
pub fn da1_advertises_sixel(reply: &[u8]) -> bool {
    let text = String::from_utf8_lossy(reply);
    let Some(start) = text.find("\x1b[?") else {
        return false;
    };
    let tail = &text[start + 3..];
    let Some(end) = tail.find('c') else {
        return false;
    };
    tail[..end].split(';').any(|tok| tok.trim() == "4")
}

/// Fast-path host capabilities inferred directly from forwarded environment
/// variables for terminals that unconditionally support both Kitty graphics
/// (no sixel needed) and the Kitty keyboard protocol (`KITTY_WINDOW_ID` for
/// Kitty; `GHOSTTY_RESOURCES_DIR` / `TERM_PROGRAM=ghostty` for Ghostty),
/// outside terminal multiplexers (`tmux`/`screen`). Terminals whose Kitty
/// keyboard support is user-configurable or version-dependent (such as WezTerm
/// and iTerm2) still run the live `\x1b[?u\x1b[?69$p\x1b[c` probe so
/// `legacy_ctrl_punct` and `declrmm` stay accurate.
pub(crate) fn known_host_probe_for_env(
    term_program: Option<&str>,
    term: Option<&str>,
    in_tmux_or_screen: bool,
    kitty_window_id: Option<&str>,
    ghostty_resources_dir: Option<&str>,
) -> Option<HostProbe> {
    let is_ghostty = known_kitty_or_ghostty_from_env(
        term_program,
        term,
        in_tmux_or_screen,
        kitty_window_id,
        ghostty_resources_dir,
    )?;
    Some(HostProbe {
        sixel: false,
        kitty_keyboard: true,
        answered: true,
        // Ghostty implements DEC mode 69 (DECLRMM); Kitty keeps full-width
        // DECSTBM only so split panes never emit unsupported DECSLRM.
        declrmm: is_ghostty,
        cell_pixel: None,
    })
}

#[cfg(unix)]
fn known_host_probe_from_env() -> Option<HostProbe> {
    let in_multiplexer = detect_tmux() || std::env::var_os("STY").is_some_and(|v| !v.is_empty());
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let term = std::env::var("TERM").ok();
    let kitty_window_id = std::env::var("KITTY_WINDOW_ID").ok();
    let ghostty_resources_dir = std::env::var("GHOSTTY_RESOURCES_DIR").ok();
    known_host_probe_for_env(
        term_program.as_deref(),
        term.as_deref(),
        in_multiplexer,
        kitty_window_id.as_deref(),
        ghostty_resources_dir.as_deref(),
    )
}

/// XTWINOPS cell/screen geometry queries: `CSI 16 t` (cell pixel size) with
/// `CSI 14 t` + `CSI 18 t` as the fallback pair. Shared by the startup
/// capability probe and the runtime font-zoom refetch so both ask the same
/// question.
pub const CELL_PIXEL_QUERY: &[u8] = b"\x1b[16t\x1b[14t\x1b[18t";

/// The rest of the startup capability queries: kitty keyboard flags, DECRQM
/// for mode 69, then DA1 (`\x1b[c`), which every terminal answers so its `c`
/// ends the read. XTWINOPS is requested first so those replies arrive before
/// DA1's terminator.
#[cfg(unix)]
const HOST_PROBE_TAIL: &[u8] = b"\x1b[?u\x1b[?69$p\x1b[c";

/// Probe the host terminal: XTWINOPS cell/screen geometry (`CSI 16 t`, plus
/// `CSI 14 t` + `CSI 18 t`), the kitty keyboard query (`\x1b[?u`), DEC mode 69
/// left/right scroll-margin status (`\x1b[?69$p`), then Primary Device
/// Attributes (`\x1b[c`), which every terminal answers, so its reply ends the
/// read. A terminal that stays silent, or answers without sixel like Apple
/// Terminal, falls back cleanly to the text glyphs.
///
/// MUST be called after raw mode is enabled and BEFORE the main loop starts
/// reading stdin (crossterm's event source initialises lazily on first poll, so
/// probing first keeps it from swallowing the reply). Virtually every terminal
/// answers DA1 promptly, so the timeout is only a safety net for a
/// non-responding host and does not slow normal startup.
///
/// Asked and answered in two steps: [`ask_host`] sends the queries and
/// [`PendingHostProbe::try_answer_nonblocking`] / [`PendingHostProbe::answer`]
/// read the replies. Startup overlaps the round trip, and only the unspent
/// part of the budget can delay the first frame.
#[cfg(unix)]
pub fn ask_host() -> PendingHostProbe {
    if let Some(known) = known_host_probe_from_env() {
        return PendingHostProbe {
            sent: false,
            known: Some(known),
            partial: Vec::new(),
            started: std::time::Instant::now(),
        };
    }
    use std::io::Write;
    let mut out = std::io::stdout();
    PendingHostProbe {
        sent: out.write_all(CELL_PIXEL_QUERY).is_ok()
            && out.write_all(HOST_PROBE_TAIL).is_ok()
            && out.flush().is_ok(),
        known: None,
        partial: Vec::with_capacity(48),
        started: std::time::Instant::now(),
    }
}

/// The host probe, asked and not yet answered.
#[cfg(unix)]
pub struct PendingHostProbe {
    sent: bool,
    known: Option<HostProbe>,
    partial: Vec<u8>,
    started: std::time::Instant,
}

#[cfg(unix)]
impl PendingHostProbe {
    /// Drain any already-buffered probe reply bytes from stdin with a 0 ms
    /// timeout. Returns `Some(probe)` if the full reply (through DA1's `c`
    /// terminator) is already ready or known from the environment, otherwise
    /// `None` when the caller still needs to finish reading the reply.
    pub fn try_answer_nonblocking(&mut self) -> Option<HostProbe> {
        if let Some(known) = self.known.take() {
            return Some(known);
        }
        if !self.sent {
            return Some(HostProbe::default());
        }
        use std::os::fd::AsRawFd;
        if read_da1_reply_nonblocking(std::io::stdin().as_raw_fd(), &mut self.partial) {
            self.sent = false;
            return Some(HostProbe::parse(&self.partial));
        }
        None
    }

    /// Read the replies, waiting at most the probe's budget for them.
    pub fn answer(mut self) -> HostProbe {
        if let Some(known) = self.known.take() {
            return known;
        }
        use std::os::fd::AsRawFd;
        if !self.sent {
            return HostProbe::default();
        }
        // ~250ms total budget: comfortably covers an SSH round-trip while staying
        // imperceptible. DA1 normally returns in a few ms regardless.
        read_da1_reply_into(
            std::io::stdin().as_raw_fd(),
            &mut self.partial,
            std::time::Duration::from_millis(250).saturating_sub(self.started.elapsed()),
        );
        HostProbe::parse(&self.partial)
    }
}

/// Max bytes read while waiting for DA1's `c` terminator (runaway guard).
#[cfg(unix)]
const DA1_MAX_REPLY_BYTES: usize = 128;

/// Non-blocking 0 ms drain of `fd` into `buf`. Returns `true` once DA1's `c`
/// terminator (or the runaway byte cap) has been reached.
#[cfg(unix)]
fn read_da1_reply_nonblocking(fd: std::os::fd::RawFd, buf: &mut Vec<u8>) -> bool {
    if buf.last() == Some(&b'c') || buf.len() >= DA1_MAX_REPLY_BYTES {
        return true;
    }
    loop {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut pfd, 1, 0) } <= 0 || (pfd.revents & libc::POLLIN) == 0 {
            return false;
        }
        let mut byte = 0u8;
        if unsafe { libc::read(fd, (&raw mut byte).cast(), 1) } != 1 {
            return false;
        }
        buf.push(byte);
        if byte == b'c' || buf.len() >= DA1_MAX_REPLY_BYTES {
            return true;
        }
    }
}

/// Append replies waiting on `fd` into `buf` up to DA1's `c` terminator,
/// giving up after `timeout`.
#[cfg(unix)]
fn read_da1_reply_into(fd: std::os::fd::RawFd, buf: &mut Vec<u8>, timeout: std::time::Duration) {
    if buf.last() == Some(&b'c') || buf.len() >= DA1_MAX_REPLY_BYTES {
        return;
    }
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        if unsafe { libc::poll(&mut pfd, 1, ms) } <= 0 {
            break; // timeout or poll error
        }
        let mut byte = 0u8;
        if unsafe { libc::read(fd, (&raw mut byte).cast(), 1) } != 1 {
            break;
        }
        buf.push(byte);
        if byte == b'c' || buf.len() >= DA1_MAX_REPLY_BYTES {
            break; // DA1 terminator (or runaway guard)
        }
    }
}

/// The replies waiting on `fd`, read straight from the descriptor a byte at a
/// time up to DA1's `c` terminator, giving up after `timeout`. Unbuffered on
/// purpose (#1007, #1973): read through `std::io::Stdin`, the first byte
/// pulled the whole reply into Stdin's own buffer, the next `poll` on the
/// descriptor found nothing left to read, and every launch on a terminal
/// without inline images waited out the full timeout, then parsed only the
/// reply's ESC. Stopping at the terminator also leaves a key typed right
/// after the reply for the event reader.
#[cfg(unix)]
#[cfg_attr(not(test), allow(dead_code))]
fn read_da1_reply(fd: std::os::fd::RawFd, timeout: std::time::Duration) -> Vec<u8> {
    let mut buf = Vec::with_capacity(48);
    read_da1_reply_into(fd, &mut buf, timeout);
    buf
}

pub use crate::paths::{detect_termux, is_termux_env};

/// True when taps in editable areas should auto-raise croft's own on-screen
/// keyboard. Termux's tap-to-show-keyboard path is dead while an app has
/// mouse tracking active (croft always does, for click routing), so touch
/// users there otherwise have no way to type; `CROFT_FORCE_OSK` opts desktop
/// terminals in for testing. Same truthy values as the inline-image override.
pub fn osk_env(termux: bool, force: Option<&str>) -> bool {
    termux || force_inline_images(force)
}

/// Cached `osk_env` over the live environment, mirroring `detect_termux`.
pub fn detect_osk_auto() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        osk_env(
            detect_termux(),
            std::env::var("CROFT_FORCE_OSK").ok().as_deref(),
        )
    })
}

/// True for terminals that implement iTerm2's proprietary OSC-1337 inline
/// image + `SetColors` sequences. Ghostty is deliberately excluded: it parses
/// those sequences but does not implement them, so it must take the Kitty
/// graphics path and paint its welcome/editor bg with explicit truecolor
/// rather than relying on the ignored `SetColors=bg=srgb:…`.
pub fn is_iterm2_term_program(value: Option<&str>) -> bool {
    matches!(value, Some("iTerm.app") | Some("WezTerm"))
}

pub fn force_inline_images(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

pub fn is_tmux_env(term: Option<&str>, tmux_var: Option<&str>) -> bool {
    tmux_var.is_some_and(|v| !v.is_empty())
        || term.is_some_and(|v| v.starts_with("tmux") || v.starts_with("screen"))
}

/// Whether the terminal draws iTerm2's inline images and session
/// background: iTerm2 or WezTerm by `TERM_PROGRAM`, or any terminal with
/// `CROFT_FORCE_INLINE_IMAGES` set. A croft pane whose `CROFT_INLINE_IMAGES`
/// gate explicitly disables images always returns false, matching
/// [`detect_inline_image_protocol`] so the session background and SetColors
/// paths do not diverge from image protocol selection. Under it a frame leaves
/// the canvas to the session background instead of painting it.
/// Read once per process, as [`detect_inline_image_protocol`] is.
pub fn detect_iterm2_inline_support() -> bool {
    #[cfg(any(test, feature = "test-hooks"))]
    if PLAIN_HOST_FRAMES.with(std::cell::Cell::get) {
        return false;
    }
    static SUPPORT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORT.get_or_init(read_iterm2_inline_support)
}

/// [`read_iterm2_inline_support`] 的纯函数形式，便于单测覆盖 croft 面板
/// 门控与 force 的优先级，而不依赖进程级环境变量。
fn iterm2_inline_support_in(
    term_program: Option<&str>,
    croft_inline_images: Option<&str>,
    force_env: Option<&str>,
) -> bool {
    // croft 面板显式关闭图片时门控优先于 force，避免 SetColors/底色与协议判定分叉。
    if croft_pane_inline_images_disabled(term_program, croft_inline_images) {
        return false;
    }
    // Termux is deliberately NOT auto-enabled here. Mainline Termux does not
    // render the iTerm2 OSC 1337 inline-image protocol (the termux-app PR that
    // adds it is still unmerged), so emitting it dumps the raw base64 payload
    // to the screen. Termux falls back to the metadata-header line like any
    // other unsupported terminal; users on an OSC 1337 build can opt in with
    // `CROFT_FORCE_INLINE_IMAGES=1`.
    force_inline_images(force_env) || is_iterm2_term_program(term_program)
}

/// [`detect_iterm2_inline_support`]'s answer, read from the environment
/// once per process, as [`detect_inline_image_protocol`] is.
fn read_iterm2_inline_support() -> bool {
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let croft_inline_images = std::env::var(CROFT_INLINE_IMAGES_ENV).ok();
    let force_env = std::env::var("CROFT_FORCE_INLINE_IMAGES").ok();
    iterm2_inline_support_in(
        term_program.as_deref(),
        croft_inline_images.as_deref(),
        force_env.as_deref(),
    )
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// Set by a test that draws frames as a plain terminal draws them (the
    /// screen goldens), whatever terminal runs the suite: no iTerm2 session
    /// background ([`detect_iterm2_inline_support`]) and no inline-image
    /// protocol ([`detect_inline_image_protocol`]), which a picture open in
    /// an editor reads while it draws. The environment is shared by every
    /// test in the process, so changing it is no test's to do.
    pub static PLAIN_HOST_FRAMES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether croft runs inside tmux (or GNU screen), which must be told to pass
/// a picture through to the terminal around it. Read from the environment the
/// first time it is asked and kept (#2062): croft never changes `TERM` or
/// `TMUX` while it runs, so every later answer would be the same, and the
/// pictures built on background threads get the same answer as the rest.
pub fn detect_tmux() -> bool {
    static INSIDE_TMUX: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSIDE_TMUX.get_or_init(|| {
        let term = std::env::var("TERM").ok();
        let tmux = std::env::var("TMUX").ok();
        is_tmux_env(term.as_deref(), tmux.as_deref())
    })
}

/// Bake an opaque PNG that exactly fills `(canvas_w_px, canvas_h_px)`. The
/// source image is scaled with Lanczos3 (preserving aspect ratio) and
/// overlaid on a solid `bg` fill. iTerm2 decodes the PNG as sRGB, so pass
/// the *sRGB-equivalent* of the surrounding SGR-painted pane bg here (see
/// `generic_rgb_to_srgb`) — that way the welcome image bg and the editor
/// pane bg display as the same physical pixel.
pub fn fit_image(
    src_png: &[u8],
    canvas_w_px: u32,
    canvas_h_px: u32,
    bg: Rgba<u8>,
) -> Result<Vec<u8>, image::ImageError> {
    fit_image_auto(src_png, canvas_w_px, canvas_h_px, bg)
}

/// [`fit_image`] with an optional ink recolor for light themes: pixels that
/// are near-white (every channel above ~200) take `ink`'s hue while keeping
/// their alpha, so a brand asset drawn with white glyphs (the welcome
/// wordmark's "cr" / "ft" letters) stays legible on a white canvas. Colored
/// strokes (the logo's orange and teal) pass through untouched. `None`
/// bakes exactly like [`fit_image`].
pub fn fit_image_with_ink(
    src_png: &[u8],
    canvas_w_px: u32,
    canvas_h_px: u32,
    bg: Rgba<u8>,
    ink: Option<(u8, u8, u8)>,
) -> Result<Vec<u8>, image::ImageError> {
    let Some((ir, ig, ib)) = ink else {
        return fit_image_auto(src_png, canvas_w_px, canvas_h_px, bg);
    };
    let mut img = image::load_from_memory(src_png)?.to_rgba8();
    for px in img.pixels_mut() {
        let [r, g, b, a] = px.0;
        if a > 0 && r > 200 && g > 200 && b > 200 {
            // Keep the pixel's alpha so antialiased glyph edges stay soft.
            px.0 = [ir, ig, ib, a];
        }
    }
    let mut recolored = Vec::with_capacity(src_png.len());
    image::DynamicImage::ImageRgba8(img).write_to(
        &mut std::io::Cursor::new(&mut recolored),
        image::ImageFormat::Png,
    )?;
    fit_image_auto(&recolored, canvas_w_px, canvas_h_px, bg)
}

// Test-only counter of full `fit_image_auto` bakes, so tests can pin that
// a pure anchor move does not re-decode a photo per scrolled row.
// Thread-local: the bake runs on the asserting test's own thread, and a
// process-global count would race with parallel tests under `cargo test`.
#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    pub static FIT_IMAGE_BAKES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most pixels [`fit_image_auto`] decodes. The bake only ever shows a
/// downscale, but decoding allocates the full canvas first; 128 megapixels
/// covers any camera photo while capping a crafted header (#1160).
pub const MAX_DECODE_PIXELS: u64 = 128_000_000;

/// Maximum width or height (in pixels) accepted for untrusted terminal
/// OSC 1337 inline images.
pub const MAX_TERMINAL_IMAGE_DIM: u32 = 8192;

/// Maximum total pixel area accepted for untrusted terminal OSC 1337 inline
/// images (16 megapixels ≈ 64 MiB RGBA8).
pub const MAX_TERMINAL_IMAGE_PIXELS: u64 = 16_000_000;

/// Maximum decoder buffer allocation allowed for untrusted terminal OSC 1337
/// inline images.
pub const MAX_TERMINAL_IMAGE_ALLOC: u64 = 64 * 1024 * 1024;

/// Fast O(1) header validation for untrusted terminal OSC 1337 inline images
/// before queuing or decoding: checks magic bytes and declared dimensions
/// against [`MAX_TERMINAL_IMAGE_DIM`] and [`MAX_TERMINAL_IMAGE_PIXELS`].
pub fn validate_terminal_inline_image(src: &[u8]) -> Result<(u32, u32), image::ImageError> {
    let format = image::guess_format(src)?;
    let (sw, sh) =
        image::ImageReader::with_format(std::io::Cursor::new(src), format).into_dimensions()?;
    if sw == 0 || sh == 0 {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(format.into(), "inline image has zero dimension"),
        ));
    }
    if sw > MAX_TERMINAL_IMAGE_DIM || sh > MAX_TERMINAL_IMAGE_DIM {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(
                format.into(),
                format!(
                    "{sw}x{sh} exceeds the {MAX_TERMINAL_IMAGE_DIM}px dimension cap for inline images"
                ),
            ),
        ));
    }
    if sw as u64 * sh as u64 > MAX_TERMINAL_IMAGE_PIXELS {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(
                format.into(),
                format!(
                    "{sw}x{sh} is over the {} megapixels an inline image decodes",
                    MAX_TERMINAL_IMAGE_PIXELS / 1_000_000
                ),
            ),
        ));
    }
    Ok((sw, sh))
}

fn fit_image_with_limits(
    src: &[u8],
    canvas_w_px: u32,
    canvas_h_px: u32,
    bg: Rgba<u8>,
    max_dim: Option<u32>,
    max_pixels: u64,
    max_alloc: u64,
) -> Result<Vec<u8>, image::ImageError> {
    #[cfg(any(test, feature = "test-hooks"))]
    FIT_IMAGE_BAKES.with(|c| c.set(c.get() + 1));
    // Sniffed once from the magic bytes; the header read and the decode
    // each need their own reader over `src`.
    let format = image::guess_format(src)?;
    let make_reader = || {
        let mut r = image::ImageReader::with_format(std::io::Cursor::new(src), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = max_dim;
        limits.max_image_height = max_dim;
        limits.max_alloc = Some(max_alloc);
        r.limits(limits);
        r
    };
    let (sw, sh) = make_reader().into_dimensions()?;
    if sw == 0 || sh == 0 {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(format.into(), "image has zero dimension"),
        ));
    }
    if let Some(cap) = max_dim
        && (sw > cap || sh > cap)
    {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(
                format.into(),
                format!("{sw}x{sh} exceeds the {cap}px dimension cap"),
            ),
        ));
    }
    // The header is cheap and the decode is not: a few hundred KB can
    // declare a canvas that decodes to gigabytes (#1160).
    if sw as u64 * sh as u64 > max_pixels {
        return Err(image::ImageError::Decoding(
            image::error::DecodingError::new(
                format.into(),
                format!(
                    "{sw}x{sh} is over the {} megapixels a preview decodes",
                    max_pixels / 1_000_000
                ),
            ),
        ));
    }
    let img = make_reader().decode()?;
    let scale = f64::min(
        canvas_w_px as f64 / sw as f64,
        canvas_h_px as f64 / sh as f64,
    );
    let new_w = ((sw as f64 * scale).round() as u32).max(1);
    let new_h = ((sh as f64 * scale).round() as u32).max(1);
    // For heavy downscales (> 4x), Triangle is orders of magnitude faster than
    // Lanczos3 on the render path while remaining sharp at terminal cell sizes.
    let filter = if scale < 0.25 {
        image::imageops::FilterType::Triangle
    } else {
        image::imageops::FilterType::Lanczos3
    };
    // Resize in the source's own pixel format and only then go to RGBA8: a
    // grayscale or RGB picture never pays for a full-size RGBA copy.
    let scaled = img.resize_exact(new_w, new_h, filter).to_rgba8();
    let mut canvas: RgbaImage = ImageBuffer::from_pixel(canvas_w_px, canvas_h_px, bg);
    let off_x = ((canvas_w_px as i64) - (new_w as i64)) / 2;
    let off_y = ((canvas_h_px as i64) - (new_h as i64)) / 2;
    image::imageops::overlay(&mut canvas, &scaled, off_x, off_y);
    let mut out = Vec::with_capacity(8192);
    image::DynamicImage::ImageRgba8(canvas)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

/// Same as `fit_image` but accepts any format `image` can decode (PNG,
/// JPEG, GIF first frame, BMP, WebP). Bakes the result back to a PNG sized
/// to the supplied canvas with `bg` as the letterbox fill.
pub fn fit_image_auto(
    src: &[u8],
    canvas_w_px: u32,
    canvas_h_px: u32,
    bg: Rgba<u8>,
) -> Result<Vec<u8>, image::ImageError> {
    fit_image_with_limits(
        src,
        canvas_w_px,
        canvas_h_px,
        bg,
        None,
        MAX_DECODE_PIXELS,
        MAX_DECODE_PIXELS * 4,
    )
}

/// Like [`fit_image_auto`], but enforces the tighter dimension, pixel-area,
/// and decoder-memory caps for untrusted OSC 1337 terminal inline images.
pub fn fit_terminal_inline_image(
    src: &[u8],
    canvas_w_px: u32,
    canvas_h_px: u32,
    bg: Rgba<u8>,
) -> Result<Vec<u8>, image::ImageError> {
    fit_image_with_limits(
        src,
        canvas_w_px,
        canvas_h_px,
        bg,
        Some(MAX_TERMINAL_IMAGE_DIM),
        MAX_TERMINAL_IMAGE_PIXELS,
        MAX_TERMINAL_IMAGE_ALLOC,
    )
}

/// Inverse of [`fit_image_auto`]'s placement: the fraction of the SOURCE
/// image (0..1, top-left origin) that terminal cell `(cell_col, cell_row)`
/// — 0-based within the canvas rect — covers. Mirrors the bake's exact
/// scale/round/centre math, so a hit-test through this function lands on
/// the same pixels the user sees. `None` when the cell lies entirely in
/// the letterbox padding around the scaled image.
pub fn cell_source_fraction(
    (cell_col, cell_row): (u16, u16),
    (cell_w_px, cell_h_px): (u32, u32),
    (canvas_w_cells, canvas_h_cells): (u16, u16),
    (src_w, src_h): (u32, u32),
) -> Option<(f64, f64, f64, f64)> {
    if src_w == 0 || src_h == 0 || cell_col >= canvas_w_cells || cell_row >= canvas_h_cells {
        return None;
    }
    // Identical to fit_image_auto: min-scale, rounded, centred.
    let canvas_w = canvas_w_cells as f64 * cell_w_px as f64;
    let canvas_h = canvas_h_cells as f64 * cell_h_px as f64;
    let scale = f64::min(canvas_w / src_w as f64, canvas_h / src_h as f64);
    let new_w = ((src_w as f64 * scale).round()).max(1.0);
    let new_h = ((src_h as f64 * scale).round()).max(1.0);
    let off_x = ((canvas_w - new_w) / 2.0).floor();
    let off_y = ((canvas_h - new_h) / 2.0).floor();
    // The cell's pixel span, clamped to the scaled image's span; an empty
    // intersection is letterbox padding.
    let x0 = (cell_col as f64 * cell_w_px as f64 - off_x).clamp(0.0, new_w);
    let x1 = ((cell_col + 1) as f64 * cell_w_px as f64 - off_x).clamp(0.0, new_w);
    let y0 = (cell_row as f64 * cell_h_px as f64 - off_y).clamp(0.0, new_h);
    let y1 = ((cell_row + 1) as f64 * cell_h_px as f64 - off_y).clamp(0.0, new_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0 / new_w, y0 / new_h, x1 / new_w, y1 / new_h))
}

pub fn build_inline_image_osc(
    png: &[u8],
    width_cells: u16,
    height_cells: u16,
    preserve_aspect: bool,
) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    let aspect = if preserve_aspect { 1 } else { 0 };
    let size = png.len();
    format!(
        "\x1b]1337;File=inline=1;size={size};width={width_cells};height={height_cells};preserveAspectRatio={aspect}:{b64}\x07"
    )
}

/// Build a Kitty graphics-protocol transmit-and-display (`a=T`) sequence
/// placing `png` at the cursor across `width_cells` × `height_cells` cells.
/// `image_id` keys the transmitted image data; `placement_id` keys the on-
/// screen placement. Re-sending the same `(image_id, placement_id)` pair
/// REPLACES the existing placement in place (flicker-free per the Kitty spec)
/// rather than stacking a duplicate, which is what lets croft re-emit the
/// image every frame from the same per-overlay slot id. `C=1` keeps the
/// cursor from advancing; `q=2` suppresses the terminal's OK/error reply so
/// it never pollutes the crossterm stdin reader. Base64 is chunked at 4096
/// bytes (a multiple of 4) with `m=1` on every chunk but the last.
pub fn build_inline_image_kitty(
    png: &[u8],
    width_cells: u16,
    height_cells: u16,
    image_id: u32,
    placement_id: u32,
    z: i32,
) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    let len = b64.len();
    let mut out = String::with_capacity(len + 64);
    let mut start = 0usize;
    let mut first = true;
    // `z=` is only emitted when non-zero so the common above-text placements
    // stay byte-for-byte identical. A deep-negative z (see
    // `KITTY_Z_BELOW_TEXT_AND_BG`) drops the image beneath text AND non-default
    // background cells, letting an opaque tooltip box paint fully on top.
    let z_field = if z == 0 {
        String::new()
    } else {
        format!(",z={z}")
    };
    loop {
        let end = (start + 4096).min(len);
        let more = u8::from(end < len);
        if first {
            out.push_str(&format!(
                "\x1b_Gf=100,a=T,c={width_cells},r={height_cells},C=1,q=2,i={image_id},p={placement_id}{z_field},m={more};"
            ));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={more};"));
        }
        out.push_str(&b64[start..end]);
        out.push_str("\x1b\\");
        start = end;
        if start >= len {
            break;
        }
    }
    out
}

#[allow(dead_code)]
pub fn delete_kitty_image(image_id: u32) -> String {
    format!("\x1b_Ga=d,d=i,i={image_id},q=2\x1b\\")
}

/// Delete every on-screen Kitty placement (`d=a`), quietly (`q=2`). A plain
/// `\x1b[2J` clear evicts iTerm2's cached image cells but leaves Kitty
/// graphics painted on their separate layer, so the Kitty eviction path emits
/// this on the same frames the main loop clears the screen to repaint. The
/// currently-visible overlays then re-emit themselves on the post-draw flush.
pub fn delete_all_kitty_images() -> String {
    "\x1b_Ga=d,d=a,q=2\x1b\\".to_string()
}

/// 把直通 RGBA（`width`×`height`，每像素 4 字节）编码成 DEC Sixel DCS。
/// 调色板优先精确映射（≤256 色），否则按 RGB555/RGB444 量化到 ≤256 色，
/// 只有极端情况才回退 NeuQuant。Sixel 颜色值是 0–100 百分比而不是 0–255；
/// 每 6 行一个 band，按颜色输出位行并做游程压缩（`!count char`）。
pub fn encode_sixel_rgba(rgba: &[u8], width: u32, height: u32) -> String {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return String::new();
    }
    // alpha 低于阈值的像素不画（P2=1 透明背景），由宿主原来的 cell 内容
    // 透出；图标/提交图都烘焙了不透明背景，所有像素都会绘制。
    const ALPHA_CUTOFF: u8 = 128;
    // 小图优先精确调色板；大图颜色可能超过 256，直接量化走快速路径，
    // 避免对大编辑器 COMMITS 图逐次做 NeuQuant 训练。
    const EXACT_PIXEL_LIMIT: usize = 40_000;
    if w * h > EXACT_PIXEL_LIMIT {
        // 大图（编辑器 COMMITS 等）走 RGB444 单遍量化编码：量化与 band
        // 编码合并成一次像素扫描，避免每帧再遍历 265k 像素两三次。
        if let Some(out) = encode_sixel_rgba_quantized(rgba, w, h, ALPHA_CUTOFF, 4) {
            return out;
        }
        let (palette, indices, opaque) = neuquant_sixel_indices(rgba, w, h, ALPHA_CUTOFF);
        return encode_sixel_from_indices(&palette, &indices, &opaque, w, h, width, height);
    }
    let (palette, indices, opaque) = exact_sixel_indices(rgba, w, h, ALPHA_CUTOFF)
        .or_else(|| quantized_sixel_indices(rgba, w, h, ALPHA_CUTOFF, 5))
        .or_else(|| quantized_sixel_indices(rgba, w, h, ALPHA_CUTOFF, 4))
        .unwrap_or_else(|| neuquant_sixel_indices(rgba, w, h, ALPHA_CUTOFF));
    encode_sixel_from_indices(&palette, &indices, &opaque, w, h, width, height)
}

/// 把已量化的调色板/索引/不透明掩码编码成 Sixel DCS 字符串。
fn encode_sixel_from_indices(
    palette: &[u8],
    indices: &[u8],
    opaque: &[bool],
    w: usize,
    h: usize,
    width: u32,
    height: u32,
) -> String {
    let mut out = String::with_capacity(w * h / 4 + 512);
    // P2=1: positions left unset stay transparent (show prior cell content).
    out.push_str("\x1bP0;1;0q");
    out.push_str(&format!("\"1;1;{width};{height}")); // 1:1 aspect, raster size

    // Declare only the palette registers that painted (opaque) pixels use.
    let mut used = [false; 256];
    for i in 0..w * h {
        if opaque[i] {
            used[indices[i] as usize] = true;
        }
    }
    let mut used_colors: Vec<u8> = Vec::with_capacity(256);
    for (c, is_used) in used.iter().enumerate() {
        if *is_used {
            used_colors.push(c as u8);
        }
    }
    let mut slot_of_color = [0u16; 256];
    for (slot, &c) in used_colors.iter().enumerate() {
        slot_of_color[c as usize] = slot as u16;
    }
    use std::fmt::Write as _;
    let scale = |v: u8| -> u32 { (v as u32 * 100 + 127) / 255 };
    for &c in &used_colors {
        let c = c as usize;
        let (r, g, b) = (palette[c * 3], palette[c * 3 + 1], palette[c * 3 + 2]);
        let _ = write!(
            &mut out,
            "#{c};2;{};{};{}",
            scale(r),
            scale(g),
            scale(b)
        );
    }

    // 每个 band 覆盖 6 行：先遍历一次该 band 的像素，按颜色填好各自的
    // Sixel 位行，再只输出这个 band 实际出现的颜色（不再每个 band 扫描
    // 全部调色板寄存器）。旧的按颜色扫描整个 band 是「颜色数 × band 数
    // × 像素数」，重发时在 debug 构建下是主要开销。
    let mut band_bits = vec![0u8; used_colors.len() * w];
    let mut slot_seen = vec![false; used_colors.len()];
    let mut band_slots: Vec<usize> = Vec::with_capacity(32);
    let mut band = 0usize;
    while band < h {
        let rows = (h - band).min(6);
        band_slots.clear();
        for r in 0..rows {
            let y = band + r;
            for x in 0..w {
                let p = y * w + x;
                if !opaque[p] {
                    continue;
                }
                let slot = slot_of_color[indices[p] as usize] as usize;
                if !slot_seen[slot] {
                    // 本 band 首次用到这个槽位：清掉上一个 band 留下的位行。
                    slot_seen[slot] = true;
                    band_slots.push(slot);
                    band_bits[slot * w..(slot + 1) * w].fill(0);
                }
                band_bits[slot * w + x] |= 1u8 << r;
            }
        }
        let mut first_color_in_band = true;
        for &slot in &band_slots {
            let c = used_colors[slot];
            let row = &band_bits[slot * w..(slot + 1) * w];
            if !first_color_in_band {
                out.push('$'); // graphics carriage return: overlay next colour
            }
            first_color_in_band = false;
            let _ = write!(&mut out, "#{c}");
            // Run-length encode the row.
            let mut x = 0usize;
            while x < w {
                let ch = 0x3F + row[x];
                let mut run = 1usize;
                while x + run < w && row[x + run] == row[x] {
                    run += 1;
                }
                if run >= 4 {
                    let _ = write!(&mut out, "!{run}");
                    out.push(ch as char);
                } else {
                    for _ in 0..run {
                        out.push(ch as char);
                    }
                }
                x += run;
            }
        }
        for &slot in &band_slots {
            slot_seen[slot] = false;
        }
        out.push('-'); // graphics new line: advance to the next band
        band += 6;
    }

    out.push_str("\x1b\\"); // ST: terminate the DCS
    out
}

/// 精确调色板：图上实际颜色不超过 256 种时直接映射，否则返回 None。
fn exact_sixel_indices(
    rgba: &[u8],
    w: usize,
    h: usize,
    alpha_cutoff: u8,
) -> Option<(Vec<u8>, Vec<u8>, Vec<bool>)> {
    let mut palette = vec![0u8; 256 * 3];
    let mut indices = vec![0u8; w * h];
    let mut opaque = vec![false; w * h];
    let mut exact: std::collections::HashMap<u32, u8> =
        std::collections::HashMap::with_capacity(256);
    for i in 0..w * h {
        let px = &rgba[i * 4..i * 4 + 4];
        if px[3] < alpha_cutoff {
            continue;
        }
        let key = (u32::from(px[0]) << 16) | (u32::from(px[1]) << 8) | u32::from(px[2]);
        let idx = if let Some(&idx) = exact.get(&key) {
            idx
        } else {
            if exact.len() >= 256 {
                return None;
            }
            let idx = exact.len() as u8;
            exact.insert(key, idx);
            let o = idx as usize * 3;
            palette[o] = px[0];
            palette[o + 1] = px[1];
            palette[o + 2] = px[2];
            idx
        };
        opaque[i] = true;
        indices[i] = idx;
    }
    Some((palette, indices, opaque))
}

/// 按每通道 `bits` 位（5=RGB555，4=RGB444）量化成最多 256 种颜色；颜色桶
/// 超过 256 个时返回 None（调用方降一档再试）。
fn quantized_sixel_indices(
    rgba: &[u8],
    w: usize,
    h: usize,
    alpha_cutoff: u8,
    bits: u32,
) -> Option<(Vec<u8>, Vec<u8>, Vec<bool>)> {
    debug_assert!(bits >= 1 && bits < 8);
    let shift = 8 - bits;
    let levels = 1usize << bits;
    let mut lut = vec![0xFFFFu16; levels * levels * levels];
    let mut palette = vec![0u8; 256 * 3];
    let mut indices = vec![0u8; w * h];
    let mut opaque = vec![false; w * h];
    let mut used = 0usize;
    let half = 1u8 << (shift - 1);
    for i in 0..w * h {
        let px = &rgba[i * 4..i * 4 + 4];
        if px[3] < alpha_cutoff {
            continue;
        }
        let r = px[0] >> shift;
        let g = px[1] >> shift;
        let b = px[2] >> shift;
        let key = ((r as usize) << (2 * bits)) | ((g as usize) << bits) | (b as usize);
        let idx = if lut[key] == 0xFFFF {
            if used >= 256 {
                return None;
            }
            let idx = used as u8;
            lut[key] = u16::from(idx);
            let o = used * 3;
            palette[o] = (r << shift) | half;
            palette[o + 1] = (g << shift) | half;
            palette[o + 2] = (b << shift) | half;
            used += 1;
            idx
        } else {
            lut[key] as u8
        };
        opaque[i] = true;
        indices[i] = idx;
    }
    Some((palette, indices, opaque))
}

/// 超过 256 色且量化后仍超限的极少数图才走 NeuQuant；用 samplefac=10
/// 加速训练，并用 RGB444 查找表缓存 `index_of`，避免逐像素扫调色板。
fn neuquant_sixel_indices(
    rgba: &[u8],
    w: usize,
    h: usize,
    alpha_cutoff: u8,
) -> (Vec<u8>, Vec<u8>, Vec<bool>) {
    let nq = color_quant::NeuQuant::new(10, 256, &rgba[..w * h * 4]);
    let mut palette = vec![0u8; 256 * 3];
    palette.copy_from_slice(&nq.color_map_rgb());
    let mut indices = vec![0u8; w * h];
    let mut opaque = vec![false; w * h];
    let mut cache = vec![0xFFFFu16; 4096];
    for i in 0..w * h {
        let px = &rgba[i * 4..i * 4 + 4];
        if px[3] < alpha_cutoff {
            continue;
        }
        let key = (((px[0] >> 4) as usize) << 8)
            | (((px[1] >> 4) as usize) << 4)
            | ((px[2] >> 4) as usize);
        let idx = if cache[key] == 0xFFFF {
            let qpx = [
                ((px[0] >> 4) << 4) | 8,
                ((px[1] >> 4) << 4) | 8,
                ((px[2] >> 4) << 4) | 8,
                255,
            ];
            let idx = nq.index_of(&qpx) as u16;
            cache[key] = idx;
            idx
        } else {
            cache[key]
        };
        opaque[i] = true;
        indices[i] = idx as u8;
    }
    (palette, indices, opaque)
}

/// 大图（>40k 像素）的 Sixel 量化编码：把 RGB 量化和 band 位图/游程输出
/// 合并成单次像素扫描，直接在发现新颜色时分配槽位；某个 band 首次用到
/// 颜色时再补写调色板定义。每通道 `bits` 位（4=RGB444），超过 256 个颜色
/// 桶时返回 None，由调用方回退 NeuQuant。
fn encode_sixel_rgba_quantized(
    rgba: &[u8],
    w: usize,
    h: usize,
    alpha_cutoff: u8,
    bits: u32,
) -> Option<String> {
    use std::fmt::Write as _;
    debug_assert!(bits >= 1 && bits < 8);
    let shift = 8 - bits;
    let levels = 1usize << bits;
    // LUT 保存槽位+1（0=尚未分配），避免 HashMap 与单独的索引数组。
    let mut lut = vec![0u16; levels * levels * levels];
    let mut palette = [0u8; 256 * 3];
    let half = 1u8 << (shift - 1);
    let scale = |v: u8| -> u32 { (v as u32 * 100 + 127) / 255 };
    let mut out = String::with_capacity(w * h / 6 + 512);
    out.push_str("\x1bP0;1;0q");
    let _ = write!(&mut out, "\"1;1;{};{}", w, h);
    // 每个槽位占一行 band 位图（256 × w 字节）；实际只使用前 slot_count 行。
    let mut band_bits = vec![0u8; 256 * w];
    let mut defined = [false; 256];
    let mut slot_seen = [false; 256];
    let mut band_slots: Vec<usize> = Vec::with_capacity(32);
    let mut slot_count = 0usize;
    let mut band = 0usize;
    while band < h {
        let rows = (h - band).min(6);
        band_slots.clear();
        for r in 0..rows {
            let y = band + r;
            let row = &rgba[y * w * 4..(y + 1) * w * 4];
            let bit = 1u8 << r;
            for x in 0..w {
                let px = &row[x * 4..x * 4 + 4];
                if px[3] < alpha_cutoff {
                    continue;
                }
                let rq = px[0] >> shift;
                let gq = px[1] >> shift;
                let bq = px[2] >> shift;
                let key = ((rq as usize) << (2 * bits)) | ((gq as usize) << bits) | (bq as usize);
                let mut slot_p1 = lut[key];
                if slot_p1 == 0 {
                    if slot_count >= 256 {
                        return None;
                    }
                    let slot = slot_count;
                    slot_count += 1;
                    slot_p1 = (slot + 1) as u16;
                    lut[key] = slot_p1;
                    let o = slot * 3;
                    palette[o] = (rq << shift) | half;
                    palette[o + 1] = (gq << shift) | half;
                    palette[o + 2] = (bq << shift) | half;
                }
                let slot = (slot_p1 - 1) as usize;
                if !slot_seen[slot] {
                    slot_seen[slot] = true;
                    band_slots.push(slot);
                    // 清掉该槽位在前一个 band 留下的位行。
                    band_bits[slot * w..(slot + 1) * w].fill(0);
                }
                band_bits[slot * w + x] |= bit;
            }
        }
        let mut first = true;
        for &slot in &band_slots {
            if !first {
                out.push('$');
            }
            first = false;
            let c = slot as usize;
            if !defined[c] {
                defined[c] = true;
                let _ = write!(
                    &mut out,
                    "#{c};2;{};{};{}",
                    scale(palette[c * 3]),
                    scale(palette[c * 3 + 1]),
                    scale(palette[c * 3 + 2])
                );
            }
            let _ = write!(&mut out, "#{c}");
            let row = &band_bits[slot * w..(slot + 1) * w];
            let mut x = 0usize;
            while x < w {
                let ch = 0x3F + row[x];
                let mut run = 1usize;
                while x + run < w && row[x + run] == row[x] {
                    run += 1;
                }
                if run >= 4 {
                    let _ = write!(&mut out, "!{run}");
                    out.push(ch as char);
                } else {
                    for _ in 0..run {
                        out.push(ch as char);
                    }
                }
                x += run;
            }
        }
        for &slot in &band_slots {
            slot_seen[slot] = false;
        }
        out.push('-');
        band += 6;
    }
    out.push_str("\x1b\\");
    Some(out)
}

/// 把已烘焙的 PNG 解码成 RGBA 再编码成 Sixel（通用路径；COMMITS 图直接传
/// RGBA，省掉这一步解码）。调用方已经把 PNG 尺寸对齐到整 cell 像素，所以
/// Sixel 会落在同样的单元格上。
pub fn build_inline_image_sixel(png: &[u8]) -> Option<String> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    Some(encode_sixel_rgba(img.as_raw(), w, h))
}

/// Single chokepoint that turns a baked PNG into the right inline-image escape
/// for the host terminal's protocol. `id` is the stable per-overlay slot id
/// used for both the Kitty image and placement ids (see `KITTY_ID_*`); it is
/// ignored on the iTerm2 and sixel paths. Returns `None` when no inline
/// protocol is available, so callers fall back to their text/metadata rendering.
pub fn build_inline_image(
    protocol: InlineImageProtocol,
    png: &[u8],
    width_cells: u16,
    height_cells: u16,
    preserve_aspect: bool,
    id: u32,
) -> Option<String> {
    build_inline_image_z(
        protocol,
        png,
        width_cells,
        height_cells,
        preserve_aspect,
        id,
        0,
    )
}

/// Kitty z-index that places an image below BOTH text glyphs and cells with a
/// non-default background (the spec threshold is INT32_MIN/2 = -1,073,741,824).
/// Used for sidebar illustrations so a tooltip's opaque box paints fully on top
/// while the illustration still shows through the panel's transparent reserved
/// cells. iTerm2's OSC-1337 has no z-index, so on that path the tooltip is
/// re-painted after the image instead (`App::flush_tooltip_over_image`).
pub const KITTY_Z_BELOW_TEXT_AND_BG: i32 = -2_000_000_000;
// The spec threshold for "below non-default background cells" is INT32_MIN/2.
const _: () = assert!(KITTY_Z_BELOW_TEXT_AND_BG < -1_073_741_824);

/// `build_inline_image` plus a Kitty z-index (ignored on the iTerm2/Sixel/None
/// paths, which have no layer ordering control).
pub fn build_inline_image_z(
    protocol: InlineImageProtocol,
    png: &[u8],
    width_cells: u16,
    height_cells: u16,
    preserve_aspect: bool,
    id: u32,
    z: i32,
) -> Option<String> {
    match protocol {
        InlineImageProtocol::ITerm2 => Some(build_inline_image_osc(
            png,
            width_cells,
            height_cells,
            preserve_aspect,
        )),
        InlineImageProtocol::Kitty => Some(build_inline_image_kitty(
            png,
            width_cells,
            height_cells,
            id,
            id,
            z,
        )),
        InlineImageProtocol::Sixel => build_inline_image_sixel(png),
        InlineImageProtocol::None => None,
    }
}

/// Stable Kitty image/placement ids, one per inline-image overlay slot. Re-
/// transmitting an overlay with its fixed id replaces its placement in place
/// instead of stacking duplicates. Namespaced well above the small ids other
/// programs typically use; croft owns the alt-screen so collisions are
/// unlikely regardless.
pub const KITTY_ID_BASE: u32 = 0x00C0_F700; // "croft"
pub const KITTY_ID_EXPLORER: u32 = KITTY_ID_BASE + 1;
pub const KITTY_ID_SEARCH: u32 = KITTY_ID_BASE + 2;
pub const KITTY_ID_SOURCE_CONTROL: u32 = KITTY_ID_BASE + 3;
pub const KITTY_ID_REMOTE: u32 = KITTY_ID_BASE + 4;
pub const KITTY_ID_RUN_DEBUG_BAR: u32 = KITTY_ID_BASE + 5;
pub const KITTY_ID_SETTINGS: u32 = KITTY_ID_BASE + 6;
// (KITTY_ID_BASE + 7 was the welcome-panel Codeberg badge, removed with the
// repo-link row; the slot is left unused rather than renumbering the rest.)
pub const KITTY_ID_RUN_DEBUG_PANEL: u32 = KITTY_ID_BASE + 8;
pub const KITTY_ID_HERO: u32 = KITTY_ID_BASE + 9;
pub const KITTY_ID_SSH: u32 = KITTY_ID_BASE + 10;
pub const KITTY_ID_WELCOME: u32 = KITTY_ID_BASE + 11;
/// Editor image slots, indexed by physical split side (`+0` left, `+1` right),
/// so they occupy `+12` and `+13`.
pub const KITTY_ID_EDITOR_BASE: u32 = KITTY_ID_BASE + 12;
/// Extensions activity-bar icon, past the editor pair to avoid collision.
pub const KITTY_ID_EXTENSIONS: u32 = KITTY_ID_BASE + 14;
/// Customize Layout toolbar icons (top-right of the editor / welcome). One
/// stable placement id each; the side-bar / panel ids swap their on/off image
/// in place, exactly like an activity icon swaps active/inactive.
pub const KITTY_ID_LAYOUT_SIDEBAR: u32 = KITTY_ID_BASE + 15;
pub const KITTY_ID_LAYOUT_PANEL: u32 = KITTY_ID_BASE + 16;
pub const KITTY_ID_LAYOUT_CUSTOMIZE: u32 = KITTY_ID_BASE + 17;
pub const KITTY_ID_MINIMAP: u32 = KITTY_ID_BASE + 18;
/// Source-control change-count badge, emitted at z=1 over the SCM icon.
pub const KITTY_ID_SCM_BADGE: u32 = KITTY_ID_BASE + 19;
/// Explorer unsaved-file count badge, emitted at z=1 over the Explorer icon.
pub const KITTY_ID_EXPLORER_BADGE: u32 = KITTY_ID_BASE + 20;
/// Remote forwarded-ports count badge, emitted at z=1 over the Remote icon.
pub const KITTY_ID_REMOTE_BADGE: u32 = KITTY_ID_BASE + 21;
/// Testing activity icon (beaker), and its failing-test count badge at z=1.
pub const KITTY_ID_TESTING: u32 = KITTY_ID_BASE + 22;
pub const KITTY_ID_TESTING_BADGE: u32 = KITTY_ID_BASE + 23;
/// PROBLEMS panel-tab count badge: an orange circle emitted after the label.
pub const KITTY_ID_PROBLEMS_BADGE: u32 = KITTY_ID_BASE + 24;
/// The active terminal pane's newest captured inline image (imgcat). It once
/// shared +19 with the SCM badge, whose 2s keepalive and the picture's
/// per-frame re-emit then evicted each other's placement in turn.
pub const KITTY_ID_TERMINAL: u32 = KITTY_ID_BASE + 25;
/// The active editor's markdown-preview inline image (#176): the topmost
/// visible reserved block's picture.
pub const KITTY_ID_MARKDOWN: u32 = KITTY_ID_BASE + 26;
/// `croft plot`'s image/placement id (#361). A CLI run has no per-overlay
/// slot table; one fixed id in croft's namespace keeps its placement
/// distinct from the editor's own images should both share a terminal.
pub const KITTY_ID_PLOT: u32 = KITTY_ID_BASE + 27;
/// The CodeQL (QL) activity-bar icon (#578).
pub const KITTY_ID_CODEQL: u32 = KITTY_ID_BASE + 28;
/// Translucent viewport-slider overlay placed at z=1 over `KITTY_ID_MINIMAP`
/// so scrolling on Kitty moves only the small viewport box instead of
/// re-encoding and re-uploading the entire minimap strip.
pub const KITTY_ID_MINIMAP_VIEWPORT: u32 = KITTY_ID_BASE + 30;
/// The File menu activity-bar icon at the top of the bar.
pub const KITTY_ID_FILE_MENU: u32 = KITTY_ID_BASE + 31;
/// Font-free icon atlas column strips (docs/ICONS.md): one stable Kitty
/// image/placement id per screen column, allocated from `+32` upward.
pub const KITTY_ID_ICON_STRIP_BASE: u32 = KITTY_ID_BASE + 32;
/// One strip id per screen column, capped well below the id space.
pub const KITTY_ID_ICON_STRIP_MAX: u32 = 512;
/// COMMITS 提交图图片槽位（Kitty 图片/放置 id）：每次绘制一个屏幕区域，
/// 紧接 icon strip 的 id 区间之后分配。
pub const KITTY_ID_COMMIT_GRAPH_BASE: u32 = KITTY_ID_ICON_STRIP_BASE + KITTY_ID_ICON_STRIP_MAX;
/// 提交图同一帧最多同时绘制多少个区域（侧栏 + 编辑器活动/只读分栏）。
pub const KITTY_ID_COMMIT_GRAPH_MAX: u32 = 16;

/// Apply tmux DCS passthrough wrapping to an inline-image escape when needed.
/// Sixel passes through tmux natively (tmux built with sixel support renders it
/// directly), and the OSC/APC-oriented passthrough wrapper would corrupt it, so
/// sixel is never wrapped. iTerm2/Kitty escapes are wrapped only under tmux.
pub fn maybe_tmux_wrap(protocol: InlineImageProtocol, is_tmux: bool, raw: String) -> String {
    if is_tmux && protocol != InlineImageProtocol::Sixel {
        tmux_passthrough_wrap(&raw)
    } else {
        raw
    }
}

pub fn tmux_passthrough_wrap(seq: &str) -> String {
    let mut out = String::with_capacity(seq.len() + 8);
    out.push_str("\x1bPtmux;");
    for ch in seq.chars() {
        if ch == '\x1b' {
            out.push_str("\x1b\x1b");
        } else {
            out.push(ch);
        }
    }
    out.push_str("\x1b\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode an `RgbaImage` as an in-memory PNG for fixture inputs.
    fn encode_rgba_png(img: RgbaImage) -> Vec<u8> {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    /// Decode a baked PNG back into RGBA8 pixels for assertions.
    fn decode_png(png: &[u8]) -> RgbaImage {
        image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8()
    }

    /// A PNG whose header declares `w`x`h` 8-bit grayscale but whose data
    /// holds a single row: a few hundred bytes that a decoder would size its
    /// output buffer from (#1160's bomb, minus the 547 KB of zero rows).
    fn declared_grayscale_png(w: u32, h: u32) -> Vec<u8> {
        use std::io::Write as _;
        fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut crc = flate2::Crc::new();
            crc.update(kind);
            crc.update(data);
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&crc.sum().to_be_bytes());
        }
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&[0]).unwrap();
        z.write_all(&vec![0x80; w as usize]).unwrap();
        let idat = z.finish().unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut png, b"IHDR", &ihdr);
        chunk(&mut png, b"IDAT", &idat);
        chunk(&mut png, b"IEND", &[]);
        png
    }

    /// #1160: oversized headers are refused before decoding, normal images bake
    /// with letterboxing, and terminal inline image caps enforce tighter limits.
    #[test]
    fn fit_image_budget_and_terminal_caps() {
        let bg = Rgba([0, 0, 0, 255]);

        // #1160: 23000x23000 (529 MP) bomb refused before allocating.
        let bomb = declared_grayscale_png(23_000, 23_000);
        assert!(bomb.len() < 1024, "the bomb is tiny: {} bytes", bomb.len());
        let err = fit_image_auto(&bomb, 400, 300, bg)
            .expect_err("must not render")
            .to_string();
        assert!(
            err.contains("23000x23000") && err.contains("megapixels"),
            "{err}"
        );

        // Ordinary grayscale picture (native resize path) bakes letterboxed.
        let gray = image::GrayImage::from_pixel(200, 100, image::Luma([0x80]));
        let mut gray_png = Vec::new();
        image::DynamicImage::ImageLuma8(gray)
            .write_to(
                &mut std::io::Cursor::new(&mut gray_png),
                image::ImageFormat::Png,
            )
            .unwrap();
        let baked = fit_image_auto(&gray_png, 400, 400, bg).unwrap();
        let img = decode_png(&baked);
        assert_eq!(img.dimensions(), (400, 400));
        assert_eq!(
            img.get_pixel(200, 200).0,
            [0x80, 0x80, 0x80, 255],
            "the picture"
        );
        assert_eq!(img.get_pixel(200, 10).0, [0, 0, 0, 255], "the letterbox");

        // Tighter untrusted terminal inline image caps (dimension and pixel area).
        for (w, h) in [(65_535, 8192), (65_535, 1953), (8193, 10), (4096, 4096)] {
            let bomb = declared_grayscale_png(w, h);
            assert!(
                validate_terminal_inline_image(&bomb).is_err(),
                "{w}x{h} must be rejected at header validation"
            );
            assert!(
                fit_terminal_inline_image(&bomb, 400, 300, bg).is_err(),
                "{w}x{h} must be rejected by fit_terminal_inline_image"
            );
        }

        // Control: ordinary 640x400 PNG passes both validation and baking.
        let normal = encode_rgba_png(RgbaImage::from_pixel(
            640,
            400,
            Rgba([0x20, 0x40, 0x60, 255]),
        ));
        assert_eq!(validate_terminal_inline_image(&normal).unwrap(), (640, 400));
        assert!(
            !fit_terminal_inline_image(&normal, 320, 200, bg)
                .unwrap()
                .is_empty()
        );
    }

    /// Issue #217: the welcome wordmark's white letters vanished on the
    /// light theme. The ink recolor must turn near-white pixels dark while
    /// leaving colored strokes (the logo's orange) untouched, and `None`
    /// must bake byte-identically to the plain path.
    #[test]
    fn fit_image_with_ink_darkens_only_the_white_glyphs() {
        let mut src = RgbaImage::new(2, 1);
        src.put_pixel(0, 0, Rgba([0xff, 0xff, 0xff, 0xff]));
        src.put_pixel(1, 0, Rgba([0xe9, 0x7c, 0x41, 0xff]));
        let png = encode_rgba_png(src);
        let bg = Rgba([0xff, 0xff, 0xff, 0xff]);
        let baked = fit_image_with_ink(&png, 2, 1, bg, Some((0x3b, 0x3b, 0x3b))).unwrap();
        let out = decode_png(&baked);
        let white_side = out.get_pixel(0, 0);
        let orange_side = out.get_pixel(1, 0);
        assert!(
            white_side.0[0] < 0x80 && white_side.0[1] < 0x80,
            "the white glyph pixel must take the dark ink, got {white_side:?}"
        );
        assert!(
            orange_side.0[0] > 0xc0 && orange_side.0[2] < 0x80,
            "the orange stroke must pass through untouched, got {orange_side:?}"
        );
        assert_eq!(
            fit_image_with_ink(&png, 2, 1, bg, None).unwrap(),
            fit_image(&png, 2, 1, bg).unwrap()
        );
    }

    /// `compose_icon` fills corners with caller `bg`, clamps vertical bias without
    /// clipping, preserves portrait aspect ratio, and scales portrait sources to
    /// match square sibling height.
    #[test]
    fn compose_icon_raster_layout_bg_bias_and_portrait_scaling() {
        let bg = Rgba([0x1e, 0x22, 0x2e, 0xff]);

        // Positive vertical bias lowers the glyph and clamps inside the canvas.
        let square = encode_rgba_png(ImageBuffer::from_pixel(
            4,
            4,
            Rgba([0xff, 0xff, 0xff, 0xff]),
        ));
        let content_span = |png: &[u8]| -> (u32, u32) {
            let img = decode_png(png);
            let (mut top, mut bottom) = (None, None);
            for y in 0..img.height() {
                if (0..img.width()).any(|x| img.get_pixel(x, y).0 != bg.0) {
                    top.get_or_insert(y);
                    bottom = Some(y);
                }
            }
            (top.unwrap(), bottom.unwrap())
        };
        let centered = compose_icon(&square, 32, 48, false, IconInk::default(), bg, 0).unwrap();
        let lowered = compose_icon(&square, 32, 48, false, IconInk::default(), bg, 10_000).unwrap();
        let (c_top, c_bottom) = content_span(&centered);
        let (l_top, l_bottom) = content_span(&lowered);
        assert!(
            l_top > c_top && l_bottom > c_bottom && l_bottom < 48,
            "positive bias must shift down inside canvas: centered {c_top}..={c_bottom}, lowered {l_top}..={l_bottom}"
        );
        assert_eq!(
            l_bottom - l_top,
            c_bottom - c_top,
            "clamping must preserve glyph height"
        );

        // Transparent source leaves caller bg at every canvas corner.
        let blank = encode_rgba_png(ImageBuffer::from_pixel(1, 1, Rgba([0, 0, 0, 0])));
        let blank_baked =
            decode_png(&compose_icon(&blank, 32, 16, false, IconInk::default(), bg, 0).unwrap());
        for (x, y) in [(0, 0), (31, 0), (0, 15), (31, 15)] {
            assert_eq!(blank_baked.get_pixel(x, y).0, bg.0, "corner ({x},{y})");
        }

        // Portrait PNG preserves aspect (bar-bg on left/right) and fills full cell height.
        let portrait_wide = decode_png(
            &compose_icon(NO_REPO_HERO_PNG, 32, 16, false, IconInk::default(), bg, 0).unwrap(),
        );
        assert_eq!(portrait_wide.dimensions(), (32, 16));
        assert_eq!(portrait_wide.get_pixel(0, 0).0, bg.0, "left bar-bg margin");
        assert_eq!(
            portrait_wide.get_pixel(31, 0).0,
            bg.0,
            "right bar-bg margin"
        );

        let portrait_sq = decode_png(
            &compose_icon(NO_REPO_HERO_PNG, 40, 40, false, IconInk::default(), bg, 0).unwrap(),
        );
        let opaque_rows = (0..40u32)
            .filter(|&y| (0..40u32).any(|x| portrait_sq.get_pixel(x, y).0 != bg.0))
            .count() as u32;
        let target_max = (40u32.saturating_sub(4) * 9 / 10).max(8);
        assert!(
            opaque_rows + 2 >= target_max,
            "portrait icon painted {opaque_rows} rows, expected >= {} in 40x40 cell",
            target_max - 2
        );

        // Run & Debug raster asset composes cleanly through the icon pipeline.
        let run_debug = decode_png(
            &compose_icon(RUN_DEBUG_SRC_PNG, 32, 16, false, IconInk::default(), bg, 0).unwrap(),
        );
        assert_eq!(run_debug.dimensions(), (32, 16));
    }

    /// Bundled raster icon sources decode at expected geometry with transparent
    /// corners so `compose_icon` fills the bar background cleanly.
    #[test]
    fn bundled_raster_icon_assets_decode_with_transparent_backgrounds() {
        let hero = decode_png(NO_REPO_HERO_PNG);
        assert!(hero.height() > hero.width(), "hero asset must be portrait");
        assert_eq!(hero.get_pixel(0, 0).0[3], 0x00, "hero corner transparent");

        let debug = decode_png(RUN_DEBUG_SRC_PNG);
        assert_eq!(debug.dimensions(), (192, 192));
        assert!(debug.get_pixel(40, 124).0[3] >= 0xc0, "bug body opaque");
        assert!(debug.get_pixel(48, 32).0[3] >= 0xc0, "play triangle opaque");
        assert_eq!(debug.get_pixel(0, 0).0[3], 0x00, "debug corner transparent");
    }

    /// SVG codicon composition handles Inactive/Hovered/Active states and
    /// light-theme contrast (#225).
    #[test]
    fn compose_icon_svg_states_and_theme_ink() {
        let bg = Rgba([0x1e, 0x22, 0x2e, 0xff]);
        let inactive = compose_icon_svg(
            EXPLORER_SRC_SVG,
            40,
            40,
            IconState::Inactive,
            IconInk::default(),
            bg,
            0,
        )
        .unwrap();
        let hovered = compose_icon_svg(
            EXPLORER_SRC_SVG,
            40,
            40,
            IconState::Hovered,
            IconInk::default(),
            bg,
            0,
        )
        .unwrap();
        let active = compose_icon_svg(
            EXPLORER_SRC_SVG,
            40,
            40,
            IconState::Active,
            IconInk::default(),
            bg,
            0,
        )
        .unwrap();

        let (inact_img, hov_img, act_img) = (
            decode_png(&inactive),
            decode_png(&hovered),
            decode_png(&active),
        );
        assert_eq!(inact_img.dimensions(), (40, 40));
        assert_eq!(hov_img.dimensions(), (40, 40));
        assert_eq!(inact_img.get_pixel(0, 0).0, bg.0, "corner stays bar-bg");
        assert!(
            inact_img.pixels().any(|p| p.0 != bg.0),
            "glyph paints visible pixels"
        );
        let pill = [ACTIVE_PILL[0], ACTIVE_PILL[1], ACTIVE_PILL[2], 0xff];
        assert!(
            (0..40).any(|y| act_img.get_pixel(0, y).0 == pill),
            "active icon carries left-edge pill"
        );
        assert!(
            (0..40).all(|y| hov_img.get_pixel(0, y).0 != pill),
            "hovered icon must not carry the selection pill"
        );
        assert_ne!(hovered, inactive, "hover brightens the resting glyph");
        assert_ne!(hovered, active, "hover stays distinct from active");

        // #225: light-theme ink stays readable and carries the theme's pill.
        let light = crate::theme::Theme::from_id("light");
        let (r, g, b) = light.editor_bg_rgb();
        let bar = Rgba([r, g, b, 0xff]);
        let light_ink = IconInk::new(
            light.activity_icon_inactive_rgb(),
            light.activity_icon_active_rgb(),
            light.activity_icon_pill_rgb(),
        );
        let luma = |p: [u8; 4]| {
            0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
        };
        for state in [IconState::Inactive, IconState::Hovered, IconState::Active] {
            let decoded = decode_png(
                &compose_icon_svg(EXPLORER_SRC_SVG, 40, 40, state, light_ink, bar, 0).unwrap(),
            );
            assert!(
                decoded
                    .enumerate_pixels()
                    .any(|(x, _, p)| x >= 8 && luma(p.0) < 160.0),
                "{state:?} icon must stay readable on a light bar"
            );
            if state == IconState::Active {
                let (pr, pg, pb) = light.activity_icon_pill_rgb();
                assert!(
                    (0..40).any(|y| decoded.get_pixel(0, y).0 == [pr, pg, pb, 0xff]),
                    "selection bar must carry theme activeBorder"
                );
            }
        }
    }

    /// Activity-bar icons bake smaller than the default SVG fit so their
    /// 4×2-cell pictures keep real bar-background gaps between neighbours,
    /// including at small cell sizes; the default fit (used by layout icons)
    /// still fills more of the canvas.
    #[test]
    fn activity_icon_scale_leaves_vertical_gaps_on_small_cells() {
        let bg = Rgba([0x1e, 0x22, 0x2e, 0xff]);
        let ink = IconInk::default();
        let sources = [
            ("file", FILE_MENU_SRC_SVG),
            ("explorer", EXPLORER_SRC_SVG),
            ("search", SEARCH_SRC_SVG),
            ("source-control", SOURCE_CONTROL_SRC_SVG),
            ("remote", REMOTE_SRC_SVG),
            ("run-debug", RUN_DEBUG_SRC_SVG),
            ("extensions", EXTENSIONS_SRC_SVG),
            ("testing", TESTING_SRC_SVG),
            ("codeql", CODEQL_SRC_SVG),
            ("settings", SETTINGS_GEAR_SRC_SVG),
        ];
        let ink_bounds = |png: &[u8]| -> (u32, u32, u32) {
            let img = decode_png(png);
            let rows: Vec<u32> = (0..img.height())
                .filter(|&y| (0..img.width()).any(|x| img.get_pixel(x, y).0 != bg.0))
                .collect();
            (
                *rows.first().expect("glyph paints pixels"),
                *rows.last().unwrap(),
                img.width(),
            )
        };
        for (cell_w, cell_h) in [(6u32, 12u32), (8, 16), (10, 20)] {
            let (canvas_w, canvas_h) = (cell_w * 4, cell_h * 2);
            let short = canvas_w.min(canvas_h);
            let scaled_h = (short * ACTIVITY_ICON_GLYPH_PCT / 100).max(8);
            let scaled_margin = (canvas_h - scaled_h) / 2;
            let default_h = (short.saturating_sub(4) * 9 / 10).max(8);
            let default_margin = (canvas_h - default_h) / 2;
            assert!(
                scaled_margin > default_margin,
                "the scaled fit must leave more vertical padding at {cell_w}x{cell_h}"
            );
            for (name, src) in sources {
                let scaled = compose_icon_svg_scaled(
                    src,
                    canvas_w,
                    canvas_h,
                    IconState::Inactive,
                    ink,
                    bg,
                    0,
                    ACTIVITY_ICON_GLYPH_PCT,
                )
                .unwrap();
                let (top, bottom, width) = ink_bounds(&scaled);
                assert_eq!(width, canvas_w, "{name}: full 4×2-cell canvas width");
                assert!(
                    top >= scaled_margin,
                    "{name} at {canvas_w}x{canvas_h}: top ink row {top} must clear {scaled_margin}px padding"
                );
                assert!(
                    canvas_h - 1 - bottom >= scaled_margin,
                    "{name} at {canvas_w}x{canvas_h}: bottom margin {} must clear {scaled_margin}px",
                    canvas_h - 1 - bottom
                );
                let default =
                    compose_icon_svg(src, canvas_w, canvas_h, IconState::Inactive, ink, bg, 0)
                        .unwrap();
                let (default_top, default_bottom, _) = ink_bounds(&default);
                assert!(
                    default_top < top || default_bottom > bottom,
                    "{name} at {canvas_w}x{canvas_h}: scaled glyph must be smaller than the default"
                );
            }
        }
    }

    /// Count badge widens only past 99, draws accent pill + white digits, fits a
    /// full circle on narrow cells, and rejects zero-sized requests.
    #[test]
    fn count_badge_sizing_and_rendering() {
        for (count, want_w) in [(1, 2), (99, 2), (100, 3)] {
            assert_eq!(count_badge_cells_w(count), want_w, "count={count}");
        }

        let bg = Rgba([0x20, 0x20, 0x20, 0xff]);
        let accent = (0x4e, 0x9a, 0xff);
        let lit = Rgba([accent.0, accent.1, accent.2, 0xff]);
        assert!(compose_count_badge(1, 0, 18, accent, bg).is_none());

        let std_img = decode_png(&compose_count_badge(3, 9, 18, accent, bg).unwrap());
        assert_eq!(std_img.dimensions(), (18, 18));
        assert!(std_img.pixels().any(|q| *q == lit), "accent pill");
        assert!(
            std_img
                .pixels()
                .any(|q| *q == Rgba([0xff, 0xff, 0xff, 0xff])),
            "white digit"
        );

        // 10x24 cell (<1:2): 20x24 badge draws an unclipped centred circle.
        let narrow = decode_png(&compose_count_badge(3, 10, 24, accent, bg).unwrap());
        assert_eq!(narrow.dimensions(), (20, 24));
        assert_eq!(*narrow.get_pixel(0, 12), lit, "left edge reached");
        assert_eq!(*narrow.get_pixel(19, 12), lit, "right edge reached");
        assert_eq!(*narrow.get_pixel(10, 0), bg, "top row stays bg");
        assert_eq!(*narrow.get_pixel(10, 23), bg, "bottom row stays bg");
    }

    /// Every fixed Kitty image id owns exactly one placement: two overlays
    /// sharing an id replace each other's placement on every re-transmit
    /// (the terminal pane picture once evicted the SCM badge and vice
    /// versa, 2s keepalive against per-frame re-emit).
    #[test]
    fn kitty_image_ids_are_pairwise_distinct() {
        let ids = [
            ("FILE_MENU", KITTY_ID_FILE_MENU),
            ("EXPLORER", KITTY_ID_EXPLORER),
            ("SEARCH", KITTY_ID_SEARCH),
            ("SOURCE_CONTROL", KITTY_ID_SOURCE_CONTROL),
            ("REMOTE", KITTY_ID_REMOTE),
            ("RUN_DEBUG_BAR", KITTY_ID_RUN_DEBUG_BAR),
            ("SETTINGS", KITTY_ID_SETTINGS),
            ("RUN_DEBUG_PANEL", KITTY_ID_RUN_DEBUG_PANEL),
            ("HERO", KITTY_ID_HERO),
            ("SSH", KITTY_ID_SSH),
            ("WELCOME", KITTY_ID_WELCOME),
            ("EDITOR_LEFT", KITTY_ID_EDITOR_BASE),
            ("EDITOR_RIGHT", KITTY_ID_EDITOR_BASE + 1),
            ("EXTENSIONS", KITTY_ID_EXTENSIONS),
            ("PLOT", KITTY_ID_PLOT),
            ("LAYOUT_SIDEBAR", KITTY_ID_LAYOUT_SIDEBAR),
            ("LAYOUT_PANEL", KITTY_ID_LAYOUT_PANEL),
            ("LAYOUT_CUSTOMIZE", KITTY_ID_LAYOUT_CUSTOMIZE),
            ("MINIMAP", KITTY_ID_MINIMAP),
            ("MINIMAP_VIEWPORT", KITTY_ID_MINIMAP_VIEWPORT),
            ("TERMINAL", KITTY_ID_TERMINAL),
            ("MARKDOWN", KITTY_ID_MARKDOWN),
            ("SCM_BADGE", KITTY_ID_SCM_BADGE),
            ("EXPLORER_BADGE", KITTY_ID_EXPLORER_BADGE),
            ("REMOTE_BADGE", KITTY_ID_REMOTE_BADGE),
            ("TESTING", KITTY_ID_TESTING),
            ("CODEQL", KITTY_ID_CODEQL),
            ("TESTING_BADGE", KITTY_ID_TESTING_BADGE),
            ("PROBLEMS_BADGE", KITTY_ID_PROBLEMS_BADGE),
        ];
        for (i, (an, a)) in ids.iter().enumerate() {
            for (bn, b) in &ids[i + 1..] {
                assert_ne!(a, b, "{an} and {bn} share Kitty image id {a:#x}");
            }
        }
        // Every single-picture id must stay below the icon-strip range,
        // or a newly added overlay id would collide with a column strip.
        for (name, id) in ids {
            assert!(
                id < KITTY_ID_ICON_STRIP_BASE,
                "{name} uses {id:#x}, inside the icon-strip id range from {KITTY_ID_ICON_STRIP_BASE:#x}"
            );
        }
        assert!(
            KITTY_ID_ICON_STRIP_BASE
                .checked_add(KITTY_ID_ICON_STRIP_MAX - 1)
                .is_some(),
            "icon-strip id range overflows u32"
        );
    }

    /// Environment predicates classify iTerm2/WezTerm (excluding Ghostty), force
    /// overrides, OSK auto-raise, tmux/screen, and Termux signals.
    #[test]
    fn terminal_env_predicates() {
        for (val, want) in [
            (Some("iTerm.app"), true),
            (Some("WezTerm"), true),
            (Some("ghostty"), false),
            (Some("Apple_Terminal"), false),
            (None, false),
        ] {
            assert_eq!(is_iterm2_term_program(val), want, "iterm2({val:?})");
        }

        for (val, want) in [
            (Some("1"), true),
            (Some("true"), true),
            (Some("yes"), true),
            (Some("on"), true),
            (Some("0"), false),
            (None, false),
        ] {
            assert_eq!(force_inline_images(val), want, "force({val:?})");
        }

        for (termux, force, want) in [
            (true, None, true),
            (false, Some("1"), true),
            (false, Some("true"), true),
            (false, Some("0"), false),
            (false, None, false),
        ] {
            assert_eq!(osk_env(termux, force), want, "osk({termux}, {force:?})");
        }

        for (term, tmux, want) in [
            (None, Some("/tmp/tmux-501/default,1234,0"), true),
            (None, Some(""), false),
            (Some("screen-256color"), None, true),
            (Some("xterm-256color"), None, false),
        ] {
            assert_eq!(is_tmux_env(term, tmux), want, "tmux({term:?}, {tmux:?})");
        }

        for (ver, prefix, want) in [
            (Some("0.118.0"), None, true),
            (None, Some("/data/data/com.termux/files/usr"), true),
            (Some(""), None, false),
            (None, Some("/usr"), false),
            (None, None, false),
        ] {
            assert_eq!(
                is_termux_env(ver, prefix),
                want,
                "termux({ver:?}, {prefix:?})"
            );
        }
    }

    /// Inline-image protocol resolution handles iTerm2, WezTerm, Ghostty/Kitty
    /// (including `TERM` over SSH), croft pane gating (#1453), and switch warnings.
    #[test]
    fn inline_image_protocol_detection_and_switch_warning() {
        for (label, tp, term, want) in [
            (
                "iTerm2",
                Some("iTerm.app"),
                None,
                InlineImageProtocol::ITerm2,
            ),
            (
                "WezTerm",
                Some("WezTerm"),
                None,
                InlineImageProtocol::ITerm2,
            ),
            ("Ghostty", Some("ghostty"), None, InlineImageProtocol::Kitty),
            (
                "Kitty TERM",
                None,
                Some("xterm-kitty"),
                InlineImageProtocol::Kitty,
            ),
            (
                "Ghostty SSH TERM",
                None,
                Some("xterm-ghostty"),
                InlineImageProtocol::Kitty,
            ),
            (
                "Apple Terminal",
                Some("Apple_Terminal"),
                Some("xterm-256color"),
                InlineImageProtocol::None,
            ),
            ("none/Termux", None, None, InlineImageProtocol::None),
        ] {
            assert_eq!(inline_image_protocol_for(tp, term), want, "{label}");
        }

        // #1453: croft panes speak OSC 1337 only when CROFT_INLINE_IMAGES=1.
        for (tp, term, gate, want) in [
            (
                Some("croft"),
                Some("xterm-256color"),
                Some("1"),
                InlineImageProtocol::ITerm2,
            ),
            (
                Some("croft"),
                Some("xterm-256color"),
                Some("0"),
                InlineImageProtocol::None,
            ),
            (
                Some("croft"),
                Some("xterm-256color"),
                None,
                InlineImageProtocol::None,
            ),
            (
                Some("croft"),
                Some("xterm-256color"),
                Some(""),
                InlineImageProtocol::None,
            ),
            (
                Some("ghostty"),
                Some("xterm-256color"),
                Some("0"),
                InlineImageProtocol::Kitty,
            ),
            (
                Some("Apple_Terminal"),
                None,
                Some("1"),
                InlineImageProtocol::None,
            ),
        ] {
            assert_eq!(
                inline_image_protocol_in(tp, term, gate),
                want,
                "in({tp:?}, {term:?}, {gate:?})"
            );
        }

        for (proto, termux, want) in [
            (InlineImageProtocol::None, false, true),
            (InlineImageProtocol::ITerm2, false, false),
            (InlineImageProtocol::Kitty, false, false),
            (InlineImageProtocol::Sixel, false, false),
            (InlineImageProtocol::None, true, false),
        ] {
            assert_eq!(
                terminal_warrants_switch_warning(proto, termux),
                want,
                "warn({proto:?}, termux={termux})"
            );
        }

        // croft 面板显式关闭图片时，协议判定与 SetColors/底色支持判定必须一致：
        // CROFT_INLINE_IMAGES=0 优先于 CROFT_FORCE_INLINE_IMAGES=1；仅远程启动
        // 命令那种“只有 force、没有门控”的环境才允许 force 生效。
        assert_eq!(
            resolve_inline_image_protocol(
                Some(CROFT_TERM_PROGRAM),
                Some("xterm-256color"),
                Some("0"),
                false,
                Some("1"),
                Some("/usr/share/ghostty"),
                Some("1")
            ),
            InlineImageProtocol::None
        );
        for (tp, gate, force, want) in [
            (Some(CROFT_TERM_PROGRAM), Some("0"), Some("1"), false),
            (Some(CROFT_TERM_PROGRAM), Some("0"), None, false),
            (Some(CROFT_TERM_PROGRAM), None, Some("1"), true),
            (Some(CROFT_TERM_PROGRAM), Some("1"), Some("1"), true),
            (Some("iTerm.app"), None, None, true),
            (None, None, Some("1"), true),
        ] {
            assert_eq!(
                iterm2_inline_support_in(tp, gate, force),
                want,
                "support({tp:?}, {gate:?}, {force:?})"
            );
        }
    }

    /// Cached environment detectors match live reads across threads (#2062), and
    /// `PLAIN_HOST_FRAMES` overrides only the calling thread.
    #[test]
    fn cached_env_detectors_and_plain_host_thread_override() {
        let kept = (
            detect_inline_image_protocol(),
            detect_iterm2_inline_support(),
        );
        assert_eq!(
            kept,
            (read_inline_image_protocol(), read_iterm2_inline_support())
        );

        PLAIN_HOST_FRAMES.with(|f| f.set(true));
        let plain = (
            detect_inline_image_protocol(),
            detect_iterm2_inline_support(),
        );
        let other = std::thread::spawn(|| {
            (
                detect_inline_image_protocol(),
                detect_iterm2_inline_support(),
            )
        })
        .join()
        .unwrap();
        PLAIN_HOST_FRAMES.with(|f| f.set(false));

        assert_eq!(plain, (InlineImageProtocol::None, false));
        assert_eq!(other, kept);

        let tmux_env = is_tmux_env(
            std::env::var("TERM").ok().as_deref(),
            std::env::var("TMUX").ok().as_deref(),
        );
        assert_eq!(detect_tmux(), tmux_env);
        assert_eq!(detect_tmux(), tmux_env);
    }

    /// OSC 1337 framing carries introducer, cell geometry, aspect flag, base64
    /// payload, and BEL terminator.
    #[test]
    fn osc1337_wire_encoding() {
        let seq = build_inline_image_osc(b"PNGDATA", 4, 3, true);
        assert!(seq.starts_with("\x1b]1337;File="), "prefix: {seq:?}");
        assert!(seq.ends_with('\x07'), "BEL terminator: {seq:?}");
        for needle in [
            "inline=1",
            "width=4",
            "height=3",
            "preserveAspectRatio=1",
            ":UE5HREFUQQ==",
        ] {
            assert!(seq.contains(needle), "missing {needle} in {seq:?}");
        }
    }

    /// Kitty graphics protocol framing carries control flags, optional z-index,
    /// 4096-byte base64 chunking, and quiet delete commands.
    #[test]
    fn kitty_graphics_wire_encoding_and_delete() {
        let seq = build_inline_image_kitty(b"PNGDATA", 4, 3, 7, 42, 0);
        assert!(seq.starts_with("\x1b_G"), "APC prefix: {seq:?}");
        assert!(seq.ends_with("\x1b\\"), "ST terminator: {seq:?}");
        assert!(!seq.contains("z="), "omit z when zero: {seq:?}");
        for needle in [
            "f=100",
            "a=T",
            "c=4",
            "r=3",
            "i=7",
            "p=42",
            "C=1",
            "q=2",
            ";UE5HREFUQQ==",
        ] {
            assert!(seq.contains(needle), "missing {needle} in {seq:?}");
        }

        let below = build_inline_image_kitty(b"PNGDATA", 4, 3, 7, 7, KITTY_Z_BELOW_TEXT_AND_BG);
        assert!(
            below.contains(&format!("z={KITTY_Z_BELOW_TEXT_AND_BG}")),
            "deep-negative z: {below:?}"
        );

        // Payloads over 4096 base64 bytes split with m=1 on non-final chunks.
        let big = build_inline_image_kitty(&[0xABu8; 4000], 4, 3, 7, 7, 0);
        let chunks: Vec<&str> = big.split("\x1b\\").filter(|s| !s.is_empty()).collect();
        assert!(
            chunks.len() >= 2,
            "expected multiple chunks, got {}",
            chunks.len()
        );
        assert!(chunks[0].contains("m=1") && chunks[0].contains("f=100"));
        assert!(chunks.last().unwrap().contains("m=0"));
        for mid in &chunks[1..chunks.len() - 1] {
            assert!(
                mid.contains("m=1") && !mid.contains("f=100"),
                "mid: {mid:?}"
            );
        }

        let del_one = delete_kitty_image(7);
        assert!(del_one.starts_with("\x1b_G") && del_one.ends_with("\x1b\\"));
        for needle in ["a=d", "d=i", "i=7", "q=2"] {
            assert!(
                del_one.contains(needle),
                "del_one missing {needle}: {del_one:?}"
            );
        }
        let del_all = delete_all_kitty_images();
        assert!(del_all.starts_with("\x1b_G") && del_all.ends_with("\x1b\\"));
        for needle in ["a=d", "d=a", "q=2"] {
            assert!(
                del_all.contains(needle),
                "del_all missing {needle}: {del_all:?}"
            );
        }
    }

    /// Sixel encoder produces valid DCS payloads, rejects degenerate inputs, and
    /// `build_inline_image` dispatches across all four protocol variants.
    #[test]
    fn sixel_encoding_and_protocol_dispatch() {
        let rgba = [255u8, 0, 0, 255].repeat(4);
        let sixel = encode_sixel_rgba(&rgba, 2, 2);
        assert!(sixel.starts_with("\x1bP0;1;0q"), "DCS intro: {sixel:?}");
        assert!(sixel.contains("\"1;1;2;2"), "raster attrs: {sixel:?}");
        assert!(sixel.contains('#'), "palette register: {sixel:?}");
        assert!(sixel.ends_with("\x1b\\"), "ST terminator: {sixel:?}");
        assert_eq!(encode_sixel_rgba(&[], 0, 0), "");
        assert_eq!(encode_sixel_rgba(&[0, 0, 0, 0], 4, 4), "");

        let png = encode_rgba_png(ImageBuffer::from_pixel(2, 2, Rgba([10, 200, 30, 255])));
        let osc = build_inline_image(InlineImageProtocol::ITerm2, b"PNGDATA", 4, 3, false, 11)
            .expect("iTerm2");
        assert!(osc.starts_with("\x1b]1337;File="));

        let kitty = build_inline_image(InlineImageProtocol::Kitty, b"PNGDATA", 4, 3, false, 11)
            .expect("Kitty");
        assert!(kitty.starts_with("\x1b_G") && kitty.contains("i=11") && kitty.contains("p=11"));

        let dispatched_sixel =
            build_inline_image(InlineImageProtocol::Sixel, &png, 2, 2, false, 0).expect("Sixel");
        assert!(dispatched_sixel.starts_with("\x1bP") && dispatched_sixel.ends_with("\x1b\\"));

        assert!(
            build_inline_image(InlineImageProtocol::None, b"PNGDATA", 4, 3, false, 11).is_none()
        );
    }

    /// Tmux DCS passthrough doubles inner ESC bytes and skips native Sixel.
    #[test]
    fn tmux_passthrough_wrapping() {
        let inner = "\x1b]1337;File=inline=1:DATA\x07";
        let wrapped = tmux_passthrough_wrap(inner);
        assert!(wrapped.starts_with("\x1bPtmux;"), "DCS prefix");
        assert!(wrapped.ends_with("\x1b\\"), "ST terminator");
        assert!(wrapped.contains("\x1b\x1b]1337"), "inner ESC doubled");

        let raw = "\x1bPq#0;2;0;0;0-\x1b\\".to_string();
        assert_eq!(
            maybe_tmux_wrap(InlineImageProtocol::Sixel, true, raw.clone()),
            raw
        );
        assert!(
            maybe_tmux_wrap(InlineImageProtocol::ITerm2, true, raw.clone())
                .starts_with("\x1bPtmux;")
        );
        assert_eq!(
            maybe_tmux_wrap(InlineImageProtocol::ITerm2, false, raw.clone()),
            raw
        );
    }

    /// DA1 sixel token detection and combined kitty-keyboard + DA1 `HostProbe::parse` (#1007).
    #[test]
    fn da1_and_host_probe_parsing() {
        for (reply, want) in [
            (b"\x1b[?62;1;4;6;9;15c".as_slice(), true),
            (b"\x1b[?62;4c".as_slice(), true),
            (b"\x1b[?4;6c".as_slice(), true),
            (b"\x1b[?1;2c".as_slice(), false),
            (b"\x1b[?62;14;64c".as_slice(), false),
            (b"".as_slice(), false),
            (b"hello".as_slice(), false),
        ] {
            assert_eq!(da1_advertises_sixel(reply), want, "da1({reply:?})");
        }

        assert_eq!(
            HostProbe::parse(b"\x1b[?0u\x1b[?62;22c"),
            HostProbe {
                answered: true,
                sixel: false,
                kitty_keyboard: true,
                declrmm: false,
                cell_pixel: None,
            }
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[?63;1;2;4;6;9;15;22c"),
            HostProbe {
                answered: true,
                sixel: true,
                kitty_keyboard: false,
                declrmm: false,
                cell_pixel: None,
            }
        );
        assert_eq!(
            HostProbe::parse(b"x\x1b[?15u\x1b[?69;2$y\x1b[?4;6c"),
            HostProbe {
                answered: true,
                sixel: true,
                kitty_keyboard: true,
                declrmm: true,
                cell_pixel: None,
            }
        );
        assert!(HostProbe::parse(b"\x1b[?69;1$y\x1b[?62c").declrmm);
        assert!(!HostProbe::parse(b"\x1b[?69;0$y\x1b[?62c").declrmm);
        assert!(!HostProbe::parse(b"\x1b[?69;4$y\x1b[?62c").declrmm);
        assert_eq!(HostProbe::parse(b""), HostProbe::default());
        assert!(!HostProbe::parse(b"\x1b[?1u").answered);

        // XTWINOPS geometry reports: CSI 16 t carries cell height then width;
        // CSI 14 t + CSI 18 t combine when 16 t is unanswered.
        assert_eq!(
            HostProbe::parse(b"\x1b[6;20;10t\x1b[?62;4c"),
            HostProbe {
                answered: true,
                sixel: true,
                kitty_keyboard: false,
                declrmm: false,
                cell_pixel: Some((10, 20)),
            }
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[4;400;600t\x1b[8;25;60t\x1b[?62;4c").cell_pixel,
            Some((10, 16))
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[6;20;10t\x1b[4;400;600t\x1b[8;25;60t").cell_pixel,
            Some((10, 20)),
            "16 t wins over 14 t + 18 t"
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[4;400;600t\x1b[?62;4c").cell_pixel,
            None,
            "14 t needs 18 t to find the cell size"
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[6;0;10t\x1b[8;0;60t\x1b[4;400;0t").cell_pixel,
            None
        );
        assert_eq!(
            HostProbe::parse(b"\x1b[7;20;10t").cell_pixel,
            None,
            "only 4/6/8 are geometry replies"
        );
        assert_eq!(xtwinops_cell_pixel("plain"), None);
        assert_eq!(
            xtwinops_cell_pixel("\x1b[6;20;10;5t"),
            None,
            "extra params are malformed"
        );
        assert_eq!(CELL_PIXEL_QUERY, b"\x1b[16t\x1b[14t\x1b[18t");
        #[cfg(unix)]
        {
            assert_eq!(HOST_PROBE_TAIL, b"\x1b[?u\x1b[?69$p\x1b[c");
        }
    }

    #[cfg(unix)]
    #[test]
    fn nonblocking_da1_read_drains_without_stalling_and_resumes_cleanly() {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let mut partial = Vec::new();
        // Empty pipe returns immediately with false (0 ms stall).
        let t0 = std::time::Instant::now();
        assert!(!read_da1_reply_nonblocking(fds[0], &mut partial));
        assert!(t0.elapsed() < std::time::Duration::from_millis(50));
        // Partial arrival (DECRPM without DA1 yet) buffers bytes without blocking.
        let part1 = b"\x1b[?0u\x1b[?69;2$y";
        assert_eq!(
            unsafe { libc::write(fds[1], part1.as_ptr().cast(), part1.len()) },
            part1.len() as isize
        );
        assert!(!read_da1_reply_nonblocking(fds[0], &mut partial));
        assert_eq!(partial, part1);
        // Completing DA1 finishes immediately and preserves trailing keystroke.
        let part2 = b"\x1b[?62;4cZ";
        assert_eq!(
            unsafe { libc::write(fds[1], part2.as_ptr().cast(), part2.len()) },
            part2.len() as isize
        );
        assert!(read_da1_reply_nonblocking(fds[0], &mut partial));
        let probe = HostProbe::parse(&partial);
        assert!(probe.answered && probe.sixel && probe.kitty_keyboard && probe.declrmm);
        let mut next = 0u8;
        assert_eq!(unsafe { libc::read(fds[0], (&raw mut next).cast(), 1) }, 1);
        assert_eq!(next, b'Z');
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }

    /// #1973: a terminal writes its whole DA1 reply at once. The probe must
    /// read all of it at once too, not wait out its timeout after the first
    /// byte, and must leave a key typed straight after it unread.
    #[cfg(unix)]
    #[test]
    fn a_da1_reply_sent_in_one_write_is_read_without_waiting() {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let sent = b"\x1b[?62;4;22cx";
        let n = unsafe { libc::write(fds[1], sent.as_ptr().cast(), sent.len()) };
        assert_eq!(n, sent.len() as isize);
        let start = std::time::Instant::now();
        let reply = read_da1_reply(fds[0], std::time::Duration::from_secs(5));
        let waited = start.elapsed();
        let mut next = 0u8;
        let left = unsafe { libc::read(fds[0], (&raw mut next).cast(), 1) };
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        assert!(
            waited < std::time::Duration::from_secs(2),
            "the probe waited {waited:?} on a reply it already had"
        );
        assert_eq!(reply, b"\x1b[?62;4;22c");
        assert!(da1_advertises_sixel(&reply));
        assert_eq!((left, next), (1, b'x'), "the key after the reply was eaten");
    }

    /// Canvas 100×40 cells of 10×20 px = 1000×800 px; source 500×200 px.
    /// fit_image_auto scales by min(1000/500, 800/200) = 2 → 1000×400 px,
    /// centred with a 200 px letterbox band above and below.
    #[test]
    fn cell_source_fraction_inverts_the_fit_placement() {
        assert_eq!(
            cell_source_fraction((0, 10), (10, 20), (100, 40), (500, 200)),
            Some((0.0, 0.0, 0.01, 0.05))
        );
        assert_eq!(
            cell_source_fraction((50, 20), (10, 20), (100, 40), (500, 200)),
            Some((0.5, 0.5, 0.51, 0.55))
        );
        assert_eq!(
            cell_source_fraction((0, 0), (10, 20), (100, 40), (500, 200)),
            None
        );
        assert_eq!(
            cell_source_fraction((0, 9), (10, 20), (100, 40), (500, 200)),
            None
        );
        assert_eq!(
            cell_source_fraction((0, 7), (10, 20), (100, 40), (500, 250)),
            Some((0.0, 0.0, 0.01, 0.02))
        );
    }

    #[test]
    fn kitty_and_ghostty_env_detection_aligns_protocol_and_host_probe() {
        // 1. TERM=xterm-256color + 非空 KITTY_WINDOW_ID / GHOSTTY_RESOURCES_DIR：
        // 协议与主机探测同源命中 Kitty（Ghostty 开 declrmm，Kitty 关 declrmm）。
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("xterm-256color"),
                None,
                false,
                Some("1"),
                None,
                None
            ),
            InlineImageProtocol::Kitty
        );
        let kitty_probe =
            known_host_probe_for_env(None, Some("xterm-256color"), false, Some("1"), None)
                .expect("kitty probe");
        assert!(kitty_probe.kitty_keyboard && !kitty_probe.sixel && !kitty_probe.declrmm);

        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("xterm-256color"),
                None,
                false,
                None,
                Some("/usr/share/ghostty"),
                None
            ),
            InlineImageProtocol::Kitty
        );
        let ghostty_probe = known_host_probe_for_env(
            None,
            Some("xterm-256color"),
            false,
            None,
            Some("/usr/share/ghostty"),
        )
        .expect("ghostty probe");
        assert!(ghostty_probe.kitty_keyboard && !ghostty_probe.sixel && ghostty_probe.declrmm);

        // 2. 空字符串变量两边一致拒绝，不再出现“跳过 Sixel 探测却未启用 Kitty”脱节。
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("xterm-256color"),
                None,
                false,
                Some(""),
                Some(""),
                None
            ),
            InlineImageProtocol::None
        );
        assert_eq!(
            known_host_probe_for_env(None, Some("xterm-256color"), false, Some(""), Some("")),
            None
        );

        // 3. tmux / screen 多路复用器下两边均不通过辅助变量猜测 Kitty。
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("xterm-256color"),
                None,
                true,
                Some("1"),
                Some("/usr/share/ghostty"),
                None
            ),
            InlineImageProtocol::None
        );
        assert_eq!(
            known_host_probe_for_env(
                None,
                Some("xterm-256color"),
                true,
                Some("1"),
                Some("/usr/share/ghostty")
            ),
            None
        );
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("screen-256color"),
                None,
                false,
                Some("1"),
                None,
                None
            ),
            InlineImageProtocol::None
        );
        assert_eq!(
            known_host_probe_for_env(None, Some("screen-256color"), false, Some("1"), None),
            None
        );
        // 纯函数自身也识别 tmux* TERM，避免调用方漏传 in_tmux_or_screen 时误判。
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("tmux-256color"),
                None,
                false,
                Some("1"),
                None,
                None
            ),
            InlineImageProtocol::None
        );
        assert_eq!(
            known_host_probe_for_env(None, Some("tmux-256color"), false, Some("1"), None),
            None
        );

        // 4. 其它明确 TERM_PROGRAM（vscode / Apple_Terminal）继承了外层 KITTY_WINDOW_ID 时不误判。
        for tp in ["vscode", "Apple_Terminal"] {
            assert_eq!(
                resolve_inline_image_protocol(
                    Some(tp),
                    Some("xterm-256color"),
                    None,
                    false,
                    Some("1"),
                    Some("/usr/share/ghostty"),
                    None
                ),
                InlineImageProtocol::None,
                "TERM_PROGRAM={tp} 不应被父终端泄漏变量误判"
            );
            assert_eq!(
                known_host_probe_for_env(
                    Some(tp),
                    Some("xterm-256color"),
                    false,
                    Some("1"),
                    Some("/usr/share/ghostty")
                ),
                None
            );
        }

        // 5. 嵌套 croft 面板在 CROFT_INLINE_IMAGES=0 时严格保持关闭，即使存在外层变量或 force。
        assert_eq!(
            resolve_inline_image_protocol(
                Some(CROFT_TERM_PROGRAM),
                Some("xterm-256color"),
                Some("0"),
                false,
                Some("1"),
                Some("/usr/share/ghostty"),
                Some("1")
            ),
            InlineImageProtocol::None
        );
        // 远程 croft 启动命令只带 force + TERM_PROGRAM=croft（没有面板 gate）时，force 须生效。
        assert_eq!(
            resolve_inline_image_protocol(
                Some(CROFT_TERM_PROGRAM),
                Some("xterm-256color"),
                None,
                false,
                None,
                None,
                Some("1")
            ),
            InlineImageProtocol::ITerm2
        );
        // 没有门控也没有 force 时，继承外层 Kitty 变量仍不得越权。
        assert_eq!(
            resolve_inline_image_protocol(
                Some(CROFT_TERM_PROGRAM),
                Some("xterm-256color"),
                None,
                false,
                Some("1"),
                Some("/usr/share/ghostty"),
                None
            ),
            InlineImageProtocol::None
        );

        // 6. 显式 CROFT_FORCE_INLINE_IMAGES=1 优先于辅助变量推断（保持 iTerm2 覆盖语义）。
        assert_eq!(
            resolve_inline_image_protocol(
                None,
                Some("xterm-256color"),
                None,
                false,
                Some("1"),
                None,
                Some("1")
            ),
            InlineImageProtocol::ITerm2
        );

        // 7. TERM_PROGRAM=kitty/ghostty 自身即可判定宿主，无须额外环境变量。
        assert_eq!(
            resolve_inline_image_protocol(
                Some("kitty"),
                Some("xterm-256color"),
                None,
                false,
                None,
                None,
                None
            ),
            InlineImageProtocol::Kitty
        );
        assert_eq!(
            resolve_inline_image_protocol(
                Some("ghostty"),
                Some("xterm-256color"),
                None,
                false,
                None,
                None,
                None
            ),
            InlineImageProtocol::Kitty
        );
        let ghostty_probe =
            known_host_probe_for_env(Some("ghostty"), None, false, None, None).expect("ghostty");
        assert!(ghostty_probe.declrmm);
        let kitty_probe =
            known_host_probe_for_env(Some("kitty"), None, false, None, None).expect("kitty");
        assert!(!kitty_probe.declrmm);

        // 8. 显式 TERM_PROGRAM=kitty/ghostty 优先于泄漏的对侧辅助变量：
        //    Kitty 下残留 GHOSTTY_RESOURCES_DIR 不得误开 DECLRMM（Kitty 不支持
        //    DECSLRM），Ghostty 下残留 KITTY_WINDOW_ID 也不得误关。
        assert_eq!(
            known_kitty_or_ghostty_from_env(
                Some("kitty"),
                Some("xterm-256color"),
                false,
                None,
                Some("/usr/share/ghostty")
            ),
            Some(false)
        );
        let leaked_ghostty_dir_probe = known_host_probe_for_env(
            Some("kitty"),
            Some("xterm-256color"),
            false,
            None,
            Some("/usr/share/ghostty"),
        )
        .expect("kitty probe with leaked ghostty dir");
        assert!(!leaked_ghostty_dir_probe.declrmm);
        assert_eq!(
            resolve_inline_image_protocol(
                Some("kitty"),
                Some("xterm-256color"),
                None,
                false,
                None,
                Some("/usr/share/ghostty"),
                None
            ),
            InlineImageProtocol::Kitty
        );

        assert_eq!(
            known_kitty_or_ghostty_from_env(
                Some("ghostty"),
                Some("xterm-256color"),
                false,
                Some("1"),
                None
            ),
            Some(true)
        );
        let leaked_kitty_id_probe = known_host_probe_for_env(
            Some("ghostty"),
            Some("xterm-256color"),
            false,
            Some("1"),
            None,
        )
        .expect("ghostty probe with leaked kitty id");
        assert!(leaked_kitty_id_probe.declrmm);
    }
}
