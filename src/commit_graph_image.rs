//! COMMITS 提交图的图形渲染（不依赖字体）。
//!
//! 支持内联图片协议的终端（Kitty / iTerm2 / Sixel）把提交图 rail 区画成一张
//! 按 cell 像素对齐的 PNG：节点、竖线、上下短线、merge 曲线和分支合流
//! 都是矢量图形经自适应超采样（4x/2x/1x）光栅化后的像素，不使用 `●` / `│` / 盲文或
//! 任何图标字体。不支持图片协议的终端继续走 `commit_graph.rs` 里原有的
//! 字符图回退。
//!
//! 每帧的绘制请求由 [`begin_frame`] 清空、[`push_request`] 记录，App 在
//! post-draw flush 中消费并交给 `app::commit_graph_images` 发送。

use std::cell::RefCell;

use ratatui::buffer::Buffer;

/// 一条边的图形描述（全部使用图片内坐标：图片行 0 是固定的 working tree
/// 行，提交行从 1 开始；`from_row <= 0` 表示子提交在视口上方、边从首行
/// 提交的上边界进入；父提交在图片底部之外时 `to_row` 为 `None` 或
/// `>= rows`）。
#[derive(Clone, Debug)]
pub struct GraphImageEdge {
    /// 子提交所在图片行；`<= 0` 表示子提交在视口上方，边从首行提交的
    /// 上边界裁入（不画进 working tree 行）。
    pub from_row: i32,
    /// 子节点所在 lane（水平段从这里出发；边从视口上方进入时不使用）。
    pub from_lane: u16,
    /// 竖向承载这条边的 lane（水平段在这里转弯向下）。
    pub carry_lane: u16,
    /// 父提交所在图片行；父不在图里或位于视口下方时为 `None` 或 `>= rows`。
    pub to_row: Option<i32>,
    /// 父节点所在 lane（边在父行横向合流进该 lane 的节点）。
    pub end_lane: Option<u16>,
    /// 整条边的颜色（承载 lane 的颜色）。
    pub rgb: (u8, u8, u8),
}

#[derive(Clone, Debug)]
pub struct GraphImageNode {
    pub row: i32,
    pub lane: u16,
    pub rgb: (u8, u8, u8),
}

#[derive(Clone, Debug)]
pub struct GraphImageRequest {
    /// 图片左上角在屏幕上的字符格子坐标。
    pub x: u16,
    pub y: u16,
    /// 图片占用的字符列数、行数（像素尺寸 = 列数×cell_w、行数×cell_h）。
    pub cols: u16,
    pub rows: u16,
    pub nodes: Vec<GraphImageNode>,
    pub edges: Vec<GraphImageEdge>,
    /// 图片每一行在最终帧中的背景色（post-draw flush 按 `drawn` 填入；
    /// iTerm2 / Sixel 不透明图需要用它合成，Kitty 透明图不用）。
    pub bg_rows: Vec<(u8, u8, u8)>,
}

#[derive(Default)]
struct FrameState {
    picture_mode: bool,
    requests: Vec<GraphImageRequest>,
}

thread_local! {
    static FRAME: RefCell<FrameState> = RefCell::new(FrameState::default());
}

/// 每帧开始由 App 调用：设置本帧是否绘制图片并清空上一帧的请求。
pub fn begin_frame(picture_mode: bool) {
    FRAME.with(|frame| {
        let mut frame = frame.borrow_mut();
        frame.picture_mode = picture_mode;
        frame.requests.clear();
    });
}

/// 当前帧是否处于图形模式（由 [`begin_frame`] 设置）。
pub fn picture_mode() -> bool {
    FRAME.with(|frame| frame.borrow().picture_mode)
}

pub fn push_request(request: GraphImageRequest) {
    FRAME.with(|frame| frame.borrow_mut().requests.push(request));
}

/// post-draw flush 取走本帧的图片请求。
pub fn take_requests() -> Vec<GraphImageRequest> {
    FRAME.with(|frame| std::mem::take(&mut frame.borrow_mut().requests))
}

