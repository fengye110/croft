//! COMMITS 按 commit 号或 commit message 查找弹层：输入完整/前缀 commit 号
//! 或不区分大小写的 commit message（子串/多词）后列出匹配的提交，输入变化
//! 时由 App 层自动跳到第一个匹配，并支持上一个/下一个在匹配列表中循环
//! 导航。
//!
//! 与 Filter Branches / COMMITS Settings 弹层一样，本模块只负责弹层自己的
//! 查询文本、光标、列表滚动与命中区域，不直接访问 App 或 git；匹配结果
//! 由 App 根据 COMMITS 图数据算好后传入。

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::widgets::commit_graph::CommitGraphPanel;
use crate::widgets::picker_colours;
use crate::widgets::picker_query;
use crate::widgets::scrollbar;

/// 查找弹层的标准宽度；窄终端下会被夹到屏幕宽度。
pub const POPUP_WIDTH: u16 = 64;
/// 匹配列表最多显示的行数（弹层高度固定，列表更长时用滚动条）。
pub const LIST_ROWS: u16 = 6;
/// 弹层整体高度：上下边框 2 + 输入 1 + 计数/按钮 1 + 分隔 1 + 列表 6 +
/// 底部提示 1。
pub const POPUP_HEIGHT: u16 = 12;
/// 底部快捷键提示行。
pub const HINT: &str = "Enter next · Shift+Enter prev · F3 / Shift+F3 step · Esc close";
/// 上/下一个按钮的文字；两个按钮等宽。
const PREV_BUTTON: &str = "↑ Prev";
const NEXT_BUTTON: &str = "↓ Next";
/// 匹配列表空查询/无结果时的提示。
const EMPTY_QUERY_HINT: &str = "Type a commit hash or message";
const NO_MATCH_HINT: &str = "No matching commits";

pub struct CommitFindPopup {
    pub query: String,
    pub cursor: usize,
    /// 匹配列表中的当前选中下标（从 0 开始，循环）。
    pub selected: usize,
    pub scroll: usize,
    pub last_rect: Rect,
    pub last_input: Rect,
    pub last_list: Rect,
    pub last_prev: Rect,
    pub last_next: Rect,
    pub last_scrollbar: Rect,
}

impl CommitFindPopup {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            cursor: 0,
            selected: 0,
            scroll: 0,
            last_rect: Rect::default(),
            last_input: Rect::default(),
            last_list: Rect::default(),
            last_prev: Rect::default(),
            last_next: Rect::default(),
            last_scrollbar: Rect::default(),
        }
    }

    /// 输入内容变化后把高亮落回第一个匹配并回到列表顶部（App 随后自动
    /// 跳到这个匹配的 commit）。
    pub fn reset_after_query_change(&mut self) {
        self.selected = 0;
        self.scroll = 0;
    }

    pub fn push_char(&mut self, c: char) {
        picker_query::insert(&mut self.query, &mut self.cursor, c);
    }

    /// 在光标处插入一段粘贴文本（忽略控制字符），返回是否实际写入了字符。
    pub fn push_str(&mut self, text: &str) -> bool {
        let mut changed = false;
        for c in text.chars().filter(|c| !c.is_control()) {
            self.push_char(c);
            changed = true;
        }
        changed
    }

    pub fn pop_char(&mut self) -> bool {
        picker_query::backspace(&mut self.query, &mut self.cursor)
    }

    pub fn delete_char(&mut self) -> bool {
        picker_query::delete(&mut self.query, self.cursor)
    }

    pub fn move_cursor_left(&mut self) {
        picker_query::left(&mut self.cursor);
    }

    pub fn move_cursor_right(&mut self) {
        picker_query::right(&self.query, &mut self.cursor);
    }

    pub fn move_cursor_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_cursor_end(&mut self) {
        picker_query::end(&self.query, &mut self.cursor);
    }

    /// 点击是否落在“上一个”按钮上。
    pub fn click_prev(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.last_prev, Some((x, y)))
    }

    /// 点击是否落在“下一个”按钮上。
    pub fn click_next(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.last_next, Some((x, y)))
    }

    /// 鼠标落在匹配列表第几行（匹配下标，已计入滚动偏移）；不在列表或行
    /// 超出匹配数量时返回 `None`。
    pub fn row_at(&self, x: u16, y: u16, match_count: usize) -> Option<usize> {
        let list = self.last_list;
        if !crate::widgets::hover::contains(list, Some((x, y))) {
            return None;
        }
        let idx = self.scroll + usize::from(y - list.y);
        (idx < match_count).then_some(idx)
    }
}

