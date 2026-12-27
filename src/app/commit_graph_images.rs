//! COMMITS 提交图 rail 区内联图片的 post-draw flush。
//!
//! 图形由 [`crate::commit_graph_image`] 在每帧渲染时收集成请求；本模块在
//! ratatui 的 diff 之后：
//!
//! * 按当前协议生成 PNG（Kitty 透明图层 / iTerm2、Sixel 不透明 cell 图）；
//! * 用稳定 Kitty id 重发变化的槽位；消失或被弹层遮挡的槽位删除图片，
//!   iTerm2 路径重写旧图片覆盖的空白单元格把缓存图驱逐掉；
//! * 不进图形模式时清空旧槽位，由 widget 保留的字符图自然接管。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Write;

use super::App;
use crate::commit_graph_image::{self, GraphImageRequest};
use crate::iterm2_inline::{self as ki, InlineImageProtocol};

#[derive(Clone, Copy, Debug)]
struct SentGraphImage {
    x: u16,
    y: u16,
    cols: u16,
    rows: u16,
    sig: u64,
}

/// 每个绘制区域（侧栏、编辑器只读/活动分栏）一个槽位。
#[derive(Default)]
pub(super) struct CommitGraphImageState {
    sent: Vec<Option<SentGraphImage>>,
}

impl CommitGraphImageState {
    pub(super) fn forget_sent(&mut self) {
        self.sent.clear();
    }
}

impl App {
    /// 提交图是否走内联图片图形渲染（与现有 icon 方案同一协议 gate，
    /// 但不需要图标图集）：Kitty / iTerm2 / Sixel 且已知 cell 像素尺寸。
    pub(super) fn commit_graph_picture_mode(&self) -> bool {
        matches!(
            self.inline_protocol,
            InlineImageProtocol::Kitty
                | InlineImageProtocol::ITerm2
                | InlineImageProtocol::Sixel
        ) && self.cell_pixel.is_some()
    }