/// 图片模式下 rail 区的占位符号：不是空格，也不是 `surface::is_frame_cell`
/// 识别的线框/缝线字形，因此 `paint_surface_seams` 不会把状态栏上方的
/// `▁` 等细线画进图片占位格；`clear_rail_placeholders` 在输出 diff 前把它
/// 还原为空格。弹层覆盖占位格后该符号被替换，不会被误擦。
pub const RAIL_PLACEHOLDER: &str = "\u{FFFD}";

/// 图片模式下提交行/工作树行的文本前缀：`image_cols` 个 rail 占位符号
/// 再加图片右侧留出的 1 列空隙。
pub fn rail_prefix(image_cols: u16) -> String {
    format!("{}{}", RAIL_PLACEHOLDER.repeat(usize::from(image_cols)), " ")
}

/// 把 `cell_w` × `cell_h` 的像素尺寸换算成 1x 像素中心（n + 0.5），让
/// 2px 线芯落在完整像素上，不出现半透明线芯或合成后变暗。
fn center(v: f32) -> f32 {
    v.floor() + 0.5
}

fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
    )
}

/// 把 rail 图请求光栅化成 RGBA。`opaque` 为真时按 `bg_rows` 画不透明
/// 背景（iTerm2 / Sixel 等 cell-buffer 图片协议）；为假时保留透明背景（Kitty 图层）。
pub fn render_rgba(
    req: &GraphImageRequest,
    cell_w: u32,
    cell_h: u32,
    opaque: bool,
) -> Option<Vec<u8>> {
    if req.cols == 0 || req.rows == 0 || cell_w == 0 || cell_h == 0 {
        return None;
    }
    let w_px = u32::from(req.cols).checked_mul(cell_w)?;
    let h_px = u32::from(req.rows).checked_mul(cell_h)?;
    let area_1x = u64::from(w_px) * u64::from(h_px);
    if w_px > 8192 || h_px > 8192 || area_1x > 16_000_000 {
        return None;
    }
    // 超采样画布总像素预算：小侧栏图保留 4x，大面板（编辑器里的 COMMITS）
    // 自动降到 2x/1x。否则一个全宽编辑器 COMMITS 图在 4x 下要重光栅化
    // 数百万像素，每次点击/滚动都卡住。
    const SS_PIXEL_BUDGET: u64 = 800_000;
    let ss: u32 = [4u32, 2, 1]
        .into_iter()
        .find(|&s| {
            area_1x.saturating_mul(u64::from(s) * u64::from(s)) <= SS_PIXEL_BUDGET
        })
        .unwrap_or(1);

    let lanes_n = (usize::from(req.cols).saturating_sub(1) / 2).max(1);
    let margin = (cell_w as f32 * 1.2).min(w_px as f32 / 2.0);
    let step = if lanes_n > 1 {
        (w_px as f32 - 2.0 * margin) / (lanes_n as f32 - 1.0)
    } else {
        0.0
    };
    let lane_x = |lane: usize| -> f32 {
        if lanes_n == 1 {
            if lane == 0 {
                center(w_px as f32 / 2.0)
            } else {
                w_px as f32 + 40.0 + lane as f32 * 10.0
            }
        } else {
            center(margin + step * lane as f32)
        }
    };

    // 节点不要太大：连续提交的节点之间要留出足够长的线段，否则线会被
    // 节点吞掉，看起来像互不相连的散点。
    let node_r = (cell_w as f32 * 0.50)
        .min(cell_h as f32 * 0.20)
        .max(2.5);
    let line_w = (cell_h as f32 * 0.125).max(2.0);
    let corner_default = (cell_h as f32 * 0.30).max(2.0);
    let row_center = |row: i32| -> f32 {
        center(row as f32 * cell_h as f32 + cell_h as f32 / 2.0)
    };
    // 图片行 0 是固定的 working tree，提交行从图片行 1 开始；进入边只能
    // 从首行提交的上边界裁入，不能穿过 working tree 行。
    const FIRST_COMMIT_ROW: i32 = 1;
    let first_commit_top = cell_h as f32;
    let last_row = i32::from(req.rows) - 1;
    let h_px_f = h_px as f32;

    // 直接画到 tiny-skia pixmap，不再拼 SVG 字符串再经 usvg 解析/建树：
    // 大面板 COMMITS 图（几十到上百条边）在 debug 构建里光是解析 SVG
    // 就要几十毫秒，滚动/点击时每次重发都卡。
    let ss_w = w_px.checked_mul(ss)?;
    let ss_h = h_px.checked_mul(ss)?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(ss_w, ss_h)?;
    let transform = resvg::tiny_skia::Transform::from_scale(ss as f32, ss as f32);
    if opaque {
        let fallback = req.bg_rows.first().copied().unwrap_or((0, 0, 0));
        let rows = usize::from(req.rows);
        // 把连续同背景色行合并成一块填充；普通状态整张图只有一次
        // fill_rect，不再每行都启动一次渲染管线。
        let mut row = 0usize;
        while row < rows {
            let bg = req.bg_rows.get(row).copied().unwrap_or(fallback);
            let mut end = row + 1;
            while end < rows && req.bg_rows.get(end).copied().unwrap_or(fallback) == bg {
                end += 1;
            }
            if let Some(rect) = resvg::tiny_skia::Rect::from_xywh(
                0.0,
                row as f32 * cell_h as f32,
                w_px as f32,
                (end - row) as f32 * cell_h as f32,
            ) {
                pixmap
                    .as_mut()
                    .fill_rect(rect, &rail_paint(bg, false), transform, None);
            }
            row = end;
        }
    }
    let stroke = resvg::tiny_skia::Stroke {
        width: line_w,
        line_cap: resvg::tiny_skia::LineCap::Butt,
        line_join: resvg::tiny_skia::LineJoin::Round,
        ..resvg::tiny_skia::Stroke::default()
    };

    // debug 构建里每次 fill/stroke 调用的固定开销都很明显：按颜色合并路径，
    // 边每种颜色只 stroke 一次，节点每层每种颜色只 fill 一次。
    let mut node_borders: Vec<((u8, u8, u8), resvg::tiny_skia::PathBuilder)> = Vec::new();
    let mut node_mains: Vec<((u8, u8, u8), resvg::tiny_skia::PathBuilder)> = Vec::new();
    let mut node_highlights: Vec<((u8, u8, u8), resvg::tiny_skia::PathBuilder)> = Vec::new();

    // 边（下层的竖线、水平段、圆角与合流弯角）。1x 大图（编辑器 COMMITS
    // 等）直接用轻量像素绘制：边都是水平/垂直线段加很短的二次贝塞尔圆角，
    // tiny-skia 通用路径描边在 debug 构建下要几十毫秒，手绘只要 1–2ms。
    if ss == 1 {
        let radius = line_w * 0.5 + 0.25;
        let mut canvas = PxCanvas {
            data: pixmap.data_mut(),
            w: w_px as i32,
            h: h_px as i32,
        };
        for edge in &req.edges {
            if let Some(geom) = edge_geom(
                edge,
                &lane_x,
                FIRST_COMMIT_ROW,
                last_row,
                cell_h as f32,
                first_commit_top,
                h_px_f,
                corner_default,
            ) {
                draw_edge_px(&mut canvas, edge.rgb, &geom, radius);
            }
        }
    } else {
        let mut edge_paths: Vec<((u8, u8, u8), resvg::tiny_skia::PathBuilder)> = Vec::new();
        for edge in &req.edges {
            let Some(geom) = edge_geom(
                edge,
                &lane_x,
                FIRST_COMMIT_ROW,
                last_row,
                cell_h as f32,
                first_commit_top,
                h_px_f,
                corner_default,
            ) else {
                continue;
            };
            let pb = path_builder_for(&mut edge_paths, edge.rgb);
            if geom.top_visible {
                if geom.c_top > 0.0 {
                    let dir = if geom.x_carry > geom.x_from { 1.0 } else { -1.0 };
                    pb.move_to(geom.x_from, geom.y_from);
                    pb.line_to(geom.x_carry - dir * geom.c_top, geom.y_from);
                    pb.quad_to(
                        geom.x_carry,
                        geom.y_from,
                        geom.x_carry,
                        geom.y_from + geom.c_top,
                    );
                } else {
                    pb.move_to(geom.x_carry, geom.y_from);
                }
            } else {
                pb.move_to(geom.x_carry, geom.y_from);
            }
            if geom.parent_visible {
                if geom.c_bot > 0.0 {
                    pb.line_to(geom.x_carry, geom.y_to - geom.c_bot);
                    pb.quad_to(geom.x_carry, geom.y_to, geom.x_end, geom.y_to);
                } else {
                    pb.line_to(geom.x_carry, geom.y_to);
                }
            } else {
                pb.line_to(geom.x_carry, geom.y_to);
            }
        }
        // 端点用平头：从首行提交上边界裁入的线不能因圆帽越过到
        // working tree 行；其它端点都在节点中心，同样不需要圆帽。
        for (rgb, pb) in edge_paths {
            if let Some(path) = pb.finish() {
                pixmap.as_mut().stroke_path(
                    &path,
                    &rail_paint(rgb, true),
                    &stroke,
                    transform,
                    None,
                );
            }
        }
    }
    // 节点（上层，覆盖边端）；带暗色外沿与轻微高光，和设计图一致。
    let node_edge = (cell_w as f32 * 0.06).max(0.5);
    for node in &req.nodes {
        if node.row < 0 || node.row > last_row {
            continue;
        }
        let x = lane_x(usize::from(node.lane));
        let y = row_center(node.row);
        let dark = mix(node.rgb, (0, 0, 0), 0.30);
        let light = mix(node.rgb, (255, 255, 255), 0.50);
        path_builder_for(&mut node_borders, dark).push_circle(x, y, node_r + node_edge);
        path_builder_for(&mut node_mains, node.rgb).push_circle(x, y, node_r);
        path_builder_for(&mut node_highlights, light).push_circle(
            x - node_r * 0.38,
            y - node_r * 0.38,
            node_r * 0.26,
        );
    }
    for groups in [node_borders, node_mains, node_highlights] {
        for (rgb, pb) in groups {
            if let Some(path) = pb.finish() {
                pixmap.as_mut().fill_path(
                    &path,
                    &rail_paint(rgb, true),
                    resvg::tiny_skia::FillRule::Winding,
                    transform,
                    None,
                );
            }
        }
    }

    // 1x 不透明图（背景已覆盖整幅）像素 alpha 全是 255，直接取 pixmap
    // 字节；透明前景（Kitty）仍要还原非预乘 alpha。
    if ss == 1 && opaque {
        let w = usize::try_from(w_px).ok()?;
        let h = usize::try_from(h_px).ok()?;
        let len = w.checked_mul(h)?.checked_mul(4)?;
        return Some(pixmap.data().get(..len)?.to_vec());
    }
    // 超采样画布盒式降采样成 1x 直通 RGBA。
    Some(downsample_box(pixmap.data(), ss_w, ss_h, ss)?)
}