impl Default for CommitFindPopup {
    fn default() -> Self {
        Self::new()
    }
}

fn clipped(rect: Rect, buf: &Buffer) -> Rect {
    rect.intersection(buf.area)
}

fn paint_line(buf: &mut Buffer, rect: Rect, line: Line<'_>) {
    let rect = clipped(rect, buf);
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    Widget::render(Paragraph::new(line), rect, buf);
}

/// 单独绘制一行带宽度限制的 Span，不越出 `width` 列。
fn paint_limited(buf: &mut Buffer, rect: Rect, width: u16, line: Line<'_>) {
    if width == 0 {
        return;
    }
    paint_line(
        buf,
        Rect {
            width: rect.width.min(width),
            ..rect
        },
        line,
    );
}

/// 绘制查找输入框的一行文本：超出宽度时向左滚动，保证光标可见。空输入
/// 显示闪烁光标与占位提示。
fn input_spans(
    query: &str,
    cursor: usize,
    width: usize,
    theme: crate::theme::Theme,
) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    if query.is_empty() {
        let caret_style = Style::default()
            .fg(theme.ui(picker_colours::BODY))
            .bg(theme.ui(picker_colours::TEXT))
            .add_modifier(Modifier::SLOW_BLINK);
        let mut spans = vec![Span::styled(" ", caret_style)];
        let placeholder_max = width.saturating_sub(1);
        if placeholder_max > 0 {
            spans.push(Span::styled(
                crate::widgets::commit_filter::ellipsize(
                    "Commit hash or message...",
                    placeholder_max,
                ),
                Style::default().fg(theme.ui(picker_colours::DIM)),
            ));
        }
        return spans;
    }
    let chars: Vec<char> = query.chars().collect();
    let cursor = cursor.min(chars.len());
    let width_of = |cs: &[char]| -> usize {
        cs.iter()
            .map(|c| UnicodeWidthChar::width(*c).unwrap_or(0))
            .sum()
    };
    let mut start = 0usize;
    while start < cursor && width_of(&chars[start..cursor]) + 1 > width {
        start += 1;
    }
    let mut end = cursor;
    let mut used = width_of(&chars[start..end]);
    while end < chars.len() {
        let w = UnicodeWidthChar::width(chars[end]).unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        end += 1;
    }
    let before: String = chars[start..cursor.min(end)].iter().collect();
    let at_cursor: Option<char> = chars.get(cursor).copied().filter(|_| cursor < end);
    let after: String = if cursor < end {
        chars[cursor + 1..end].iter().collect()
    } else {
        String::new()
    };
    let text_style = Style::default().fg(theme.ui(picker_colours::TEXT));
    let caret_style = Style::default()
        .fg(theme.ui(picker_colours::BODY))
        .bg(theme.ui(picker_colours::TEXT))
        .add_modifier(Modifier::SLOW_BLINK);
    let caret = at_cursor
        .map(|c| c.to_string())
        .unwrap_or_else(|| " ".to_string());
    vec![
        Span::styled(before, text_style),
        Span::styled(caret, caret_style),
        Span::styled(after, text_style),
    ]
}

/// 查询是否为空（去空白与前导 `#` 后为空，与 `CommitGraphPanel::find_matches`
/// 的空查询判定一致）。
fn query_is_blank(query: &str) -> bool {
    let trimmed = query.trim();
    trimmed.strip_prefix('#').unwrap_or(trimmed).is_empty()
}