    /// 把本帧请求的 rail 图发到终端，并清理消失/被遮挡的旧图。
    pub(super) fn flush_commit_graph_images_to(
        &mut self,
        drawn: &ratatui::buffer::Buffer,
        out: &mut impl Write,
    ) {
        let mut requests = commit_graph_image::take_requests();
        let active = self.commit_graph_picture_mode();
        let protocol = self.inline_protocol;
        let cell = self.cell_pixel;
        let tmux = ki::detect_tmux();
        let cursor_on = self.cursor_should_be_visible();

        let old_sent = std::mem::take(&mut self.commit_graph_images.sent);
        let max_slots = old_sent.len().max(requests.len());
        let mut new_sent: Vec<Option<SentGraphImage>> = Vec::with_capacity(max_slots);
        let mut deletes: Vec<String> = Vec::new();
        let mut rewrites: Vec<(u16, u16)> = Vec::new();
        let mut sends: Vec<(u16, u16, String)> = Vec::new();

        for idx in 0..max_slots {
            let old = old_sent.get(idx).copied().flatten();
            let Some(req) = (if active && idx < ki::KITTY_ID_COMMIT_GRAPH_MAX as usize {
                requests.get_mut(idx)
            } else {
                None
            }) else {
                if let Some(old) = old {
                    cleanup_sent_slot(
                        protocol,
                        idx,
                        old,
                        drawn,
                        &mut deletes,
                        &mut rewrites,
                    );
                }
                new_sent.push(None);
                continue;
            };

            // 请求可见时返回每行最终显示背景色；行内背景不统一或 rail 区
            // 被弹层/内容覆盖时视为不可见。背景在这里从最终帧读取，
            // 兼容颜色深度量化后的终端，也让 iTerm2 合成色与屏幕一致。
            let Some(bgs) = self.visible_row_bgs(drawn, req) else {
                if let Some(old) = old {
                    cleanup_sent_slot(
                        protocol,
                        idx,
                        old,
                        drawn,
                        &mut deletes,
                        &mut rewrites,
                    );
                }
                new_sent.push(None);
                continue;
            };
            req.bg_rows = bgs;

            let Some((cell_w, cell_h)) = cell else {
                if let Some(old) = old {
                    cleanup_sent_slot(
                        protocol,
                        idx,
                        old,
                        drawn,
                        &mut deletes,
                        &mut rewrites,
                    );
                }
                new_sent.push(None);
                continue;
            };
            let req: &GraphImageRequest = req;

            // iTerm2 与 Sixel 都把图片画进 cell buffer，需要自带每行不透明
            // 背景并重写旧区域驱逐缓存；Kitty 走独立图层，透明图即可。
            // 只有 iTerm2 的缓存需要邻域 cell 指纹做 keepalive；Sixel 直接
            // 按像素重绘，把邻域变化算进去只会让鼠标移动等无关重绘频繁触发
            // 整图重编码。
            let opaque = is_cell_buffer_protocol(protocol);
            let halo = protocol == InlineImageProtocol::ITerm2;
            let sig = graph_signature(req, cell_w, cell_h, opaque, halo, drawn);
            if let Some(old) = old {
                if old.x == req.x
                    && old.y == req.y
                    && old.cols == req.cols
                    && old.rows == req.rows
                    && old.sig == sig
                {
                    new_sent.push(Some(old));
                    continue;
                }
                // iTerm2/Sixel 图片占据 cell：旧区域里新图不覆盖的空白格要先
                // 重写成空格，否则旧像素会留在那里。
                if is_cell_buffer_protocol(protocol) {
                    collect_rewrite_region(
                        drawn,
                        old.x,
                        old.y,
                        old.cols,
                        old.rows,
                        Some((req.x, req.y, req.cols, req.rows)),
                        &mut rewrites,
                    );
                }
            }

            let built = if protocol == InlineImageProtocol::Sixel {
                // Sixel 是固定像素图：直接拿 RGBA 编码，省掉一次 PNG 编码
                // 和随后的 PNG 解码（每次重发都在鼠标点击/滚动路径上）。
                commit_graph_image::render_rgba(req, cell_w, cell_h, true).and_then(|rgba| {
                    let w = u32::from(req.cols).checked_mul(cell_w)?;
                    let h = u32::from(req.rows).checked_mul(cell_h)?;
                    let raw = ki::encode_sixel_rgba(&rgba, w, h);
                    (!raw.is_empty()).then_some(raw)
                })
            } else {
                commit_graph_image::render_png(req, cell_w, cell_h, opaque).and_then(|png| {
                    ki::build_inline_image(
                        protocol,
                        &png,
                        req.cols,
                        req.rows,
                        false,
                        ki::KITTY_ID_COMMIT_GRAPH_BASE + idx as u32,
                    )
                })
            }
            .map(|raw| ki::maybe_tmux_wrap(protocol, tmux, raw));

            match built {
                Some(payload) => {
                    sends.push((req.x, req.y, payload));
                    new_sent.push(Some(SentGraphImage {
                        x: req.x,
                        y: req.y,
                        cols: req.cols,
                        rows: req.rows,
                        sig,
                    }));
                }
                None => {
                    // 生成失败不应留下旧图；清掉这个槽位，rail 区保持占位空格。
                    if let Some(old) = old {
                        cleanup_sent_slot(
                            protocol,
                            idx,
                            old,
                            drawn,
                            &mut deletes,
                            &mut rewrites,
                        );
                    }
                    new_sent.push(None);
                }
            }
        }

        for delete in deletes {
            let _ = out.write_all(delete.as_bytes());
        }

        if !rewrites.is_empty() {
            rewrites.sort_unstable();
            rewrites.dedup();
            let _ = write!(out, "\x1b[?25l\x1b[s");
            for (x, y) in rewrites {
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

        if !sends.is_empty() {
            crate::app::inline_images::write_inline_images(
                out,
                sends.iter().map(|(x, y, p)| (*x, *y, p.as_bytes())),
                cursor_on,
            );
        }

        while matches!(new_sent.last(), Some(None)) {
            new_sent.pop();
        }
        self.commit_graph_images.sent = new_sent;
    }

    /// 请求区域仍在最终帧的 buffer 中保持“空白占位 + 统一的每行背景”时，
    /// 返回每行的显示背景色（供 iTerm2 合成与签名）；弹层/提示框覆盖或终端
    /// 尺寸不满足时返回 `None`，对应旧图会被清理。
    fn visible_row_bgs(
        &self,
        drawn: &ratatui::buffer::Buffer,
        req: &GraphImageRequest,
    ) -> Option<Vec<(u8, u8, u8)>> {
        if req.cols == 0
            || req.rows == 0
            || !self.overlay_fits_on_screen(req.x, req.y, req.cols, req.rows)
        {
            return None;
        }
        let area = drawn.area();
        if u32::from(req.x) + u32::from(req.cols) > u32::from(area.right())
            || u32::from(req.y) + u32::from(req.rows) > u32::from(area.bottom())
        {
            return None;
        }
        let mut bgs = Vec::with_capacity(usize::from(req.rows));
        for row in 0..req.rows {
            let y = req.y + row;
            let first = drawn.cell((req.x, y))?;
            let bg = self.theme.background_rgb(first.bg);
            for col in 0..req.cols {
                let cell = drawn.cell((req.x + col, y))?;
                if cell.symbol() != " " || self.theme.background_rgb(cell.bg) != bg {
                    return None;
                }
            }
            bgs.push(bg);
        }
        Some(bgs)
    }
}

/// iTerm2 与 Sixel 把图片画进 cell buffer；Kitty 是独立图层。
fn is_cell_buffer_protocol(protocol: InlineImageProtocol) -> bool {
    matches!(
        protocol,
        InlineImageProtocol::ITerm2 | InlineImageProtocol::Sixel
    )
}

/// 旧槽位消失/移动/被遮挡时清理它：Kitty 删除放置，iTerm2/Sixel 重写旧
/// 区域中仍是空白的 cell 以驱逐终端缓存的图片。
fn cleanup_sent_slot(
    protocol: InlineImageProtocol,
    idx: usize,
    old: SentGraphImage,
    drawn: &ratatui::buffer::Buffer,
    deletes: &mut Vec<String>,
    rewrites: &mut Vec<(u16, u16)>,
) {
    match protocol {
        InlineImageProtocol::Kitty => {
            let raw = ki::delete_kitty_image(ki::KITTY_ID_COMMIT_GRAPH_BASE + idx as u32);
            deletes.push(ki::maybe_tmux_wrap(protocol, ki::detect_tmux(), raw));
        }
        InlineImageProtocol::ITerm2 | InlineImageProtocol::Sixel => {
            collect_rewrite_region(drawn, old.x, old.y, old.cols, old.rows, None, rewrites);
        }
        InlineImageProtocol::None => {}
    }
}

/// 把仍为空白（symbol 为空格）且不在 `skip` 矩形内的 cell 收集为待重写坐标。
fn collect_rewrite_region(
    drawn: &ratatui::buffer::Buffer,
    x: u16,
    y: u16,
    cols: u16,
    rows: u16,
    skip: Option<(u16, u16, u16, u16)>,
    rewrites: &mut Vec<(u16, u16)>,
) {
    if cols == 0 || rows == 0 {
        return;
    }
    for row in 0..rows {
        let cy = y.saturating_add(row);
        for col in 0..cols {
            let cx = x.saturating_add(col);
            if let Some((sx, sy, sw, sh)) = skip {
                if cx >= sx
                    && cx < sx.saturating_add(sw)
                    && cy >= sy
                    && cy < sy.saturating_add(sh)
                {
                    continue;
                }
            }
            let Some(cell) = drawn.cell((cx, cy)) else {
                continue;
            };
            if cell.symbol() == " " {
                rewrites.push((cx, cy));
            }
        }
    }
}

/// 图形请求的签名：图形数据、屏幕位置、cell 像素尺寸变化时重发；iTerm2
/// 非透明图还要把每行背景色和周边一格 cell 指纹算进去（选中/hover/比较
/// 行背景变化要重绘，相邻文字的 SGR 流量也可能让 iTerm2 丢弃缓存图）。
fn graph_signature(
    req: &GraphImageRequest,
    cell_w: u32,
    cell_h: u32,
    opaque: bool,
    halo: bool,
    drawn: &ratatui::buffer::Buffer,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    0xC0FF_EE_u32.hash(&mut hasher);
    cell_w.hash(&mut hasher);
    cell_h.hash(&mut hasher);
    opaque.hash(&mut hasher);
    req.x.hash(&mut hasher);
    req.y.hash(&mut hasher);
    req.cols.hash(&mut hasher);
    req.rows.hash(&mut hasher);
    for node in &req.nodes {
        node.row.hash(&mut hasher);
        node.lane.hash(&mut hasher);
        node.rgb.hash(&mut hasher);
    }
    for edge in &req.edges {
        edge.from_row.hash(&mut hasher);
        edge.from_lane.hash(&mut hasher);
        edge.carry_lane.hash(&mut hasher);
        edge.to_row.hash(&mut hasher);
        edge.end_lane.hash(&mut hasher);
        edge.rgb.hash(&mut hasher);
    }
    if opaque {
        for bg in &req.bg_rows {
            bg.hash(&mut hasher);
        }
        if halo {
            crate::app::inline_images::cells_fingerprint(
                drawn,
                req.x.saturating_sub(1),
                req.y.saturating_sub(1),
                req.cols.saturating_add(2),
                req.rows.saturating_add(2),
            )
            .hash(&mut hasher);
        }
    }
    hasher.finish()
}