/// 生成实色 tiny-skia 画笔（提交图的边、节点与行背景都是纯色）。
fn rail_paint(rgb: (u8, u8, u8), anti_alias: bool) -> resvg::tiny_skia::Paint<'static> {
    resvg::tiny_skia::Paint {
        shader: resvg::tiny_skia::Shader::SolidColor(resvg::tiny_skia::Color::from_rgba8(
            rgb.0, rgb.1, rgb.2, 255,
        )),
        anti_alias,
        ..resvg::tiny_skia::Paint::default()
    }
}

/// 按颜色取（或新建）一个 PathBuilder，用于把同色路径合并成一次绘制。
fn path_builder_for<'a>(
    groups: &'a mut Vec<((u8, u8, u8), resvg::tiny_skia::PathBuilder)>,
    rgb: (u8, u8, u8),
) -> &'a mut resvg::tiny_skia::PathBuilder {
    if let Some(i) = groups.iter().position(|(c, _)| *c == rgb) {
        return &mut groups[i].1;
    }
    groups.push((rgb, resvg::tiny_skia::PathBuilder::new()));
    &mut groups.last_mut().expect("just pushed").1
}

/// 一条边在图片内的几何（1x 像素坐标）。
struct EdgeGeom {
    x_from: f32,
    x_carry: f32,
    x_end: f32,
    y_from: f32,
    y_to: f32,
    c_top: f32,
    c_bot: f32,
    top_visible: bool,
    parent_visible: bool,
}

