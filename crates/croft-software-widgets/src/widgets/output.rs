//! The bottom panel's OUTPUT tab: a read-only, VS Code-style log viewer over
//! the in-process [`crate::output`] bus. A toolbar row carries a channel
//! dropdown (one channel per language server, plus Debug Adapter, Git, and
//! Server Provisioning), a minimum-level filter, an RPC-trace toggle (Zed's
//! RPC-messages equivalent), and a clear action; the rest of the area renders
//! the selected channel's tail, level-coloured, auto-following new lines until
//! the user scrolls up. The rows are a pure projection of the bus, refreshed
//! whenever its generation counter advances.

use crate::widgets::view_cx::ViewCx;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget},
};

use crate::output::{OutputLevel, OutputLine, ReadMark, Since};
use crate::widgets::scrollbar;

const COLOR_DIM: Color = Color::Rgb(0x60, 0x68, 0x78);
const COLOR_MSG: Color = Color::Rgb(0xCC, 0xCC, 0xCC);
const COLOR_ERROR: Color = Color::Rgb(0xf1, 0x4c, 0x4c);
const COLOR_WARNING: Color = Color::Rgb(0xcc, 0xa7, 0x00);
const COLOR_INFO: Color = Color::Rgb(0x3b, 0x9e, 0xff);

const CHEVRON_DOWN: char = '\u{eab4}'; // codicon chevron-down
const CHEVRON_UP: char = '\u{eab7}'; // codicon chevron-up

fn level_color(level: OutputLevel, theme: crate::theme::Theme) -> Color {
    match level {
        OutputLevel::Error => theme.ui(COLOR_ERROR),
        OutputLevel::Warn => theme.ui(COLOR_WARNING),
        OutputLevel::Info => theme.ui(COLOR_INFO),
        OutputLevel::Debug | OutputLevel::Trace => theme.ui(COLOR_DIM),
    }
}

pub struct OutputPanel {
    /// Channel names, mirrored from the bus (sorted) on each generation change.
    channels: Vec<String>,
    /// Index into `channels` of the selected channel.
    selected: usize,
    /// Lines of the selected channel, mirrored from the bus.
    lines: Vec<OutputLine>,
    /// The channel `lines` mirrors and how far it has read it, so a refresh
    /// copies only the lines pushed since (#2861).
    mark: Option<(String, ReadMark)>,
    /// Last bus generation we synced against, so an unchanged bus is a no-op.
    last_gen: u64,
    /// Minimum level shown; lines below it are filtered out (VS Code per-channel
    /// log level / Neovim `set_log_level`). Trace shows everything.
    min_level: OutputLevel,
    scroll: usize,
    /// Pin the viewport to the newest line until the user scrolls up.
    follow_tail: bool,
    dropdown_open: bool,
    /// First channel row visible in the open dropdown (#45): with more
    /// channels than the body is tall, the wheel (and PageUp/Down) moves
    /// this window instead of the log, so every channel stays reachable.
    /// Reset to the selection on every open; clamped at render.
    dropdown_scroll: usize,
    /// The open dropdown's scrollbar track, for click-to-jump. Empty when
    /// the list fits.
    dropdown_scrollbar: Rect,

    pub last_area: Rect,
    pub last_scrollbar: Rect,

    // Toolbar hit rects, recomputed each render.
    dropdown_rect: Rect,
    level_rect: Rect,
    rpc_rect: Rect,
    clear_rect: Rect,
    /// When the dropdown is open, the rect + channel index of each list row.
    dropdown_items: Vec<(Rect, usize)>,

    first_row_y: u16,
    visible_rows: u16,
    viewport_rows: u16,

    /// 当前日志文本选区端点（`lines` 的逻辑行索引 + 行内显示字符索引）。
    selection: Option<(OutputPoint, OutputPoint)>,
    /// 是否正按住左键拖选。
    selecting: bool,
    /// 本帧渲染的日志正文区域、正文可用宽度（不含滚动条列）以及过滤后
    /// 的行索引，供鼠标坐标映射回逻辑行。
    last_body: Rect,
    last_content_w: u16,
    last_filtered: Vec<usize>,
}

/// OUTPUT 日志选区中的一个位置：`line` 是 `lines` 的逻辑行索引，`col` 是该
/// 行正文（tab/换行展开后）的字符索引。显示列到字符的换算走 `CellMap`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct OutputPoint {
    line: usize,
    col: usize,
}

impl OutputPanel {
    pub fn new() -> Self {
        Self {
            channels: Vec::new(),
            selected: 0,
            lines: Vec::new(),
            mark: None,
            last_gen: 0,
            min_level: OutputLevel::Trace,
            scroll: 0,
            follow_tail: true,
            dropdown_open: false,
            dropdown_scroll: 0,
            dropdown_scrollbar: Rect::default(),
            last_area: Rect::default(),
            last_scrollbar: Rect::default(),
            dropdown_rect: Rect::default(),
            level_rect: Rect::default(),
            rpc_rect: Rect::default(),
            clear_rect: Rect::default(),
            dropdown_items: Vec::new(),
            first_row_y: 0,
            visible_rows: 0,
            viewport_rows: 0,
            selection: None,
            selecting: false,
            last_body: Rect::default(),
            last_content_w: 0,
            last_filtered: Vec::new(),
        }
    }

    /// Pull the latest channel set and selected channel's lines from the bus,
    /// but only when its generation advanced (one relaxed atomic load otherwise).
    /// Preserves the selected channel across list changes by name. Returns
    /// whether what the view shows changed: the selected channel's lines, the
    /// channel it shows, or the channel list while the dropdown lists it. A
    /// push to a channel the view isn't showing changes none of them, so the
    /// caller redraws only on a real update (#2861).
    pub fn sync(&mut self) -> bool {
        let cur_gen = crate::output::generation();
        if cur_gen == self.last_gen && !self.channels.is_empty() {
            return false;
        }
        self.last_gen = cur_gen;
        let prev = self.selected_name();
        let names = crate::output::channel_names();
        let list_changed = names != self.channels;
        if list_changed {
            self.channels = names;
            self.selected = prev
                .as_ref()
                .and_then(|name| self.channels.iter().position(|c| c == name))
                .unwrap_or(0);
            if self.selected >= self.channels.len() {
                self.selected = self.channels.len().saturating_sub(1);
            }
        }
        let lines_changed = self.refresh_lines();
        lines_changed || (list_changed && (self.dropdown_open || self.selected_name() != prev))
    }

    /// Bring `lines` up to the selected channel's. Only the lines pushed since
    /// the last refresh are copied; the whole channel only when it was
    /// cleared, another channel is shown, or more lines arrived than it keeps
    /// (#2861). Returns whether `lines` changed.
    fn refresh_lines(&mut self) -> bool {
        let read = self.selected_name().and_then(|name| {
            let mark = self
                .mark
                .as_ref()
                .filter(|(shown, _)| *shown == name)
                .map(|(_, mark)| *mark);
            crate::output::read_since(&name, mark).map(|read| (name, read))
        });
        let Some((name, (mark, since))) = read else {
            self.mark = None;
            let had_lines = !self.lines.is_empty();
            self.lines.clear();
            return had_lines;
        };
        self.mark = Some((name, mark));
        match since {
            Since::Appended(new) if new.is_empty() => false,
            Since::Appended(new) => {
                self.lines.extend(new);
                // The channel dropped the same lines off its front.
                let over = self.lines.len().saturating_sub(crate::output::MAX_LINES);
                if over > 0 {
                    self.lines.drain(..over);
                    self.shift_selection_after_trim(over);
                }
                true
            }
            Since::Replaced(all) => {
                self.lines = all;
                // 通道被清空或整体替换，旧行索引上的选区已经失效。
                self.clear_selection();
                true
            }
        }
    }