/// 绘制按 commit 号或 commit message 查找弹层。`matches` 是
/// `graph.find_matches(query)` 的结果；`pointer` 用于鼠标悬浮底色；
/// `rect` 必须已经裁剪到屏幕内。
pub fn render_commit_find(
    popup: &mut CommitFindPopup,
    graph: &CommitGraphPanel,
    matches: &[usize],
    rect: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
) {
    popup.last_rect = rect;
    popup.last_input = Rect::default();
    popup.last_list = Rect::default();
    popup.last_prev = Rect::default();
    popup.last_next = Rect::default();
    popup.last_scrollbar = Rect::default();
    if rect.width < 8 || rect.height < 6 {
        return;
    }

    let title = Span::styled(
        " Find Commit ",
        Style::default()
            .fg(theme.ui(Color::Rgb(0xff, 0xff, 0xff)))
            .add_modifier(Modifier::BOLD),
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.ui(picker_colours::BORDER)))
        .title(title.clone())
        .style(Style::default().bg(theme.ui(picker_colours::BODY)));
    Widget::render(Clear, rect, buf);
    let inner = block.inner(rect);
    Widget::render(block, rect, buf);
    if theme.framed_overlays() {
        crate::widgets::surface::paint_overlay_frame(buf, rect, theme);
        let max_w = (title.width() as u16).min(rect.width.saturating_sub(2));
        buf.set_span(rect.x + 1, rect.y, &title, max_w);
    }
    if inner.width == 0 || inner.height < 4 {
        return;
    }

    let selection_bg = if theme.gradient() {
        let (r, g, b) = crate::gradient::POPUP_SEL_BG;
        Color::Rgb(r, g, b)
    } else {
        theme.ui(picker_colours::SELECTION)
    };
    let bottom = inner.y + inner.height;
    let hint_y = bottom.saturating_sub(1);

    // --- 输入行：`› ` + 查询文本（含光标/占位提示）---
    let input_y = inner.y;
    let input_rect = Rect {
        x: inner.x,
        y: input_y,
        width: inner.width,
        height: 1,
    };
    popup.last_input = input_rect;
    let prompt_style = Style::default().fg(theme.ui(picker_colours::PROMPT));
    let mut input_line = vec![Span::styled("› ", prompt_style)];
    input_line.extend(input_spans(
        &popup.query,
        popup.cursor,
        usize::from(inner.width.saturating_sub(2)),
        theme,
    ));
    paint_line(buf, input_rect, Line::from(input_line));

    // --- 计数与上一个/下一个按钮 ---
    let controls_y = input_y.saturating_add(1);
    if controls_y < hint_y {
        let controls_rect = Rect {
            x: inner.x,
            y: controls_y,
            width: inner.width,
            height: 1,
        };
        let blank_query = query_is_blank(&popup.query);
        let count_text = if matches.is_empty() {
            if blank_query {
                EMPTY_QUERY_HINT.to_string()
            } else {
                NO_MATCH_HINT.to_string()
            }
        } else {
            let current = popup.selected.min(matches.len() - 1) + 1;
            format!(
                "{current} / {} match{}",
                matches.len(),
                if matches.len() == 1 { "" } else { "es" }
            )
        };
        let count_color = if matches.is_empty() {
            theme.ui(picker_colours::DIM)
        } else {
            theme.ui(picker_colours::DETAIL_BRIGHT)
        };

        let prev_w = UnicodeWidthStr::width(PREV_BUTTON) as u16;
        let next_w = UnicodeWidthStr::width(NEXT_BUTTON) as u16;
        let show_buttons = inner.width >= prev_w + next_w + 3 + 10;
        let mut count_max = inner.width;
        if show_buttons {
            let next_x = inner.x + inner.width - 1 - next_w;
            let prev_x = next_x.saturating_sub(1 + prev_w);
            let prev_rect = Rect {
                x: prev_x,
                y: controls_y,
                width: prev_w,
                height: 1,
            };
            let next_rect = Rect {
                x: next_x,
                y: controls_y,
                width: next_w,
                height: 1,
            };
            popup.last_prev = prev_rect;
            popup.last_next = next_rect;
            count_max = prev_x.saturating_sub(inner.x).saturating_sub(1);
            let enabled = !matches.is_empty();
            for (rect, text) in [(prev_rect, PREV_BUTTON), (next_rect, NEXT_BUTTON)] {
                let hovered = enabled && crate::widgets::hover::contains(rect, pointer);
                if hovered {
                    buf.set_style(
                        clipped(rect, buf),
                        Style::default().bg(crate::widgets::hover::hover_bg(theme)),
                    );
                }
                paint_line(
                    buf,
                    rect,
                    Line::from(Span::styled(
                        text.to_string(),
                        Style::default().fg(if enabled {
                            theme.ui(picker_colours::TEXT)
                        } else {
                            theme.ui(picker_colours::DIM)
                        }),
                    )),
                );
            }
        }
        if count_max > 0 {
            let count_shown =
                crate::widgets::commit_filter::ellipsize(&count_text, usize::from(count_max));
            paint_limited(
                buf,
                controls_rect,
                count_max,
                Line::from(Span::styled(count_shown, Style::default().fg(count_color))),
            );
        }
    }

    // --- 分隔线 ---
    let sep_y = controls_y.saturating_add(1);
    if sep_y < hint_y {
        paint_line(
            buf,
            Rect {
                x: inner.x,
                y: sep_y,
                width: inner.width,
                height: 1,
            },
            Line::from(Span::styled(
                "─".repeat(usize::from(inner.width)),
                Style::default().fg(theme.ui(Color::Rgb(0x3b, 0x42, 0x52))),
            )),
        );
    }

    // --- 匹配列表 ---
    let list_top = sep_y.saturating_add(1);
    let list_h = hint_y.saturating_sub(list_top).min(LIST_ROWS);
    if list_h > 0 {
        let visible = usize::from(list_h);
        if matches.is_empty() {
            popup.selected = 0;
            popup.scroll = 0;
        } else {
            popup.selected = popup.selected.min(matches.len() - 1);
            if popup.selected >= popup.scroll + visible {
                popup.scroll = popup.selected + 1 - visible;
            }
            if popup.selected < popup.scroll {
                popup.scroll = popup.selected;
            }
            popup.scroll = popup.scroll.min(matches.len().saturating_sub(visible));
        }
        let mut list_w = inner.width;
        let bar = if !matches.is_empty() && matches.len() > visible && list_w > 4 {
            list_w = list_w.saturating_sub(1);
            scrollbar::vertical_metrics(
                Rect {
                    x: inner.x + inner.width.saturating_sub(1),
                    y: list_top,
                    width: 1,
                    height: list_h,
                },
                matches.len(),
                visible,
                popup.scroll,
            )
        } else {
            None
        };
        popup.last_list = Rect {
            x: inner.x,
            y: list_top,
            width: list_w,
            height: list_h,
        };
        if matches.is_empty() {
            let hint = if query_is_blank(&popup.query) {
                EMPTY_QUERY_HINT
            } else {
                NO_MATCH_HINT
            };
            paint_line(
                buf,
                Rect {
                    x: inner.x,
                    y: list_top,
                    width: inner.width,
                    height: 1,
                },
                Line::from(Span::styled(
                    format!("  {hint}"),
                    Style::default().fg(theme.ui(picker_colours::DIM)),
                )),
            );
        } else {
            // Find Commit 列表的时间列与 COMMITS 行保持一致：按北京时间显示
            // 日期（当年 `M/D`，非当年 `YYYY/M/D`）。
            let date_now = crate::git::current_unix_seconds();
            for row in 0..visible {
                let y = list_top + row as u16;
                if y >= list_top.saturating_add(list_h) {
                    break;
                }
                let idx = popup.scroll + row;
                let Some(&commit_index) = matches.get(idx) else {
                    break;
                };
                let Some(commit) = graph.commit_row(commit_index) else {
                    break;
                };
                let row_rect = Rect {
                    x: inner.x,
                    y,
                    width: list_w,
                    height: 1,
                };
                let is_selected = popup.selected == idx;
                let hovered = !is_selected && crate::widgets::hover::contains(row_rect, pointer);
                if is_selected {
                    buf.set_style(
                        clipped(row_rect, buf),
                        Style::default().bg(selection_bg).fg(theme.ui(Color::White)),
                    );
                } else if hovered {
                    buf.set_style(
                        clipped(row_rect, buf),
                        Style::default().bg(crate::widgets::hover::hover_bg(theme)),
                    );
                }
                let row_w = usize::from(list_w);
                let hash_w = UnicodeWidthStr::width(commit.short_hash.as_str());
                let base_w = 1 + hash_w + 2;
                let date = crate::git::commit_date_label(commit.timestamp, date_now);
                let date_w = UnicodeWidthStr::width(date.as_str());
                let show_date = row_w >= base_w + date_w + 2 + 4;
                let reserved = if show_date { date_w + 2 } else { 0 };
                let summary_max = row_w.saturating_sub(base_w + reserved);
                let summary_color = if is_selected {
                    theme.ui(Color::White)
                } else {
                    theme.ui(picker_colours::TEXT)
                };
                let hash_color = if is_selected {
                    theme.ui(Color::White)
                } else {
                    theme.ui(picker_colours::DETAIL_BRIGHT)
                };
                let mut spans: Vec<Span<'static>> = Vec::new();
                if is_selected {
                    spans.push(Span::styled("▌", Style::default().fg(theme.accent())));
                } else {
                    spans.push(Span::raw(" "));
                }
                spans.push(Span::styled(
                    commit.short_hash.clone(),
                    Style::default().fg(hash_color),
                ));
                spans.push(Span::raw("  "));
                if summary_max > 0 {
                    spans.push(Span::styled(
                        crate::widgets::commit_filter::ellipsize(&commit.summary, summary_max),
                        Style::default().fg(summary_color),
                    ));
                }
                if show_date {
                    let used: usize = spans
                        .iter()
                        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                        .sum();
                    let pad = row_w.saturating_sub(used + date_w);
                    spans.push(Span::raw(" ".repeat(pad)));
                    spans.push(Span::styled(
                        date,
                        Style::default().fg(if is_selected {
                            theme.ui(Color::White)
                        } else {
                            theme.ui(picker_colours::DIM)
                        }),
                    ));
                }
                paint_line(buf, row_rect, Line::from(spans));
            }
        }
        if let Some(metrics) = bar {
            popup.last_scrollbar = metrics.area;
            scrollbar::render_vertical_on_chrome(buf, metrics, true, theme);
        }
    }

    // --- 底部快捷键提示 ---
    if hint_y >= inner.y {
        let hint_shown = crate::widgets::commit_filter::ellipsize(HINT, usize::from(inner.width));
        paint_line(
            buf,
            Rect {
                x: inner.x,
                y: hint_y,
                width: inner.width,
                height: 1,
            },
            Line::from(Span::styled(
                hint_shown,
                Style::default().fg(theme.ui(picker_colours::DIM)),
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{GraphCommit, layout_graph};

    fn commit(hash: &str, short: &str, summary: &str, age_secs: i64) -> GraphCommit {
        GraphCommit {
            hash: hash.to_string(),
            short_hash: short.to_string(),
            parents: Vec::new(),
            refs: Vec::new(),
            summary: summary.to_string(),
            author: "tester".to_string(),
            timestamp: crate::git::current_unix_seconds() - age_secs,
            age_secs,
        }
    }

    fn panel(commits: Vec<GraphCommit>) -> CommitGraphPanel {
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(commits));
        p
    }

    fn screen_rows(buf: &Buffer, height: u16, width: u16) -> Vec<String> {
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    fn render(
        popup: &mut CommitFindPopup,
        graph: &CommitGraphPanel,
        rect: Rect,
        theme: crate::theme::Theme,
    ) -> Buffer {
        let matches = graph.find_matches(&popup.query);
        let mut buf = Buffer::empty(rect);
        render_commit_find(popup, graph, &matches, rect, &mut buf, theme, None);
        buf
    }

    #[test]
    fn empty_query_renders_title_placeholder_buttons_and_hints() {
        for theme in [
            crate::theme::Theme::default_theme(),
            crate::theme::Theme::BLACK,
        ] {
            let graph = panel(vec![commit(
                "aa00000000000000000000000000000000000000",
                "aa00000",
                "alpha",
                3600,
            )]);
            let mut popup = CommitFindPopup::new();
            let rect = Rect {
                x: 0,
                y: 0,
                width: POPUP_WIDTH,
                height: POPUP_HEIGHT,
            };
            let buf = render(&mut popup, &graph, rect, theme);
            let text = screen_rows(&buf, rect.height, rect.width).join("\n");
            assert!(text.contains("Find Commit"), "got:\n{text}");
            assert!(text.contains("Commit hash or message..."), "got:\n{text}");
            assert!(
                text.contains("Type a commit hash or message"),
                "got:\n{text}"
            );
            assert!(text.contains("↑ Prev"), "got:\n{text}");
            assert!(text.contains("↓ Next"), "got:\n{text}");
            assert!(text.contains("Enter next"), "got:\n{text}");
            assert!(text.contains("Esc close"), "got:\n{text}");
            assert_eq!(popup.last_rect, rect);
            assert_eq!(popup.last_list.height, LIST_ROWS);
            assert_eq!(popup.last_prev.width, 6);
            assert_eq!(popup.last_next.width, 6);
            assert_eq!(popup.last_input.height, 1);
            assert!(popup.last_input.width > 0);
            assert!(popup.click_prev(popup.last_prev.x + 1, popup.last_prev.y));
            assert!(popup.click_next(popup.last_next.x + 1, popup.last_next.y));
            assert!(!popup.click_prev(popup.last_next.x + 1, popup.last_next.y));
            assert_eq!(
                popup.row_at(popup.last_list.x + 1, popup.last_list.y, 1),
                Some(0)
            );
            assert_eq!(
                popup.row_at(popup.last_list.x + 1, popup.last_list.y, 0),
                None
            );
        }
    }

    #[test]
    fn matches_render_count_list_scroll_and_click_mapping() {
        let mut commits = Vec::new();
        for i in 0..8 {
            commits.push(commit(
                &format!("aa{i:038}"),
                &format!("aa{i:05}"),
                &format!("match {i}"),
                2 * 3600 + i as i64 * 60,
            ));
        }
        commits.push(commit(
            "bb00000000000000000000000000000000000000",
            "bb00000",
            "not a match",
            3600,
        ));
        let graph = panel(commits);
        let mut popup = CommitFindPopup::new();
        for c in "aa".chars() {
            popup.push_char(c);
        }
        let matches = graph.find_matches(&popup.query);
        assert_eq!(matches.len(), 8);
        let rect = Rect {
            x: 0,
            y: 0,
            width: POPUP_WIDTH,
            height: POPUP_HEIGHT,
        };
        let theme = crate::theme::Theme::default_theme();
        let buf = render(&mut popup, &graph, rect, theme);
        let text = screen_rows(&buf, rect.height, rect.width).join("\n");
        assert!(text.contains("1 / 8 matches"), "got:\n{text}");
        assert!(text.contains("aa00000"), "got:\n{text}");
        assert!(text.contains("match 0"), "got:\n{text}");
        let now = crate::git::current_unix_seconds();
        assert!(
            text.contains(&crate::git::commit_date_label(now - 2 * 3600, now)),
            "匹配列表应显示北京时间日期：\n{text}"
        );
        assert!(!text.contains("ago"), "匹配列表不应再显示 ago：\n{text}");
        assert!(text.contains('▌'), "选中匹配应有标记：\n{text}");
        assert!(!text.contains("not a match"));
        let list = popup.last_list;
        assert_eq!(list.height, LIST_ROWS);
        assert_eq!(popup.row_at(list.x + 1, list.y + 1, matches.len()), Some(1));
        assert_eq!(popup.row_at(list.x + 1, list.y + 5, matches.len()), Some(5));
        assert_eq!(popup.row_at(list.x + 1, list.y + 6, matches.len()), None);
        assert_eq!(
            popup.row_at(list.x + list.width + 2, list.y, matches.len()),
            None
        );
        assert_eq!(popup.row_at(list.x + 1, list.y + 1, 1), None);

        // 选中第 8 个匹配：滚动到第 3 个开始，滚动条出现，计数同步。
        popup.selected = 99;
        popup.scroll = 0;
        let buf = render(&mut popup, &graph, rect, theme);
        assert_eq!(popup.selected, 7, "越界选中被夹回最后一个匹配");
        assert_eq!(popup.scroll, 2, "滚动后仍能完整显示选中行");
        assert!(popup.last_scrollbar.height > 0);
        let text = screen_rows(&buf, rect.height, rect.width).join("\n");
        assert!(text.contains("8 / 8 matches"), "got:\n{text}");
        assert!(text.contains("aa00007"), "got:\n{text}");
        assert!(text.contains("match 7"), "got:\n{text}");

        // 无匹配时 selected/scroll 归零，并显示空状态。
        popup.query = "zz".to_string();
        popup.cursor = 2;
        popup.selected = 5;
        popup.scroll = 3;
        let buf = render(&mut popup, &graph, rect, theme);
        assert_eq!(popup.selected, 0);
        assert_eq!(popup.scroll, 0);
        let text = screen_rows(&buf, rect.height, rect.width).join("\n");
        assert!(text.contains("No matching commits"), "got:\n{text}");
        assert!(
            !text.contains("matches"),
            "无匹配不显示 x / y 计数：\n{text}"
        );
    }

    #[test]
    fn query_editing_cursor_and_blank_detection() {
        let mut popup = CommitFindPopup::new();
        assert!(query_is_blank(&popup.query));
        popup.push_char('a');
        popup.push_char('b');
        assert_eq!((popup.query.as_str(), popup.cursor), ("ab", 2));
        popup.move_cursor_left();
        assert_eq!(popup.cursor, 1);
        popup.push_char('x');
        assert_eq!((popup.query.as_str(), popup.cursor), ("axb", 2));
        popup.move_cursor_home();
        assert_eq!(popup.cursor, 0);
        popup.move_cursor_left();
        assert_eq!(popup.cursor, 0);
        assert!(!popup.pop_char());
        popup.move_cursor_end();
        assert_eq!(popup.cursor, 3);
        popup.move_cursor_right();
        assert_eq!(popup.cursor, 3);
        assert!(popup.pop_char());
        assert_eq!(popup.query, "ax");
        popup.move_cursor_left();
        assert!(popup.delete_char());
        assert_eq!((popup.query.as_str(), popup.cursor), ("a", 1));
        assert!(!popup.delete_char());
        popup.reset_after_query_change();
        assert_eq!((popup.selected, popup.scroll), (0, 0));

        assert!(query_is_blank(""));
        assert!(query_is_blank("   "));
        assert!(query_is_blank("#"));
        assert!(query_is_blank("  #  "));
        assert!(!query_is_blank("a"));
        assert!(!query_is_blank(" #a "));
    }

    #[test]
    fn paste_str_inserts_at_cursor_and_drops_control_chars() {
        let mut popup = CommitFindPopup::new();
        assert!(!popup.push_str(""), "空文本不应改查询");
        assert!(!popup.push_str("\n\t\r"), "纯控制字符不应改查询");
        assert_eq!((popup.query.as_str(), popup.cursor), ("", 0));
        assert!(popup.push_str("ab\ncd\t"));
        assert_eq!((popup.query.as_str(), popup.cursor), ("abcd", 4));
        popup.move_cursor_left();
        popup.move_cursor_left();
        assert!(popup.push_str("X\r\nY"));
        assert_eq!((popup.query.as_str(), popup.cursor), ("abXYcd", 4));
    }

    #[test]
    fn small_rects_and_long_queries_render_without_panicking() {
        let graph = panel(
            (0..10)
                .map(|i| {
                    commit(
                        &format!("aa{i:038}"),
                        &format!("aa{i:05}"),
                        &format!("long summary number {i} with words"),
                        3600,
                    )
                })
                .collect(),
        );
        let mut popup = CommitFindPopup::new();
        popup.query = "a".repeat(200);
        popup.cursor = popup.query.chars().count();
        popup.push_char('a');
        assert_eq!(popup.cursor, 201);
        popup.reset_after_query_change();

        // 小于最小尺寸：只记录 last_rect，所有命中区保持空。
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 7,
            height: 5,
        };
        let mut tiny_buf = Buffer::empty(tiny);
        let matches = graph.find_matches(&popup.query);
        render_commit_find(
            &mut popup,
            &graph,
            &matches,
            tiny,
            &mut tiny_buf,
            crate::theme::Theme::default_theme(),
            None,
        );
        assert_eq!(popup.last_rect, tiny);
        assert_eq!(popup.last_list, Rect::default());
        assert_eq!(popup.last_prev, Rect::default());

        for (width, height) in [(24u16, 8u16), (40, 10), (POPUP_WIDTH, POPUP_HEIGHT)] {
            let rect = Rect {
                x: 0,
                y: 0,
                width,
                height,
            };
            popup.query = "aa".to_string();
            popup.cursor = 2;
            popup.selected = 9;
            let buf = render(&mut popup, &graph, rect, crate::theme::Theme::BLACK);
            let rows = screen_rows(&buf, rect.height, rect.width);
            assert_eq!(rows.len(), usize::from(rect.height));
            assert!(rows.iter().any(|line| line.contains("Find Commit")));
        }

        // input_spans 对超长查询保持窗口宽度，不产生超过给定宽度的文本。
        let theme = crate::theme::Theme::default_theme();
        let long = "a".repeat(200);
        let spans = input_spans(&long, 200, 12, theme);
        let width: usize = spans
            .iter()
            .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
            .sum();
        assert!(width <= 12, "输入行可见文本应限制在 12 列内：{spans:?}");
    }
}