/// 计算一条边的绘制几何；不可见（在视口外）时返回 None。
fn edge_geom<F: Fn(usize) -> f32>(
    edge: &GraphImageEdge,
    lane_x: &F,
    first_commit_row: i32,
    last_row: i32,
    cell_h: f32,
    first_commit_top: f32,
    h_px_f: f32,
    corner_default: f32,
) -> Option<EdgeGeom> {
    if edge.from_row > last_row {
        return None;
    }
    if let Some(to) = edge.to_row {
        if to < first_commit_row {
            return None;
        }
    }
    let top_visible = edge.from_row >= first_commit_row;
    let x_from = lane_x(usize::from(edge.from_lane));
    let x_carry = lane_x(usize::from(edge.carry_lane));
    let end_lane = edge.end_lane.unwrap_or(edge.carry_lane);
    let x_end = lane_x(usize::from(end_lane));
    let parent_visible = matches!(edge.to_row, Some(to) if to <= last_row);
    let row_center = |row: i32| center(row as f32 * cell_h + cell_h / 2.0);
    let y_from = if top_visible {
        row_center(edge.from_row)
    } else {
        first_commit_top
    };
    let y_to = if let Some(to) = edge.to_row {
        if to <= last_row {
            row_center(to)
        } else {
            h_px_f
        }
    } else {
        h_px_f
    };
    let vspace = (y_to - y_from).max(0.0);
    let dx_top = (x_carry - x_from).abs();
    let dx_bot = (x_end - x_carry).abs();
    let mut c_top = if top_visible && dx_top > 0.75 {
        corner_default.min(dx_top * 0.9)
    } else {
        0.0
    };
    let mut c_bot = if parent_visible && dx_bot > 0.75 {
        corner_default.min(dx_bot * 0.9)
    } else {
        0.0
    };
    if c_top + c_bot > vspace * 0.9 && c_top + c_bot > 0.0 {
        let scale = vspace * 0.9 / (c_top + c_bot);
        c_top *= scale;
        c_bot *= scale;
    }
    Some(EdgeGeom {
        x_from,
        x_carry,
        x_end,
        y_from,
        y_to,
        c_top,
        c_bot,
        top_visible,
        parent_visible,
    })
}