    pub fn selected_name(&self) -> Option<String> {
        self.channels.get(self.selected).cloned()
    }

    pub fn dropdown_open(&self) -> bool {
        self.dropdown_open
    }

    /// Select a channel by name, if present. Returns whether it was found.
    pub fn select_by_name(&mut self, name: &str) -> bool {
        if let Some(idx) = self.channels.iter().position(|c| c == name) {
            self.select(idx);
            true
        } else {
            false
        }
    }

    /// Select a channel by index, closing the dropdown and re-following the tail.
    pub fn select(&mut self, idx: usize) {
        if idx < self.channels.len() {
            self.selected = idx;
            self.dropdown_open = false;
            self.follow_tail = true;
            self.scroll = 0;
            self.clear_selection();
            self.refresh_lines();
        }
    }

    /// Lines passing the current minimum-level filter, in arrival order.
    fn filtered(&self) -> Vec<&OutputLine> {
        self.lines
            .iter()
            .filter(|l| l.level >= self.min_level)
            .collect()
    }

    fn cycle_level(&mut self) {
        self.min_level = match self.min_level {
            OutputLevel::Trace => OutputLevel::Debug,
            OutputLevel::Debug => OutputLevel::Info,
            OutputLevel::Info => OutputLevel::Warn,
            OutputLevel::Warn => OutputLevel::Error,
            OutputLevel::Error => OutputLevel::Trace,
        };
        // 过滤后可见行集合变了，旧选区可能指向被隐藏的行。
        self.clear_selection();
    }

    pub fn scroll_up(&mut self, n: usize) {
        // An open channel list owns the wheel: scrolling must move the
        // list's window, never the log underneath it (#45).
        if self.dropdown_open {
            self.dropdown_scroll = self.dropdown_scroll.saturating_sub(n);
            return;
        }
        self.scroll = self.scroll.saturating_sub(n);
        self.follow_tail = false;
    }

    pub fn scroll_down(&mut self, n: usize) {
        if self.dropdown_open {
            // Loose clamp; the render clamps exactly against the body
            // height it is given.
            self.dropdown_scroll =
                (self.dropdown_scroll + n).min(self.channels.len().saturating_sub(1));
            return;
        }
        self.scroll = (self.scroll + n).min(self.max_scroll());
        if self.scroll >= self.max_scroll() {
            self.follow_tail = true;
        }
    }

    fn max_scroll(&self) -> usize {
        self.filtered()
            .len()
            .saturating_sub(self.viewport_rows as usize)
    }

    pub fn scroll_to_bar_y(&mut self, y: u16) -> bool {
        let Some(metrics) = scrollbar::vertical_metrics(
            self.last_scrollbar,
            self.filtered().len(),
            self.viewport_rows as usize,
            self.scroll,
        ) else {
            return false;
        };
        let target = scrollbar::scroll_for_y(metrics, y);
        let moved = target != self.scroll;
        self.scroll = target;
        self.follow_tail = target >= self.max_scroll();
        moved
    }

    /// Handle a click at `(x, y)`. Returns true if it landed on the toolbar or
    /// the open dropdown (and was consumed); false if the caller should treat it
    /// as a click in the log body (e.g. to focus the pane).
    pub fn click(&mut self, x: u16, y: u16) -> bool {
        if self.dropdown_open {
            if let Some(&(_, idx)) = self
                .dropdown_items
                .iter()
                .find(|(r, _)| r.contains(Position::new(x, y)))
            {
                self.select(idx);
                return true;
            }
            // A click on the list's scrollbar track jumps the window.
            if self.dropdown_scrollbar.contains(Position::new(x, y)) {
                if let Some(metrics) = scrollbar::vertical_metrics(
                    self.dropdown_scrollbar,
                    self.channels.len(),
                    self.dropdown_scrollbar.height as usize,
                    self.dropdown_scroll,
                ) {
                    self.dropdown_scroll = scrollbar::scroll_for_y(metrics, y);
                }
                return true;
            }
            // A click anywhere else closes the dropdown without selecting.
            self.dropdown_open = false;
            return true;
        }
        if self.dropdown_rect.contains(Position::new(x, y)) {
            self.dropdown_open = !self.dropdown_open;
            if self.dropdown_open {
                // Open with the active channel in view however deep it
                // sits; the render clamps to the last full window.
                self.dropdown_scroll = self.selected;
            }
            return true;
        }
        if self.clear_rect.contains(Position::new(x, y)) {
            if let Some(c) = self.selected_name() {
                crate::output::clear(&c);
            }
            self.clear_selection();
            return true;
        }
        if self.level_rect.contains(Position::new(x, y)) {
            self.cycle_level();
            return true;
        }
        if self.rpc_rect.contains(Position::new(x, y)) {
            crate::output::set_trace_enabled(!crate::output::trace_enabled());
            return true;
        }
        false
    }

    /// 日志正文区域（工具栏下方，包含右侧滚动条列）。
    pub fn body_area(&self) -> Rect {
        self.last_body
    }

    /// 当前过滤条件下是否存在可显示、可选择的日志行。
    pub fn has_visible_lines(&self) -> bool {
        self.lines.iter().any(|l| l.level >= self.min_level)
    }

    /// 面板隐藏或被覆盖时清空本帧命中区，避免旧坐标继续接收鼠标事件。
    pub fn clear_hit_areas(&mut self) {
        self.last_area = Rect::default();
        self.last_body = Rect::default();
        self.last_scrollbar = Rect::default();
        self.last_content_w = 0;
        self.last_filtered.clear();
        self.selecting = false;
    }