/// 1x 直通像素画布：直接覆盖写入不透明像素（alpha=255），不做 alpha 混合。
/// 只用于 ss == 1 的边绘制；背景已经填充或保持透明，节点仍由 tiny-skia
/// 在其上叠加。
struct PxCanvas<'a> {
    data: &'a mut [u8],
    w: i32,
    h: i32,
}

impl PxCanvas<'_> {
    #[inline]
    fn set_px(&mut self, x: i32, y: i32, rgb: (u8, u8, u8)) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        self.data[i] = rgb.0;
        self.data[i + 1] = rgb.1;
        self.data[i + 2] = rgb.2;
        self.data[i + 3] = 255;
    }

    #[inline]
    fn fill_span(&mut self, y: i32, x0: i32, x1: i32, rgb: (u8, u8, u8)) {
        if y < 0 || y >= self.h {
            return;
        }
        let x0 = x0.max(0);
        let x1 = x1.min(self.w);
        if x0 >= x1 {
            return;
        }
        let row = y as usize * self.w as usize;
        for x in x0..x1 {
            let i = (row + x as usize) * 4;
            self.data[i] = rgb.0;
            self.data[i + 1] = rgb.1;
            self.data[i + 2] = rgb.2;
            self.data[i + 3] = 255;
        }
    }

    fn hline(&mut self, y: f32, x0: f32, x1: f32, radius: f32, rgb: (u8, u8, u8)) {
        let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let py0 = (y - radius + 0.5).floor() as i32;
        let py1 = (y + radius - 0.5).ceil() as i32;
        let px0 = (a - radius + 0.5).floor() as i32;
        let px1 = (b + radius - 0.5).ceil() as i32;
        for py in py0..py1 {
            self.fill_span(py, px0, px1, rgb);
        }
    }

    fn vline(&mut self, x: f32, y0: f32, y1: f32, radius: f32, rgb: (u8, u8, u8)) {
        let (a, b) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        let px0 = (x - radius + 0.5).floor() as i32;
        let px1 = (x + radius - 0.5).ceil() as i32;
        let py0 = ((a - radius + 0.5).floor() as i32).max(0);
        let py1 = ((b + radius - 0.5).ceil() as i32).min(self.h);
        for py in py0..py1 {
            self.fill_span(py, px0, px1, rgb);
        }
    }

    fn disc(&mut self, cx: f32, cy: f32, radius: f32, rgb: (u8, u8, u8)) {
        let x0 = (cx - radius).floor() as i32;
        let x1 = (cx + radius).ceil() as i32;
        let y0 = (cy - radius).floor() as i32;
        let y1 = (cy + radius).ceil() as i32;
        let r2 = radius * radius;
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - cy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - cx;
                if dx * dx + dy * dy <= r2 {
                    self.set_px(px, py, rgb);
                }
            }
        }
    }
}

/// 按几何手绘一条边：水平段/竖线用矩形填充，圆角用二次贝塞尔采样圆盘。
fn draw_edge_px(canvas: &mut PxCanvas<'_>, rgb: (u8, u8, u8), geom: &EdgeGeom, radius: f32) {
    if geom.top_visible && geom.c_top > 0.0 {
        let dir = if geom.x_carry > geom.x_from { 1.0 } else { -1.0 };
        let corner_start = geom.x_carry - dir * geom.c_top;
        canvas.hline(geom.y_from, geom.x_from, corner_start, radius, rgb);
        quad_px(
            canvas,
            (corner_start, geom.y_from),
            (geom.x_carry, geom.y_from),
            (geom.x_carry, geom.y_from + geom.c_top),
            radius,
            rgb,
        );
    }
    let v_start = if geom.top_visible {
        geom.y_from + geom.c_top
    } else {
        geom.y_from
    };
    let v_end = if geom.parent_visible {
        geom.y_to - geom.c_bot
    } else {
        geom.y_to
    };
    canvas.vline(geom.x_carry, v_start, v_end, radius, rgb);
    if geom.parent_visible && geom.c_bot > 0.0 {
        quad_px(
            canvas,
            (geom.x_carry, geom.y_to - geom.c_bot),
            (geom.x_carry, geom.y_to),
            (geom.x_end, geom.y_to),
            radius,
            rgb,
        );
    }
}

/// 沿二次贝塞尔曲线按约 0.5px 步距画圆盘，用来画很短的圆角/合流弯角。
fn quad_px(
    canvas: &mut PxCanvas<'_>,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    radius: f32,
    rgb: (u8, u8, u8),
) {
    let dx = (p2.0 - p0.0).abs().max((p1.0 - p0.0).abs());
    let dy = (p2.1 - p0.1).abs().max((p1.1 - p0.1).abs());
    let span = dx.max(dy);
    let steps = ((span * 2.0).ceil() as i32).clamp(4, 4096);
    let mut i = 0;
    while i <= steps {
        let t = i as f32 / steps as f32;
        let mt = 1.0 - t;
        let x = mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0;
        let y = mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1;
        canvas.disc(x, y, radius, rgb);
        i += 1;
    }
}