    /// 清空日志文本选区。
    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.selecting = false;
    }

    fn ordered_selection(&self) -> Option<(OutputPoint, OutputPoint)> {
        let (a, b) = self.selection?;
        if a == b || self.lines.get(a.line).is_none() || self.lines.get(b.line).is_none() {
            return None;
        }
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// 是否存在可复制的非空选区。
    pub fn has_selection(&self) -> bool {
        self.ordered_selection().is_some()
    }

    /// 行被从前面裁剪后同步调整选区行号；选区跨越被裁剪的行时丢弃它。
    fn shift_selection_after_trim(&mut self, removed: usize) {
        let Some((a, b)) = self.selection else {
            return;
        };
        if a.line < removed || b.line < removed {
            self.clear_selection();
            return;
        }
        self.selection = Some((
            OutputPoint {
                line: a.line - removed,
                col: a.col,
            },
            OutputPoint {
                line: b.line - removed,
                col: b.col,
            },
        ));
    }

    /// 屏幕单元格 → 日志逻辑位置。只映射本帧实际绘制的可见行与正文列，
    /// 宽字符两半都落在该字符上；行右侧空白映射到行尾。
    fn point_at(&self, x: u16, y: u16) -> Option<OutputPoint> {
        let body = self.last_body;
        if body.width == 0
            || body.height == 0
            || self.last_content_w == 0
            || self.last_filtered.is_empty()
        {
            return None;
        }
        if y < body.y || y >= body.y.saturating_add(body.height) {
            return None;
        }
        let row_in_view = y.saturating_sub(body.y) as usize;
        if row_in_view >= self.visible_rows as usize {
            return None;
        }
        let line_idx = *self.last_filtered.get(self.scroll + row_in_view)?;
        let line = self.lines.get(line_idx)?;
        let prefix_w = line.level.label().chars().count() as u16 + 1;
        let text = row_text(&line.text);
        let content_x = body.x;
        let content_w = self.last_content_w;
        let x = x.clamp(
            content_x,
            content_x.saturating_add(content_w.saturating_sub(1)),
        );
        let text_x = content_x.saturating_add(prefix_w);
        if x < text_x || content_w <= prefix_w {
            return Some(OutputPoint {
                line: line_idx,
                col: 0,
            });
        }
        let avail = content_w - prefix_w;
        let cell = x
            .saturating_sub(text_x)
            .min(avail.saturating_sub(1));
        let cells = crate::cell_map::CellMap::new(&text);
        let len = text.chars().count();
        let col = cells.char_at_cell(cell).min(len);
        Some(OutputPoint {
            line: line_idx,
            col,
        })
    }

    /// 在 OUTPUT 面板按下左键开始一次选择；单击不形成选区，拖动才扩展。
    /// 点在日志正文空白处也消费这次按下/松开（清除旧选区），避免松开事件
    /// 落到面板下方隐藏的终端释放逻辑。返回 true 表示事件已被消费。
    pub fn begin_selection(&mut self, x: u16, y: u16) -> bool {
        let area = self.last_area;
        if area.width == 0 || area.height == 0 {
            return false;
        }
        let inside = |r: Rect| {
            r.width > 0
                && r.height > 0
                && x >= r.x
                && x < r.x.saturating_add(r.width)
                && y >= r.y
                && y < r.y.saturating_add(r.height)
        };
        // 滚动条列由滚动条拖动处理，不开启文本选择。
        if inside(self.last_scrollbar) {
            return false;
        }
        self.selection = self.point_at(x, y).map(|p| (p, p));
        self.selecting = true;
        true
    }

    /// 拖动扩展日志选区；指针拖出正文区时夹到边缘。
    pub fn drag_selection(&mut self, x: u16, y: u16) -> bool {
        if !self.selecting {
            return false;
        }
        let body = self.last_body;
        if body.width == 0 || body.height == 0 || self.last_content_w == 0 {
            return true;
        }
        let content_w = self.last_content_w;
        let x = x.clamp(
            body.x,
            body.x.saturating_add(content_w.saturating_sub(1)),
        );
        let rows = self.visible_rows.max(1);
        let last_y = body
            .y
            .saturating_add(rows - 1)
            .min(body.y.saturating_add(body.height.saturating_sub(1)));
        let y = y.clamp(body.y, last_y);
        if let Some(head) = self.point_at(x, y)
            && let Some((anchor, _)) = self.selection
        {
            self.selection = Some((anchor, head));
        }
        true
    }

    /// 松开左键结束拖选；零宽度选区（只点击未拖动）被丢弃。
    pub fn finish_selection(&mut self) -> bool {
        if !self.selecting {
            return false;
        }
        self.selecting = false;
        if let Some((a, b)) = self.selection
            && a == b
        {
            self.selection = None;
        }
        true
    }

    /// 全选当前过滤条件下保留的日志行。
    pub fn select_all(&mut self) {
        self.selecting = false;
        let Some(first) = self
            .lines
            .iter()
            .enumerate()
            .find(|(_, l)| l.level >= self.min_level)
            .map(|(i, _)| i)
        else {
            self.selection = None;
            return;
        };
        let last = self
            .lines
            .iter()
            .enumerate()
            .rev()
            .find(|(_, l)| l.level >= self.min_level)
            .map(|(i, _)| i)
            .unwrap_or(first);
        let end_col = row_text(&self.lines[last].text).chars().count();
        let start = OutputPoint {
            line: first,
            col: 0,
        };
        let end = OutputPoint {
            line: last,
            col: end_col,
        };
        self.selection = (start != end).then_some((start, end));
    }

    /// 选区文本：按逻辑行取 `[start, end)`，tab/换行展开与屏幕显示一致，
    /// 跨行用 `\n` 连接；被当前级别过滤隐藏的行不进入复制文本。超过复制
    /// 上限时截断并在第二项返回 true。
    pub fn selection_text(&self) -> Option<(String, bool)> {
        use crate::log_view::MAX_COPY_BYTES;
        let (start, end) = self.ordered_selection()?;
        let mut out = String::new();
        let mut clamped = false;
        let mut wrote_line = false;
        for line_idx in start.line..=end.line {
            let Some(line) = self.lines.get(line_idx) else {
                break;
            };
            if line.level < self.min_level {
                continue;
            }
            if wrote_line {
                if out.len().saturating_add(1) > MAX_COPY_BYTES {
                    clamped = true;
                    break;
                }
                out.push('\n');
            }
            wrote_line = true;
            let text = row_text(&line.text);
            let len = text.chars().count();
            let from = if line_idx == start.line {
                start.col.min(len)
            } else {
                0
            };
            let to = if line_idx == end.line {
                end.col.min(len)
            } else {
                len
            };
            if to > from {
                let mut buf = [0u8; 4];
                for (ci, c) in text.chars().enumerate() {
                    if ci < from || ci >= to {
                        continue;
                    }
                    let piece: &str = c.encode_utf8(&mut buf);
                    if out.len().saturating_add(piece.len()) > MAX_COPY_BYTES {
                        clamped = true;
                        break;
                    }
                    out.push_str(piece);
                }
            }
            if clamped {
                break;
            }
        }
        Some((out, clamped))
    }
}

/// 在已绘制的 OUTPUT 日志正文上给选区内的字符叠上主题选择背景色。
/// `text` 是 tab/换行展开后的行正文（不含级别标签），列定位与绘制共用
/// `CellMap`：宽字符两格一起高亮，组合字符跟随基准字符。
#[allow(clippy::too_many_arguments)]
fn paint_output_selection(
    buf: &mut Buffer,
    text_x: u16,
    y: u16,
    avail_w: u16,
    text: &str,
    line_idx: usize,
    selection: Option<(OutputPoint, OutputPoint)>,
    bg: Color,
) {
    let Some((start, end)) = selection else {
        return;
    };
    if line_idx < start.line || line_idx > end.line || avail_w == 0 {
        return;
    }
    let len = text.chars().count();
    let from = if line_idx == start.line {
        start.col.min(len)
    } else {
        0
    };
    let to = if line_idx == end.line {
        end.col.min(len)
    } else {
        len
    };
    if from >= to {
        return;
    }
    let cells = crate::cell_map::CellMap::new(text);
    for (ci, _) in text.chars().enumerate() {
        if ci < from || ci >= to {
            continue;
        }
        let width = cells.width_of_char(ci);
        if width == 0 {
            continue;
        }
        let first = cells.cell_of_char(ci);
        if first.saturating_add(width) > avail_w {
            break;
        }
        for dx in 0..width {
            let x = text_x.saturating_add(first).saturating_add(dx);
            let cell = &mut buf[(x, y)];
            cell.set_style(cell.style().bg(bg));
        }
    }
}

impl Default for OutputPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputPanel {
    /// Draw the view into `area` with this frame's [`ViewCx`].
    pub fn draw(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        self.last_area = area;
        self.last_body = Rect::default();
        self.last_content_w = 0;
        self.last_filtered.clear();
        self.last_scrollbar = Rect::default();
        self.dropdown_rect = Rect::default();
        self.dropdown_scrollbar = Rect::default();
        self.level_rect = Rect::default();
        self.rpc_rect = Rect::default();
        self.clear_rect = Rect::default();
        self.dropdown_items.clear();
        self.visible_rows = 0;
        if area.width == 0 || area.height == 0 {
            return;
        }
        let accent = if cx.theme.gradient() {
            crate::gradient::rgb_color(crate::gradient::PANEL_TITLE_FG)
        } else {
            cx.theme.ui(Color::White)
        };
        buf.set_style(area, Style::default().bg(cx.theme.editor_bg()));

        // Toolbar row: dropdown on the left, actions on the right.
        let toolbar = Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        };
        self.render_toolbar(cx, toolbar, buf, accent);

        let body = Rect {
            x: area.x,
            y: area.y + 1,
            width: area.width,
            height: area.height.saturating_sub(1),
        };
        if body.height == 0 {
            return;
        }
        self.last_body = body;

        if self.channels.is_empty() {
            Paragraph::new(Line::from(Span::styled(
                "No output yet. Channels appear as language servers and tasks log.",
                Style::default().fg(cx.theme.ui(COLOR_DIM)),
            )))
            .render(body, buf);
            return;
        }

        // Indices (owned, no borrow of `self`) of the lines passing the filter,
        // so the field writes below don't conflict with a live borrow.
        let filtered: Vec<usize> = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.level >= self.min_level)
            .map(|(i, _)| i)
            .collect();
        self.first_row_y = body.y;
        self.viewport_rows = body.height;
        let total = filtered.len();
        if self.follow_tail {
            self.scroll = total.saturating_sub(body.height as usize);
        }
        self.scroll = self.scroll.min(total.saturating_sub(body.height as usize));

        let bar = scrollbar::vertical_metrics(
            Rect {
                x: body.x + body.width.saturating_sub(1),
                y: body.y,
                width: 1,
                height: body.height,
            },
            total,
            body.height as usize,
            self.scroll,
        );
        let content_w = body.width.saturating_sub(u16::from(bar.is_some()));
        self.last_content_w = content_w;

        let visible = (body.height as usize).min(total.saturating_sub(self.scroll));
        self.visible_rows = visible as u16;
        let selection = self.ordered_selection();
        let selection_bg = cx.theme.selection();
        for row in 0..visible {
            let line_idx = filtered[self.scroll + row];
            let line = &self.lines[line_idx];
            let y = body.y + row as u16;
            let row_rect = Rect {
                x: body.x,
                y,
                width: content_w,
                height: 1,
            };
            let prefix = format!("{} ", line.level.label());
            let prefix_w = prefix.chars().count() as u16;
            let text = row_text(&line.text);
            let spans = vec![
                Span::styled(
                    prefix,
                    Style::default().fg(level_color(line.level, cx.theme)),
                ),
                Span::styled(
                    text.clone(),
                    Style::default().fg(cx.theme.ui(COLOR_MSG)),
                ),
            ];
            Paragraph::new(Line::from(spans)).render(row_rect, buf);
            paint_output_selection(
                buf,
                body.x.saturating_add(prefix_w),
                y,
                content_w.saturating_sub(prefix_w),
                text.as_ref(),
                line_idx,
                selection,
                selection_bg,
            );
        }

        if let Some(metrics) = bar {
            self.last_scrollbar = metrics.area;
            scrollbar::render_vertical(buf, metrics, cx.focused, cx.theme);
        }

        // The dropdown overlays the body, so paint it last.
        if self.dropdown_open {
            self.render_dropdown(cx, body, buf, accent);
        }

        self.last_filtered = filtered;
    }
}

impl OutputPanel {
    fn render_toolbar(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer, accent: Color) {
        let chevron = if self.dropdown_open {
            CHEVRON_UP
        } else {
            CHEVRON_DOWN
        };
        let name = self.selected_name().unwrap_or_else(|| "Output".to_string());
        let label = format!("{chevron} {name} ");
        let w = label.chars().count() as u16;
        self.dropdown_rect = Rect {
            x: area.x + 1,
            y: area.y,
            width: w.min(area.width.saturating_sub(1)),
            height: 1,
        };
        buf.set_stringn(
            self.dropdown_rect.x,
            area.y,
            &label,
            self.dropdown_rect.width as usize,
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        );

        // Right-aligned action tokens: clear | rpc | level.
        let rpc_on = crate::output::trace_enabled();
        let clear_tok = " clear ".to_string();
        let rpc_tok = if rpc_on { " ●rpc " } else { " rpc " }.to_string();
        let level_tok = format!(" ≥{} ", self.min_level.label());
        let mut x = area.x + area.width;
        for (tok, slot) in [(clear_tok, 0u8), (rpc_tok, 1), (level_tok, 2)] {
            let tw = tok.chars().count() as u16;
            if x.saturating_sub(area.x) < tw + self.dropdown_rect.width + 1 {
                break;
            }
            x -= tw;
            let rect = Rect {
                x,
                y: area.y,
                width: tw,
                height: 1,
            };
            let hovered = crate::widgets::hover::row_hover_bg(rect, cx.pointer, cx.theme).is_some();
            let on = slot == 1 && rpc_on;
            let fg = if on || hovered {
                accent
            } else {
                cx.theme.ui(COLOR_DIM)
            };
            buf.set_stringn(rect.x, area.y, &tok, tw as usize, Style::default().fg(fg));
            match slot {
                0 => self.clear_rect = rect,
                1 => self.rpc_rect = rect,
                _ => self.level_rect = rect,
            }
        }
    }