/// 把 RGBA 字节编码成 PNG（供 Kitty/iTerm2 内联图片路径使用）。
pub fn encode_png_rgba(rgba: Vec<u8>, w_px: u32, h_px: u32) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(w_px, h_px, rgba)?;
    crate::icon_render::encode_png(img)
}

/// 把 rail 图请求光栅化成 PNG。`opaque` 为真时按 `bg_rows` 画不透明
/// 背景（iTerm2 等 cell-buffer 图片协议）；为假时保留透明背景（Kitty 图层）。
pub fn render_png(
    req: &GraphImageRequest,
    cell_w: u32,
    cell_h: u32,
    opaque: bool,
) -> Option<Vec<u8>> {
    let w_px = u32::from(req.cols).checked_mul(cell_w)?;
    let h_px = u32::from(req.rows).checked_mul(cell_h)?;
    let rgba = render_rgba(req, cell_w, cell_h, opaque)?;
    encode_png_rgba(rgba, w_px, h_px)
}

/// 把超采样画布按 `factor`×`factor` 块盒式降采样成 1x 直通 RGBA
/// （tiny-skia 输出预乘 alpha，这里还原为 PNG 需要的非预乘字节）。
fn downsample_box(src: &[u8], sw: u32, sh: u32, factor: u32) -> Option<Vec<u8>> {
    let sample = factor as usize;
    let (sw, sh) = (sw as usize, sh as usize);
    if sample == 0 || sw % sample != 0 || sh % sample != 0 {
        return None;
    }
    let w = sw / sample;
    let h = sh / sample;
    if src.len() < sw * sh * 4 {
        return None;
    }
    if factor == 1 {
        // 1x 透明前景快速路径：只还原预乘 alpha，不做无意义的盒式求和。
        let mut out = vec![0u8; w * h * 4];
        for (i, px) in src[..w * h * 4].chunks_exact(4).enumerate() {
            if px[3] == 0 {
                continue;
            }
            let o = i * 4;
            out[o + 3] = px[3];
            if px[3] == 255 {
                out[o..o + 3].copy_from_slice(&px[..3]);
            } else {
                let a = u32::from(px[3]);
                for c in 0..3 {
                    out[o + c] =
                        ((u32::from(px[c]) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        return Some(out);
    }
    let mut out = vec![0u8; w * h * 4];
    let n = (sample * sample) as u32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for dy in 0..sample {
                let row = ((y * sample + dy) * sw + x * sample) * 4;
                for dx in 0..sample {
                    let i = row + dx * 4;
                    sum[0] += u32::from(src[i]);
                    sum[1] += u32::from(src[i + 1]);
                    sum[2] += u32::from(src[i + 2]);
                    sum[3] += u32::from(src[i + 3]);
                }
            }
            let a = (sum[3] / n) as u8;
            let o = (y * w + x) * 4;
            out[o + 3] = a;
            if a > 0 {
                for c in 0..3 {
                    out[o + c] = ((sum[c] / n) * 255 / u32::from(a)).min(255) as u8;
                }
            }
        }
    }
    Some(out)
}

/// 在所有面板绘制完成后、ratatui 输出 diff 之前，把请求区域内仍是
/// [`RAIL_PLACEHOLDER`] 的 rail 占位格还原为空格。占位符本身不会被
/// `paint_surface_seams` 当作 frame cell 覆盖；若请求区域被弹层/提示框
/// 盖住，占位符已被替换成弹层内容，这里不会误擦弹层的边框或文字。
pub fn clear_rail_placeholders(buf: &mut Buffer) {
    FRAME.with(|frame| {
        let frame = frame.borrow();
        for req in &frame.requests {
            for row in 0..req.rows {
                let y = req.y + row;
                for col in 0..req.cols {
                    let x = req.x + col;
                    let Some(cell) = buf.cell_mut((x, y)) else {
                        continue;
                    };
                    if cell.symbol() == RAIL_PLACEHOLDER {
                        cell.set_symbol(" ");
                    }
                }
            }
        }
    });
}