    fn render_dropdown(&mut self, cx: &ViewCx, body: Rect, buf: &mut Buffer, accent: Color) {
        let n = self.channels.len() as u16;
        let longest = self
            .channels
            .iter()
            .map(|c| c.chars().count() as u16 + 2)
            .max()
            .unwrap_or(8);
        // The box's border takes a row above and below the list and a
        // column either side, so the names sit inside it rather than on it
        // (#846). `pad` is the border's width: 1, or 0 for the bare list.
        let place = |pad: u16| {
            let h = n.saturating_add(2 * pad).min(body.height);
            let rows = h.saturating_sub(2 * pad);
            // One extra column carries the scrollbar when the list
            // overflows, so the longest channel name is never overpainted
            // by the track.
            let overflow = n > rows;
            let w = longest
                .saturating_add(2 * pad + overflow as u16)
                .min(body.width.saturating_sub(1));
            let area = Rect {
                x: body.x + 1,
                y: body.y,
                width: w,
                height: h,
            };
            let list = Rect {
                x: area.x + pad,
                y: area.y + pad,
                width: w.saturating_sub(2 * pad),
                height: rows,
            };
            (area, list, rows, overflow)
        };
        // A row holds a space, at least one character of its name and a
        // space, beside the scrollbar when there is one.
        let holds_a_name =
            |list: Rect, overflow: bool| list.width.saturating_sub(overflow as u16) >= 3;
        // A body too short for both border rows and a name, or too narrow
        // for a name inside the border, gets the bare list instead. One too
        // narrow even for that gets no dropdown, rather than a box with
        // nothing in it.
        let bordered = body.height >= 3 && {
            let (_, list, _, overflow) = place(1);
            holds_a_name(list, overflow)
        };
        let pad = u16::from(bordered);
        let (area, list, rows, overflow) = place(pad);
        if !holds_a_name(list, overflow) {
            return;
        }
        // Clamp the window so the last page is always full; the wheel
        // clamps loosely and this is the exact bound (#45).
        self.dropdown_scroll = self
            .dropdown_scroll
            .min((n as usize).saturating_sub(rows as usize));
        // Blank the cells first: a background style alone keeps each
        // cell's symbol, and the log under the popup showed through it.
        Clear.render(area, buf);
        // Croft Loch lifts the dropdown onto its raised surface, like every
        // other overlay card.
        let fill = cx
            .theme
            .surfaces()
            .map_or(cx.theme.editor_bg(), |s| s.raised());
        buf.set_style(area, Style::default().bg(fill));
        if pad == 1 {
            crate::widgets::surface::paint_overlay_frame(buf, area, cx.theme);
        }
        if overflow {
            let track = Rect {
                x: list.x + list.width - 1,
                y: list.y,
                width: 1,
                height: list.height,
            };
            self.dropdown_scrollbar = track;
            if let Some(metrics) =
                scrollbar::vertical_metrics(track, n as usize, rows as usize, self.dropdown_scroll)
            {
                scrollbar::render_vertical(buf, metrics, cx.focused, cx.theme);
            }
        }
        for (row, name) in self
            .channels
            .iter()
            .enumerate()
            .skip(self.dropdown_scroll)
            .take(rows as usize)
        {
            let y = list.y + (row - self.dropdown_scroll) as u16;
            let r = Rect {
                x: list.x,
                y,
                // The scrollbar column is its own hit target, not the row's.
                width: list.width - overflow as u16,
                height: 1,
            };
            self.dropdown_items.push((r, row));
            let selected = row == self.selected;
            let hovered = crate::widgets::hover::row_hover_bg(r, cx.pointer, cx.theme).is_some();
            if hovered || selected {
                buf.set_style(
                    r,
                    Style::default().bg(crate::gradient::rgb_color(crate::gradient::POPUP_SEL_BG)),
                );
            }
            let fg = if selected {
                accent
            } else {
                cx.theme.ui(COLOR_MSG)
            };
            // A space either side of the name, inside the row.
            buf.set_stringn(
                r.x + 1,
                y,
                name,
                r.width.saturating_sub(2) as usize,
                Style::default().fg(fg),
            );
        }
    }
}

/// Tab stops in an OUTPUT row, a terminal's: every 8 columns.
const TAB_STOP: usize = 8;

/// A bus line as one row: newlines become spaces and each tab advances to
/// the next tab stop, counted in display columns, as a terminal shows it
/// (#1114). ratatui draws a `\t` as nothing, so `FAIL\tpkg\t0.003s` read as
/// `FAILpkg0.003s`.
fn row_text(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(['\t', '\n']) {
        return std::borrow::Cow::Borrowed(text);
    }
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = String::with_capacity(text.len() + TAB_STOP);
    let mut col = 0;
    // Grapheme by grapheme, as ratatui draws them: `👩‍💻` is one two-column
    // glyph, not three code points summing to four.
    for g in text.graphemes(true) {
        match g {
            "\t" => {
                let pad = TAB_STOP - col % TAB_STOP;
                out.extend(std::iter::repeat_n(' ', pad));
                col += pad;
            }
            "\n" | "\r\n" => {
                out.push(' ');
                col += 1;
            }
            g => {
                out.push_str(g);
                col += unicode_width::UnicodeWidthStr::width(g);
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn render(p: &mut OutputPanel, w: u16, h: u16) -> String {
        let buf = render_buf(p, w, h);
        let mut out = String::new();
        for y in 0..h {
            for x in 0..w {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    /// Renders `p` into a fresh `w`x`h` buffer and returns the buffer.
    fn render_buf(p: &mut OutputPanel, w: u16, h: u16) -> Buffer {
        render_buf_in(p, Theme::default(), w, h)
    }

    fn render_buf_in(p: &mut OutputPanel, theme: Theme, w: u16, h: u16) -> Buffer {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let cx = ViewCx {
            theme,
            ..ViewCx::default()
        };
        p.draw(&cx, area, &mut buf);
        buf
    }

    fn cells(buf: &Buffer, y: u16, xs: std::ops::RangeInclusive<u16>) -> String {
        xs.map(|x| buf[(x, y)].symbol()).collect()
    }

    /// #45: clicking the channel picker opens the dropdown with the active
    /// selection in view, and scrolling an overflowing list brings every
    /// channel into clickable reach.
    #[test]
    fn dropdown_toggle_opens_at_selection_and_scrolls_overflow_channels() {
        let mut p = OutputPanel::new();
        p.channels = (0..12).map(|i| format!("chan-{i:02}")).collect();
        p.selected = 10;
        let _ = render(&mut p, 40, 7);
        assert!(!p.dropdown_open());
        let r = p.dropdown_rect;
        assert!(r.width > 0);
        assert!(p.click(r.x, r.y), "the picker consumes the click");
        assert!(p.dropdown_open());
        let _ = render(&mut p, 40, 7);
        let visible: Vec<usize> = p.dropdown_items.iter().map(|&(_, i)| i).collect();
        assert!(
            visible.contains(&10),
            "the selected channel must be in the opening window; got {visible:?}"
        );

        // From channel 0, chan-11 starts off-screen; scrolling down brings it into reach.
        p.select(0);
        p.dropdown_open = true;
        p.dropdown_scroll = 0;
        let _ = render(&mut p, 40, 7);
        let visible: Vec<usize> = p.dropdown_items.iter().map(|&(_, i)| i).collect();
        assert!(
            !visible.contains(&11),
            "staging: the last channel starts off-screen; got {visible:?}"
        );
        p.scroll_down(8);
        let _ = render(&mut p, 40, 7);
        let visible: Vec<usize> = p.dropdown_items.iter().map(|&(_, i)| i).collect();
        assert!(
            visible.contains(&11),
            "scrolling must bring the last channel into reach; got {visible:?}"
        );
        let &(row, _) = p.dropdown_items.iter().find(|&&(_, i)| i == 11).unwrap();
        assert!(p.click(row.x, row.y), "the row consumes the click");
        assert_eq!(p.selected, 11, "the click lands on the scrolled row");
        assert!(!p.dropdown_open);
    }

    /// #846: the channel dropdown blanks and frames its rows (keeping
    /// overflow scrollbars and long names inside the border), maps clicks
    /// accurately, and lifts onto Croft Loch's raised surface.
    #[test]
    fn dropdown_bordered_box_overflow_clipping_and_loch_surface() {
        let mut p = OutputPanel::new();
        p.channels = vec!["Git".into(), "ruff".into(), "Test Runner".into()];
        p.selected = 2;
        p.lines = (0..8)
            .map(|_| OutputLine {
                ts: 0.0,
                level: OutputLevel::Info,
                text: "Traceback (most recent call last): raise ValueError".repeat(2),
            })
            .collect();
        p.dropdown_open = true;
        let buf = render_buf_in(&mut p, Theme::BLACK, 40, 10);
        let (left, right, top, bottom) = (1, 15, 1, 5);
        assert_eq!(
            cells(&buf, top, left..=right),
            format!("╭{}╮", "─".repeat(13))
        );
        assert_eq!(
            cells(&buf, bottom, left..=right),
            format!("╰{}╯", "─".repeat(13))
        );
        for (i, name) in ["Git", "ruff", "Test Runner"].iter().enumerate() {
            let y = top + 1 + i as u16;
            assert_eq!(
                cells(&buf, y, left..=right),
                format!("│ {name:<12}│"),
                "row {y}: the name inside the border, no log text around it"
            );
        }
        assert_eq!(
            p.dropdown_items,
            (0..3)
                .map(|i| (Rect::new(2, 2 + i as u16, 13, 1), i))
                .collect::<Vec<_>>(),
            "each click target is the row its name is drawn on"
        );
        // Clicking the border closes without selecting; clicking a name selects it.
        assert!(p.click(5, top));
        assert_eq!(p.selected, 2);
        assert!(!p.dropdown_open);
        p.dropdown_open = true;
        let _ = render_buf_in(&mut p, Theme::BLACK, 40, 10);
        assert!(p.click(5, top + 1));
        assert_eq!(p.selected, 0, "the first name's row selects Git");

        // Overflowing list keeps the border whole with the scrollbar column inside.
        let mut overflow = OutputPanel::new();
        overflow.channels = (0..12).map(|i| format!("chan-{i:02}")).collect();
        overflow.dropdown_open = true;
        let buf = render_buf_in(&mut overflow, Theme::BLACK, 40, 7);
        let (left, right) = (1u16, 12u16);
        assert_eq!(
            cells(&buf, 1, left..=right),
            format!("╭{}╮", "─".repeat(10))
        );
        assert_eq!(
            cells(&buf, 6, left..=right),
            format!("╰{}╯", "─".repeat(10))
        );
        for y in 2..6 {
            let name = format!("chan-{:02}", y - 2);
            assert_eq!(cells(&buf, y, left..=left + 8), format!("│ {name}"));
            assert_eq!(cells(&buf, y, right..=right), "│", "right side, row {y}");
        }
        assert_eq!(overflow.dropdown_items.len(), 4);
        for &(r, _) in &overflow.dropdown_items {
            assert!(r.x > left && r.x + r.width < right, "{r:?} inside border");
        }

        // Long channel names clip inside the right border.
        let mut wide = OutputPanel::new();
        wide.channels = vec!["Git".into(), "a-very-long-channel-name-for-the-box".into()];
        wide.dropdown_open = true;
        let buf = render_buf_in(&mut wide, Theme::BLACK, 20, 8);
        let right = 19u16;
        assert_eq!(cells(&buf, 1, right..=right), "╮");
        assert_eq!(cells(&buf, 2, right..=right), "│");
        assert_eq!(cells(&buf, 3, right..=right), "│");
        assert_eq!(cells(&buf, 4, right..=right), "╯");
        let long_row = cells(&buf, 3, 1..=right);
        assert!(long_row.starts_with("│ a-very-long"), "{long_row:?}");
        assert!(
            long_row.ends_with(" │"),
            "space before border: {long_row:?}"
        );

        // Croft Loch lifts the dropdown onto its raised surface.
        let loch = Theme::from_id("loch");
        let mut card = OutputPanel::new();
        card.channels = vec!["Git".into(), "ruff".into()];
        card.dropdown_open = true;
        let buf = render_buf_in(&mut card, loch, 40, 10);
        let row = card.dropdown_items[1].0;
        assert_eq!(buf[(row.x, row.y)].bg, loch.surfaces().unwrap().raised());
    }

    /// #846: a body too short or too narrow for a border drops to a bare
    /// list, and one with no room for even a single character draws nothing.
    #[test]
    fn dropdown_drops_border_or_hides_when_body_is_too_small() {
        // Too short for both border rows and a name (2 body rows).
        let mut short = OutputPanel::new();
        short.channels = vec!["Git".into(), "ruff".into(), "Test Runner".into()];
        short.dropdown_open = true;
        let buf = render_buf(&mut short, 40, 3);
        for y in 1..3 {
            let row = cells(&buf, y, 0..=39);
            assert!(
                !row.contains(['╭', '╮', '╰', '╯', '│', '─']),
                "row {y} carries no border: {row:?}"
            );
        }
        assert!(cells(&buf, 1, 1..=15).contains("Git"));
        assert!(cells(&buf, 2, 1..=15).contains("ruff"));
        let targets: Vec<(u16, usize)> = short
            .dropdown_items
            .iter()
            .map(|&(r, i)| (r.y, i))
            .collect();
        assert_eq!(targets, [(1, 0), (2, 1)], "two rows, two names");
        assert!(short.click(3, 2));
        assert_eq!(short.selected, 1, "the second row selects ruff");

        // Too narrow for a border (widths 4 and 5): bare list with truncated names.
        for w in [4u16, 5] {
            let mut p = OutputPanel::new();
            p.channels = vec!["Git".into(), "ruff".into(), "Test Runner".into()];
            p.dropdown_open = true;
            let buf = render_buf(&mut p, w, 10);
            for (i, name) in ["Git", "ruff", "Test Runner"].iter().enumerate() {
                let y = 1 + i as u16;
                let row = cells(&buf, y, 1..=w - 1);
                assert!(
                    !row.contains(['╭', '╮', '╰', '╯', '│', '─']),
                    "width {w}, row {y} carries no border: {row:?}"
                );
                assert_eq!(
                    row.trim(),
                    &name[..usize::from(w) - 3],
                    "width {w}, row {y}: start of {name}"
                );
            }
            let targets: Vec<(u16, usize)> =
                p.dropdown_items.iter().map(|&(r, i)| (r.y, i)).collect();
            assert_eq!(targets, [(1, 0), (2, 1), (3, 2)], "width {w}");
            assert!(p.dropdown_items.iter().all(|&(r, _)| r.width >= 3));
        }

        // No room for even one character of a name (widths 1..=3): nothing drawn.
        for w in [1u16, 2, 3] {
            let mut p = OutputPanel::new();
            p.channels = vec!["Git".into(), "ruff".into()];
            let closed = render_buf(&mut p, w, 10);
            p.dropdown_open = true;
            let open = render_buf(&mut p, w, 10);
            for y in 1..10 {
                assert_eq!(
                    cells(&open, y, 0..=w - 1),
                    cells(&closed, y, 0..=w - 1),
                    "width {w}, row {y}: nothing drawn"
                );
            }
            assert!(p.dropdown_items.is_empty(), "width {w}");
        }
    }

    /// Empty panel hint, bus sync and rendering, minimum-level filtering,
    /// and toolbar RPC trace toggling.
    #[test]
    fn panel_renders_empty_hint_synced_lines_level_filter_and_rpc_toggle() {
        let mut p = OutputPanel::new();
        let empty = render(&mut p, 70, 4);
        assert!(empty.contains("No output yet"), "empty state: {empty:?}");

        let ch = "widget-test-panel";
        crate::output::push(ch, OutputLevel::Debug, "noisy-debug-line");
        crate::output::push(ch, OutputLevel::Error, "kaboom here");
        assert!(p.sync(), "sync sees the new generation");
        assert!(p.select_by_name(ch), "channel present");

        // Default Trace shows both Debug and Error along with the level tag.
        let text = render(&mut p, 80, 6);
        assert!(text.contains("kaboom here"), "renders error: {text:?}");
        assert!(text.contains("error"), "renders level tag: {text:?}");
        assert!(text.contains("noisy-debug-line"), "shows debug at Trace");

        // Cycle Trace -> Debug -> Info: Debug is hidden, Error remains.
        p.cycle_level();
        p.cycle_level();
        let filtered = render(&mut p, 80, 6);
        assert!(
            !filtered.contains("noisy-debug-line"),
            "debug filtered: {filtered:?}"
        );
        assert!(filtered.contains("kaboom here"), "error kept: {filtered:?}");

        crate::output::set_trace_enabled(false);
        let _ = render(&mut p, 80, 6);
        let r = p.rpc_rect;
        assert!(r.width > 0, "rpc token rendered");
        assert!(p.click(r.x, r.y));
        assert!(crate::output::trace_enabled(), "rpc click enables trace");
        crate::output::set_trace_enabled(false);
    }

    /// #1114: tabs advance to 8-column display stops (including CJK and
    /// multi-codepoint graphemes) and newlines flatten to spaces.
    #[test]
    fn tabs_advance_to_the_next_tab_stop() {
        for (input, want) in [
            ("FAIL\tpkg\t0.1s", "FAIL    pkg     0.1s"),
            ("\tindented", "        indented"),
            ("exactly8\tx", "exactly8        x"),
            ("表\tx", "表      x"),
            ("👩‍💻\tx", "👩‍💻      x"),
            ("one\ntwo", "one two"),
        ] {
            assert_eq!(row_text(input), want, "{input:?}");
        }
        assert!(matches!(
            row_text("plain"),
            std::borrow::Cow::Borrowed("plain")
        ));

        let ch = "widget-test-tabs";
        crate::output::push(ch, OutputLevel::Error, "FAIL\texample.com/gt/parse\t0.003s");
        let mut p = OutputPanel::new();
        p.sync();
        assert!(p.select_by_name(ch));
        let text = render(&mut p, 80, 6);
        assert!(
            text.contains("FAIL    example.com/gt/parse    0.003s"),
            "the columns stay apart: {text:?}"
        );
    }

    /// OUTPUT 日志选区：正文列映射（不含级别标签）、高亮、反向拖选、宽字符
    /// 两格、tab 展开复制与全选。
    #[test]
    fn selection_drag_maps_body_columns_highlights_and_copies() {
        let mut p = OutputPanel::new();
        let ch = "widget-test-select-copy";
        crate::output::push(ch, OutputLevel::Error, "kaboom here");
        crate::output::push(ch, OutputLevel::Info, "wide 界x\ttail");
        crate::output::push(ch, OutputLevel::Info, "second line");
        assert!(p.sync());
        assert!(p.select_by_name(ch));
        let _ = render_buf(&mut p, 60, 6);
        // 正文从 y=1 开始；error 前缀宽 6（"error "），info 前缀宽 5（"info "）。
        let row0 = 1;
        let row1 = 2;

        // 只选正文 "kaboom"，不含级别标签。
        assert!(p.begin_selection(6, row0));
        assert!(p.drag_selection(6 + 6, row0));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("kaboom"))
        );
        let buf = render_buf(&mut p, 60, 6);
        let sel_bg = Theme::default().selection();
        for x in 6..12 {
            assert_eq!(
                buf[(x, row0)].style().bg,
                Some(sel_bg),
                "选中字符 x={x} 应高亮"
            );
        }
        assert_ne!(
            buf[(5, row0)].style().bg,
            Some(sel_bg),
            "级别标签前缀不参与选择"
        );

        // 反向拖选按阅读顺序取正文。
        assert!(p.begin_selection(6 + 11, row0));
        assert!(p.drag_selection(6 + 7, row0));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("here"))
        );

        // 宽字符占两格：点在任一半都落在同一字符上；拖到下一字符才选中。
        // 第二行正文 "wide 界x\ttail" 的 "界" 占正文格 5..7（屏幕 x=10..12）。
        assert!(p.begin_selection(5 + 5, row1));
        assert!(p.drag_selection(5 + 6, row1));
        assert!(p.finish_selection());
        assert!(!p.has_selection(), "同一宽字符内拖动无选区");
        assert!(p.begin_selection(5 + 5, row1));
        assert!(p.drag_selection(5 + 7, row1));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("界"))
        );
        let buf = render_buf(&mut p, 60, 6);
        assert_eq!(buf[(10, row1)].style().bg, Some(sel_bg));
        assert_eq!(buf[(11, row1)].style().bg, Some(sel_bg));

        // 整行选择（含 tab 展开为 8 列空格）。
        assert!(p.begin_selection(5, row1));
        assert!(p.drag_selection(5 + 20, row1));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("wide 界x        tail"))
        );

        // 全选复制全部逻辑行，跨行用换行连接。
        p.select_all();
        let (all, clamped) = p.selection_text().expect("all selected");
        assert!(!clamped);
        assert_eq!(
            all,
            "kaboom here\nwide 界x        tail\nsecond line"
        );

        // 零宽单击丢弃选区。
        assert!(p.begin_selection(5, row1));
        assert!(p.finish_selection());
        assert!(!p.has_selection());
    }

    /// 过滤级别、通道切换与通道清空都清除选区；追加输出保留锚定旧行的选区；
    /// 头部裁剪时端点前移或清除。
    #[test]
    fn select_all_respects_filter_appends_clears_and_trims() {
        let mut p = OutputPanel::new();
        let ch = "widget-test-select-all";
        crate::output::push(ch, OutputLevel::Info, "alpha");
        crate::output::push(ch, OutputLevel::Warn, "beta");
        crate::output::push(ch, OutputLevel::Error, "gamma");
        p.sync();
        assert!(p.select_by_name(ch));
        let _ = render(&mut p, 60, 6);
        p.select_all();
        let (all, clamped) = p.selection_text().expect("all selected");
        assert!(!clamped);
        assert_eq!(all, "alpha\nbeta\ngamma");

        // 尾部追加输出不清掉锚定原行的选区。
        crate::output::push(ch, OutputLevel::Info, "delta");
        p.sync();
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("alpha\nbeta\ngamma"))
        );

        // 过滤级别循环改变可见行，清除选区；全选只取当前过滤后的行。
        p.cycle_level(); // Trace -> Debug
        assert!(!p.has_selection());
        p.cycle_level(); // Debug -> Info
        assert!(!p.has_selection());
        p.select_all();
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("alpha\nbeta\ngamma\ndelta"))
        );
        p.cycle_level(); // Info -> Warn
        assert!(!p.has_selection());
        p.select_all();
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("beta\ngamma"))
        );
        p.cycle_level(); // Warn -> Error
        p.select_all();
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("gamma"))
        );

        // 切换通道清空旧选区。
        let other = "widget-test-select-all-other";
        crate::output::push(other, OutputLevel::Info, "other");
        p.sync();
        assert!(p.select_by_name(ch));
        p.select_all();
        assert!(p.select_by_name(other));
        assert!(!p.has_selection());
        assert_eq!(p.selection_text(), None);

        // 通道被清空后选区失效。
        crate::output::clear(other);
        p.sync();
        assert!(!p.has_selection());
        assert!(p.lines.is_empty());

        // 头部裁剪：选区行号随前移；跨入被裁剪行时清空。
        let line = |text: &str, level: OutputLevel| OutputLine {
            ts: 0.0,
            level,
            text: text.to_string(),
        };
        p.min_level = OutputLevel::Trace;
        p.lines = vec![
            line("a", OutputLevel::Info),
            line("b", OutputLevel::Info),
            line("c", OutputLevel::Info),
        ];
        p.selection = Some((
            OutputPoint { line: 1, col: 0 },
            OutputPoint { line: 2, col: 1 },
        ));
        p.lines.drain(..1);
        p.shift_selection_after_trim(1);
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("b\nc")),
            "选区两端都在保留区时行号前移"
        );
        p.selection = Some((
            OutputPoint { line: 1, col: 0 },
            OutputPoint { line: 2, col: 1 },
        ));
        p.lines.drain(..1);
        p.shift_selection_after_trim(1);
        assert!(!p.has_selection(), "起点被裁剪后清除选区");

        // 可见行之间夹着被当前级别过滤掉的行时，全选与跨行拖选都只包含
        // 屏幕上真正显示的正文。
        p.lines = vec![
            line("hidden-a", OutputLevel::Info),
            line("shown-b", OutputLevel::Warn),
            line("hidden-c", OutputLevel::Info),
            line("shown-d", OutputLevel::Error),
        ];
        p.min_level = OutputLevel::Warn;
        p.clear_selection();
        let _ = render(&mut p, 60, 6);
        p.select_all();
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("shown-b\nshown-d")),
            "全选跳过被过滤的隐藏行"
        );
        // 第一可见行 shown-b（warn 前缀宽 5）到第二可见行 shown-d 末尾。
        assert!(p.begin_selection(5, 1));
        assert!(p.drag_selection(6 + 7, 2));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("shown-b\nshown-d")),
            "跨行拖选跳过夹在中间的隐藏行"
        );

        // 点击工具栏 clear 按钮清空通道并立即清除选区。
        p.min_level = OutputLevel::Trace;
        let clear_ch = "widget-test-select-clear-click";
        crate::output::push(clear_ch, OutputLevel::Trace, "to clear");
        p.sync();
        assert!(p.select_by_name(clear_ch));
        let _ = render(&mut p, 90, 6);
        p.select_all();
        assert!(p.has_selection());
        let clear = p.clear_rect;
        assert!(clear.width > 0, "工具栏 clear 按钮已绘制");
        assert!(p.click(clear.x, clear.y));
        assert!(!p.has_selection(), "点击 clear 应清除选区");
        p.sync();
        assert!(p.lines.is_empty(), "通道被清空");
    }

    /// 滚动后屏幕行映射到当前窗口的逻辑行；滚动条列不开始选择；正文空白
    /// 处的按下/松开清除旧选区并被消费；隐藏面板时命中区失效。
    #[test]
    fn selection_scroll_maps_rows_scrollbar_and_empty_click() {
        let mut p = OutputPanel::new();
        let ch = "widget-test-select-scroll";
        for i in 0..20 {
            crate::output::push(ch, OutputLevel::Info, &format!("line {i:02}"));
        }
        p.sync();
        assert!(p.select_by_name(ch));
        let _ = render(&mut p, 40, 6); // body 高 5，内容 20 行 -> 有滚动条
        assert!(p.last_scrollbar.width > 0);
        assert_eq!(p.scroll, 15, "默认贴底显示 line 15..19");

        // 滚动条列不开始文本选择。
        assert!(!p.begin_selection(39, 2));
        assert!(!p.selecting);

        // 向上滚 10 行到 line 05：拖选该行正文的 "line"。
        p.scroll_up(10);
        let _ = render(&mut p, 40, 6);
        assert_eq!(p.scroll, 5);
        assert!(p.begin_selection(5, 1));
        assert!(p.drag_selection(5 + 4, 1));
        assert!(p.finish_selection());
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("line"))
        );
        let buf = render_buf(&mut p, 40, 6);
        let sel_bg = Theme::default().selection();
        assert_eq!(buf[(5, 1)].style().bg, Some(sel_bg));

        // 滚回底部后选区仍锚定原逻辑行。
        p.scroll_down(100);
        let _ = render(&mut p, 40, 6);
        assert_eq!(p.scroll, 15);
        assert_eq!(
            p.selection_text().map(|(s, _)| s),
            Some(String::from("line"))
        );

        // 内容不满一屏时：点正文空白行清除旧选区并消费本次按下/松开。
        let small_ch = "widget-test-select-blank";
        crate::output::push(small_ch, OutputLevel::Info, "only line");
        let mut small = OutputPanel::new();
        small.sync();
        assert!(small.select_by_name(small_ch));
        let _ = render(&mut small, 40, 6);
        assert!(small.begin_selection(5, 1));
        assert!(small.drag_selection(9, 1));
        assert!(small.finish_selection());
        assert!(small.has_selection());
        assert!(small.begin_selection(5, 3), "空白行也消费鼠标按下");
        assert!(!small.has_selection(), "点空白行应清除旧选区");
        assert!(small.selecting);
        assert!(small.finish_selection());

        // 面板隐藏清空命中区后旧坐标不再命中。
        small.clear_hit_areas();
        assert!(!small.begin_selection(5, 1));
        assert_eq!(small.body_area(), Rect::default());
    }

    /// 选区文本超过复制上限时截断并在第二项返回 true。
    #[test]
    fn selection_copy_clamps_at_copy_cap() {
        let mut p = OutputPanel::new();
        let huge = "x".repeat(crate::log_view::MAX_COPY_BYTES + 8);
        p.lines = vec![OutputLine {
            ts: 0.0,
            level: OutputLevel::Info,
            text: huge,
        }];
        p.select_all();
        let (text, clamped) = p.selection_text().expect("selected");
        assert!(clamped, "超过复制上限应标记 clamped");
        assert_eq!(text.len(), crate::log_view::MAX_COPY_BYTES);
    }
}
