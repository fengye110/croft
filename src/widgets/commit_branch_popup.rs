//! COMMITS 图 j/k 分支跳转弹窗：当前提交处于 merge 节点（较早方向存在多个
//! 父提交）或分叉节点（较新方向存在多个子提交）时，按图谱 lane 从左到右的
//! 顺序列出候选分支，供用户用 j/k、方向键或鼠标选择要前往的目标提交。
//!
//! 候选本身由 [`crate::widgets::commit_graph::CommitGraphPanel`] 计算；这里只
//! 负责弹窗绘制、选中高亮与命中区域。确认跳转由 App 层按候选 hash 在图中
//! 重新定位并居中，弹窗打开期间后台刷新也不会导致跳错行。

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use crate::git::GraphCommit;
use crate::widgets::commit_filter::ellipsize;
use crate::widgets::commit_graph::{CommitNavTarget, badge_of, lane_color};
use crate::widgets::picker_colours;

/// 弹窗宽度（窄终端会被夹到屏幕宽度）。
pub const POPUP_WIDTH: u16 = 78;
/// 每个分支卡片占用的行数：上边框 + 两行内容 + 下边框。
pub const CHOICE_HEIGHT: u16 = 4;
/// 列表最多同时显示的候选数量；更多候选通过滚动窗口查看（与设计图一致）。
pub const MAX_VISIBLE_CHOICES: usize = 5;
/// 列表之外的固定行数：上下边框 2 + 标题 1 + 两行副标题 2 + 空行 1 +
/// 列表后空行 1 + 底部提示与按钮 1。
const OVERHEAD_ROWS: u16 = 8;
/// 底部快捷键提示文案。
pub const HINT: &str = "j / k 或方向键切换 · Enter 确认 · Esc 取消 · 可鼠标点击";
const CONFIRM_LABEL: &str = " 确认跳转 ";
const CANCEL_LABEL: &str = " 取消 ";
/// 标题前的分支图标（通用单宽字符，不依赖 Nerd Font 私有区）。
const BRANCH_ICON: char = '⎇';

/// 分支选择弹窗状态。
pub struct CommitBranchPopup {
    /// `true` 为较早方向（j，merge 节点的父分支），`false` 为较新方向（k，
    /// 分叉节点的子分支）。
    pub older: bool,
    pub current_short: String,
    pub current_summary: String,
    /// 候选分支（复用 COMMITS 图邻接计算的 [`CommitNavTarget`]）。
    pub choices: Vec<CommitNavTarget>,
    pub selected: usize,
    pub scroll: usize,
    pub last_rect: Rect,
    /// 可见卡片 `(候选下标, 屏幕矩形)`，供鼠标点击命中。
    pub last_choice_rects: Vec<(usize, Rect)>,
    pub last_cancel: Rect,
    pub last_confirm: Rect,
    pub last_scrollbar: Rect,
}

impl CommitBranchPopup {
    pub fn new(current: &GraphCommit, older: bool, choices: Vec<CommitNavTarget>) -> Self {
        Self {
            older,
            current_short: current.short_hash.clone(),
            current_summary: current.summary.clone(),
            choices,
            selected: 0,
            scroll: 0,
            last_rect: Rect::default(),
            last_choice_rects: Vec::new(),
            last_cancel: Rect::default(),
            last_confirm: Rect::default(),
            last_scrollbar: Rect::default(),
        }
    }

    /// 弹窗标题：较早方向是 merge 节点，较新方向是分叉节点。
    pub fn title(&self) -> &'static str {
        if self.older {
            "选择要前往的分支（Merge 节点）"
        } else {
            "选择要前往的分支（分叉节点）"
        }
    }

    /// 上下移动选中的候选，首尾循环。
    pub fn move_selection(&mut self, delta: isize) {
        if self.choices.is_empty() {
            return;
        }
        let count = self.choices.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(count) as usize;
    }

    pub fn selected_choice(&self) -> Option<&CommitNavTarget> {
        self.choices.get(self.selected)
    }

    /// 鼠标落在哪个可见候选卡片上，返回候选下标。
    pub fn choice_at(&self, x: u16, y: u16) -> Option<usize> {
        self.last_choice_rects
            .iter()
            .find(|(_, rect)| crate::widgets::hover::contains(*rect, Some((x, y))))
            .map(|(idx, _)| *idx)
    }

    pub fn click_confirm(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.last_confirm, Some((x, y)))
    }

    pub fn click_cancel(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.last_cancel, Some((x, y)))
    }
}

fn visible_choices_for_height(height: u16, count: usize) -> usize {
    let max_by_height = (height.saturating_sub(OVERHEAD_ROWS) / CHOICE_HEIGHT).max(1) as usize;
    count.min(MAX_VISIBLE_CHOICES).min(max_by_height).max(1)
}

/// 按屏幕尺寸与候选数计算弹窗宽高。
pub fn popup_size(full: Rect, choice_count: usize) -> (u16, u16) {
    let width = POPUP_WIDTH.min(full.width);
    let visible = visible_choices_for_height(full.height, choice_count);
    let height = (visible as u16)
        .saturating_mul(CHOICE_HEIGHT)
        .saturating_add(OVERHEAD_ROWS)
        .min(full.height);
    (width, height)
}

/// 计算水平与垂直都居中的弹窗矩形。
pub fn popup_rect(full: Rect, choice_count: usize) -> Rect {
    let (width, height) = popup_size(full, choice_count);
    Rect {
        x: full.x + full.width.saturating_sub(width) / 2,
        y: full.y + full.height.saturating_sub(height) / 2,
        width,
        height,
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

/// 候选项卡片的分支徽章：复用 COMMITS 图的 [`badge_of`] 解析 `HEAD -> ` /
/// `tag: ` 前缀并取首个非 tag 的 ref；卡片宽度有限只展示一个徽章，COMMITS
/// 图行仍逐条显示全部 refs。
fn branch_badge(commit: &GraphCommit) -> Option<&str> {
    commit.refs.iter().find_map(|decoration| {
        let (name, is_tag, _) = badge_of(decoration);
        (!is_tag).then_some(name)
    })
}

/// 绘制分支选择弹窗。`rect` 是已经按屏幕尺寸计算好的居中弹窗矩形。
pub fn render_commit_branch_popup(
    popup: &mut CommitBranchPopup,
    rect: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
) {
    popup.last_rect = rect;
    popup.last_choice_rects.clear();
    popup.last_cancel = Rect::default();
    popup.last_confirm = Rect::default();
    popup.last_scrollbar = Rect::default();
    if rect.width < 12 || rect.height < OVERHEAD_ROWS + CHOICE_HEIGHT {
        return;
    }

    let body_bg = theme.ui(picker_colours::BODY);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.ui(picker_colours::BORDER)))
        .style(Style::default().bg(body_bg));
    Widget::render(Clear, rect, buf);
    let inner = block.inner(rect);
    Widget::render(block, rect, buf);
    if theme.framed_overlays() {
        crate::widgets::surface::paint_overlay_frame(buf, rect, theme);
    }
    if inner.width < 8 || inner.height == 0 {
        return;
    }

    let white = theme.ui(Color::Rgb(0xff, 0xff, 0xff));
    let dim = theme.ui(picker_colours::DIM);
    let text = theme.ui(picker_colours::TEXT);
    let detail = theme.ui(picker_colours::DETAIL_BRIGHT);
    let selection_bg = if theme.gradient() {
        let (r, g, b) = crate::gradient::POPUP_SEL_BG;
        Color::Rgb(r, g, b)
    } else {
        theme.ui(picker_colours::SELECTION)
    };
    let badge_bg = theme.ui(Color::Rgb(0x24, 0x28, 0x31));

    // 标题行：分支图标 + 标题。
    let title_room = usize::from(inner.width.saturating_sub(2));
    paint_line(
        buf,
        Rect {
            x: inner.x,
            y: inner.y,
            width: inner.width,
            height: 1,
        },
        Line::from(vec![
            Span::styled(
                format!("{BRANCH_ICON} "),
                Style::default()
                    .fg(theme.accent())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                ellipsize(popup.title(), title_room),
                Style::default().fg(white).add_modifier(Modifier::BOLD),
            ),
        ]),
    );

    // 副标题第一行：当前提交短 hash 与提交摘要。
    let label = "当前提交 ";
    let sep = " · ";
    let prefix_w = UnicodeWidthStr::width(label)
        + UnicodeWidthStr::width(popup.current_short.as_str())
        + UnicodeWidthStr::width(sep);
    let summary_room = usize::from(inner.width).saturating_sub(prefix_w);
    let mut sub1 = vec![
        Span::styled(label, Style::default().fg(dim)),
        Span::styled(
            popup.current_short.clone(),
            Style::default().fg(detail).add_modifier(Modifier::BOLD),
        ),
    ];
    if summary_room >= 2 {
        sub1.push(Span::styled(sep, Style::default().fg(dim)));
        sub1.push(Span::styled(
            ellipsize(&popup.current_summary, summary_room),
            Style::default().fg(text),
        ));
    }
    paint_line(
        buf,
        Rect {
            x: inner.x,
            y: inner.y + 1,
            width: inner.width,
            height: 1,
        },
        Line::from(sub1),
    );

    // 副标题第二行：方向与候选数量。
    let direction = if popup.older { "较早" } else { "较新" };
    let sub2 = format!(
        "{direction}方向 · 共 {} 条分支（按图谱从左到右排列）",
        popup.choices.len()
    );
    paint_line(
        buf,
        Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: 1,
        },
        Line::from(Span::styled(
            ellipsize(&sub2, usize::from(inner.width)),
            Style::default().fg(dim),
        )),
    );

    // 列表区域：每个候选一张两行内容卡片，按需滚动。
    let list_top = inner.y + 4;
    let bottom = inner.y + inner.height;
    let list_avail = bottom.saturating_sub(list_top + 2);
    let mut visible = visible_choices_for_height(rect.height, popup.choices.len());
    if list_avail < CHOICE_HEIGHT {
        visible = 0;
    } else {
        visible = visible.min(usize::from(list_avail / CHOICE_HEIGHT));
    }
    let list_h = (visible as u16)
        .saturating_mul(CHOICE_HEIGHT)
        .min(list_avail);
    let count = popup.choices.len();
    let has_scrollbar = count > visible;
    let list_w = inner.width.saturating_sub(u16::from(has_scrollbar));
    if count > 0 && visible > 0 {
        let selected = popup.selected.min(count - 1);
        let max_scroll = count.saturating_sub(visible);
        if selected < popup.scroll {
            popup.scroll = selected;
        }
        if selected >= popup.scroll + visible {
            popup.scroll = selected + 1 - visible;
        }
        popup.scroll = popup.scroll.min(max_scroll);

        for slot in 0..visible {
            let idx = popup.scroll + slot;
            let Some(choice) = popup.choices.get(idx) else {
                break;
            };
            let y = list_top + slot as u16 * CHOICE_HEIGHT;
            let card = Rect {
                x: inner.x,
                y,
                width: list_w,
                height: CHOICE_HEIGHT,
            };
            popup.last_choice_rects.push((idx, card));
            if card.width < 4 {
                continue;
            }
            let is_selected = idx == selected;
            let hovered = !is_selected && crate::widgets::hover::contains(card, pointer);
            let lane = lane_color(choice.lane);
            let border_color = if is_selected {
                lane
            } else {
                theme.ui(Color::Rgb(0x3b, 0x42, 0x52))
            };
            let card_bg = if is_selected {
                selection_bg
            } else if hovered {
                crate::widgets::hover::hover_bg(theme)
            } else {
                body_bg
            };
            let border_style = Style::default().fg(border_color).bg(body_bg);

            // 圆角卡片边框。
            let horiz = "─".repeat(usize::from(card.width.saturating_sub(2)));
            buf.set_string(card.x, y, format!("╭{horiz}╮"), border_style);
            for row_y in [y + 1, y + 2] {
                buf.set_string(card.x, row_y, "│", border_style);
                buf.set_string(card.x + card.width - 1, row_y, "│", border_style);
            }
            buf.set_string(
                card.x,
                y + CHOICE_HEIGHT - 1,
                format!("╰{horiz}╯"),
                border_style,
            );
            let inner_w = card.width.saturating_sub(2);
            buf.set_style(
                Rect {
                    x: card.x + 1,
                    y: y + 1,
                    width: inner_w,
                    height: 2,
                },
                Style::default().bg(card_bg),
            );

            // 第一行：lane 色条与圆点、序号、短 hash、主父标记与分支徽章。
            let strong = if is_selected { white } else { text };
            let reserve_right = if is_selected && inner_w > 2 { 2 } else { 0 };
            let row1_w = inner_w.saturating_sub(reserve_right);
            let mut spans: Vec<Span> = vec![
                Span::styled("▌ ", Style::default().fg(lane).bg(card_bg)),
                Span::styled("● ", Style::default().fg(lane).bg(card_bg)),
                Span::styled(
                    format!("第 {} 个分支 ", idx + 1),
                    Style::default()
                        .fg(strong)
                        .bg(card_bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    choice.commit.short_hash.clone(),
                    Style::default().fg(detail).bg(card_bg),
                ),
            ];
            let used: usize = spans
                .iter()
                .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                .sum();
            let mut remaining = usize::from(row1_w).saturating_sub(used);
            if choice.is_first_parent && remaining >= 10 {
                spans.push(Span::styled(
                    " 主父提交 ",
                    Style::default()
                        .fg(if is_selected { white } else { dim })
                        .bg(badge_bg),
                ));
                remaining = remaining.saturating_sub(10);
            }
            if let Some(name) = branch_badge(&choice.commit)
                && remaining >= 6
            {
                // 空一格后放带细边框的分支名徽章；超宽时以省略号截断。
                let name_room = remaining.saturating_sub(3);
                let shown = ellipsize(name, name_room);
                spans.push(Span::raw(" "));
                spans.push(Span::styled(
                    format!("▏{shown}▕"),
                    Style::default().fg(theme.accent()).bg(badge_bg),
                ));
            }
            paint_line(
                buf,
                Rect {
                    x: card.x + 1,
                    y: y + 1,
                    width: row1_w,
                    height: 1,
                },
                Line::from(spans),
            );
            if is_selected {
                buf.set_string(
                    card.x + card.width - 2,
                    y + 1,
                    "✓",
                    Style::default()
                        .fg(lane)
                        .bg(card_bg)
                        .add_modifier(Modifier::BOLD),
                );
            }

            // 第二行：提交摘要与右对齐作者。
            let author = choice.commit.author.trim();
            let row2_w = usize::from(inner_w.saturating_sub(4));
            let author_w = UnicodeWidthStr::width(author);
            let mut row2: Vec<Span> =
                vec![Span::styled("▌   ", Style::default().fg(lane).bg(card_bg))];
            if row2_w > 0 {
                if author_w > 0 && row2_w >= author_w + 6 {
                    let summary_room = row2_w - author_w - 1;
                    let summary = ellipsize(choice.commit.summary.trim(), summary_room);
                    let used2 = UnicodeWidthStr::width(summary.as_str());
                    row2.push(Span::styled(
                        summary,
                        Style::default().fg(strong).bg(card_bg),
                    ));
                    let pad = row2_w.saturating_sub(used2 + author_w + 1);
                    row2.push(Span::styled(
                        " ".repeat(pad + 1),
                        Style::default().bg(card_bg),
                    ));
                    row2.push(Span::styled(
                        author.to_string(),
                        Style::default().fg(dim).bg(card_bg),
                    ));
                } else {
                    row2.push(Span::styled(
                        ellipsize(choice.commit.summary.trim(), row2_w),
                        Style::default().fg(strong).bg(card_bg),
                    ));
                }
            }
            paint_line(
                buf,
                Rect {
                    x: card.x + 1,
                    y: y + 2,
                    width: inner_w,
                    height: 1,
                },
                Line::from(row2),
            );
        }
    }

    // 列表滚动条：候选多于可见项时在列表最右侧画一条细轨道与滑块。
    if has_scrollbar && list_h > 0 {
        let bar_x = inner.x + inner.width - 1;
        let bar_rect = Rect {
            x: bar_x,
            y: list_top,
            width: 1,
            height: list_h,
        };
        popup.last_scrollbar = bar_rect;
        let track_style = Style::default()
            .fg(theme.ui(Color::Rgb(0x3b, 0x42, 0x52)))
            .bg(body_bg);
        for y in list_top..list_top + list_h {
            buf.set_string(bar_x, y, "│", track_style);
        }
        let thumb_h = ((list_h as usize * visible) / count.max(1)).max(1) as u16;
        let max_scroll = count.saturating_sub(visible);
        let thumb_off = if max_scroll > 0 {
            ((list_h.saturating_sub(thumb_h) as usize) * popup.scroll / max_scroll) as u16
        } else {
            0
        };
        for y in (list_top + thumb_off)..(list_top + thumb_off + thumb_h).min(list_top + list_h) {
            buf.set_string(
                bar_x,
                y,
                "█",
                Style::default().fg(theme.accent()).bg(body_bg),
            );
        }
    }

    // 底部：左侧按键提示，右侧取消 / 确认跳转按钮。
    let bottom_y = bottom.saturating_sub(1);
    buf.set_style(
        Rect {
            x: inner.x,
            y: bottom_y,
            width: inner.width,
            height: 1,
        },
        Style::default().bg(body_bg),
    );
    let confirm_w = UnicodeWidthStr::width(CONFIRM_LABEL) as u16;
    let cancel_w = UnicodeWidthStr::width(CANCEL_LABEL) as u16;
    let mut right = inner.x + inner.width;
    if inner.width >= confirm_w {
        let confirm_x = right - confirm_w;
        popup.last_confirm = Rect {
            x: confirm_x,
            y: bottom_y,
            width: confirm_w,
            height: 1,
        };
        buf.set_string(
            confirm_x,
            bottom_y,
            CONFIRM_LABEL,
            Style::default()
                .fg(theme.accent_contrast_fg())
                .bg(theme.accent())
                .add_modifier(Modifier::BOLD),
        );
        right = confirm_x;
    }
    if inner.width >= confirm_w + cancel_w + 1 {
        let cancel_x = right - 1 - cancel_w;
        popup.last_cancel = Rect {
            x: cancel_x,
            y: bottom_y,
            width: cancel_w,
            height: 1,
        };
        buf.set_string(
            cancel_x,
            bottom_y,
            CANCEL_LABEL,
            Style::default()
                .fg(detail)
                .bg(theme.ui(Color::Rgb(0x24, 0x28, 0x31))),
        );
        right = cancel_x;
    }
    let hint_room = usize::from(right.saturating_sub(inner.x).saturating_sub(1));
    if hint_room > 0 {
        paint_line(
            buf,
            Rect {
                x: inner.x,
                y: bottom_y,
                width: hint_room as u16,
                height: 1,
            },
            Line::from(Span::styled(
                ellipsize(HINT, hint_room),
                Style::default().fg(dim),
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, summary: &str, refs: &[&str]) -> GraphCommit {
        GraphCommit {
            hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            parents: Vec::new(),
            refs: refs.iter().map(|s| s.to_string()).collect(),
            summary: summary.to_string(),
            author: "Tester".to_string(),
            timestamp: crate::git::current_unix_seconds() - 3600,
            age_secs: 3600,
        }
    }

    fn choice(
        hash: &str,
        summary: &str,
        lane: usize,
        is_first_parent: bool,
        refs: &[&str],
    ) -> CommitNavTarget {
        CommitNavTarget {
            commit: commit(hash, summary, refs),
            lane,
            is_first_parent,
        }
    }

    fn buffer_text(buf: &Buffer) -> String {
        let area = buf.area;
        let mut out = String::new();
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn flat(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    fn card_has_symbol(buf: &Buffer, rect: Rect, symbol: &str) -> bool {
        let area = rect.intersection(buf.area);
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                if buf[(x, y)].symbol() == symbol {
                    return true;
                }
            }
        }
        false
    }

    fn card_lane_symbol_fg(buf: &Buffer, rect: Rect, symbol: &str) -> Option<Color> {
        let area = rect.intersection(buf.area);
        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                if buf[(x, y)].symbol() == symbol {
                    return Some(buf[(x, y)].fg);
                }
            }
        }
        None
    }

    #[test]
    fn popup_rect_is_centered_and_bounded_by_full_area() {
        let full = Rect {
            x: 10,
            y: 5,
            width: 120,
            height: 30,
        };
        let two = popup_rect(full, 2);
        assert_eq!(two.width, POPUP_WIDTH);
        assert_eq!(two.height, 2 * CHOICE_HEIGHT + 8);
        assert_eq!(two.x, 10 + (120 - POPUP_WIDTH) / 2, "水平居中");
        assert_eq!(two.y, 5 + (30 - two.height) / 2, "垂直居中");

        let six = popup_rect(full, 6);
        assert_eq!(
            six.height,
            MAX_VISIBLE_CHOICES as u16 * CHOICE_HEIGHT + 8,
            "超过 5 个候选时弹窗停在最大可见高度"
        );
        assert_eq!(six.y, 5 + (30 - six.height) / 2);

        let narrow = Rect {
            x: 3,
            y: 2,
            width: 40,
            height: 20,
        };
        assert_eq!(popup_size(narrow, 2).0, 40, "窄屏宽度夹到屏幕宽度");
    }

    #[test]
    fn popup_renders_merge_choices_with_commit_lane_colors_and_hits() {
        let theme = crate::theme::Theme::BLACK;
        let current = commit("m000001", "Merge feature", &[]);
        let choices = vec![
            choice("aaaaaaa", "Main work", 0, true, &[]),
            choice("bbbbbbb", "Feature work", 1, false, &["origin/feat"]),
        ];
        let mut popup = CommitBranchPopup::new(&current, true, choices);
        assert_eq!(popup.title(), "选择要前往的分支（Merge 节点）");
        let full = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 30,
        };
        let rect = popup_rect(full, 2);
        let mut buf = Buffer::empty(full);
        render_commit_branch_popup(&mut popup, rect, &mut buf, theme, None);

        let text = flat(&buffer_text(&buf));
        for needle in [
            "选择要前往的分支（Merge节点）",
            "当前提交m000001",
            "Mergefeature",
            "较早方向·共2条分支（按图谱从左到右排列）",
            "第1个分支",
            "主父提交",
            "aaaaaaa",
            "Mainwork",
            "第2个分支",
            "bbbbbbb",
            "origin/feat",
            "Featurework",
            "Tester",
            "确认跳转",
            "取消",
            "j/k或方向键切换",
        ] {
            assert!(
                text.contains(&flat(needle)),
                "弹窗缺少 {needle:?}：\n{text}"
            );
        }
        assert_eq!(popup.last_rect, rect);
        assert_eq!(popup.last_choice_rects.len(), 2);
        assert_ne!(popup.last_confirm, Rect::default());
        assert_ne!(popup.last_cancel, Rect::default());
        assert_eq!(popup.last_scrollbar, Rect::default(), "2 项不需要滚动条");

        let first_rect = popup.last_choice_rects[0].1;
        let second_rect = popup.last_choice_rects[1].1;
        assert_eq!(popup.last_choice_rects[0].0, 0);
        assert_eq!(popup.last_choice_rects[1].0, 1);
        assert!(card_has_symbol(&buf, first_rect, "✓"), "选中卡片应有 ✓");
        assert!(
            !card_has_symbol(&buf, second_rect, "✓"),
            "未选中卡片不应有 ✓"
        );

        // 卡片内的色条 `▌` 与圆点 `●` 使用 COMMITS 对应分支的 lane 颜色。
        assert_eq!(
            card_lane_symbol_fg(&buf, first_rect, "▌"),
            Some(lane_color(0))
        );
        assert_eq!(
            card_lane_symbol_fg(&buf, first_rect, "●"),
            Some(lane_color(0))
        );
        assert_eq!(
            card_lane_symbol_fg(&buf, second_rect, "▌"),
            Some(lane_color(1))
        );
        assert_eq!(
            card_lane_symbol_fg(&buf, second_rect, "●"),
            Some(lane_color(1))
        );
        // 选中卡片边框也跟随第 1 个分支的颜色；未选中卡片用暗色边框。
        assert_eq!(buf[(first_rect.x, first_rect.y)].symbol(), "╭");
        assert_eq!(buf[(first_rect.x, first_rect.y)].fg, lane_color(0));
        assert_eq!(buf[(second_rect.x, second_rect.y)].symbol(), "╭");
        assert_ne!(buf[(second_rect.x, second_rect.y)].fg, lane_color(1));

        // 命中区域：卡片、确认/取消按钮。
        assert_eq!(popup.choice_at(first_rect.x + 2, first_rect.y + 1), Some(0));
        assert_eq!(
            popup.choice_at(second_rect.x + 2, second_rect.y + 2),
            Some(1)
        );
        assert_eq!(popup.choice_at(rect.x, rect.y), None, "标题行不命中卡片");
        let c = popup.last_confirm;
        assert!(popup.click_confirm(c.x + c.width / 2, c.y));
        let x = popup.last_cancel;
        assert!(popup.click_cancel(x.x + x.width / 2, x.y));

        // 首尾循环移动；selected_choice 跟随。
        popup.move_selection(1);
        assert_eq!(popup.selected, 1);
        assert_eq!(popup.selected_choice().unwrap().commit.hash, "bbbbbbb");
        popup.move_selection(1);
        assert_eq!(popup.selected, 0, "向下循环回第一项");
        popup.move_selection(-1);
        assert_eq!(popup.selected, 1, "向上循环到最后一项");

        // 较新方向（分叉节点）标题与副标题，不带主父提交标签。
        popup.older = false;
        for c in &mut popup.choices {
            c.is_first_parent = false;
        }
        assert_eq!(popup.title(), "选择要前往的分支（分叉节点）");
        let mut fork = Buffer::empty(full);
        render_commit_branch_popup(&mut popup, rect, &mut fork, theme, None);
        let fork_text = flat(&buffer_text(&fork));
        assert!(fork_text.contains(&flat("选择要前往的分支（分叉节点）")));
        assert!(fork_text.contains(&flat("较新方向·共2条分支（按图谱从左到右排列）")));
        assert!(!fork_text.contains(&flat("主父提交")));
    }

    #[test]
    fn popup_scrolls_overflow_choices_and_clears_tiny_hits() {
        let theme = crate::theme::Theme::BLACK;
        let current = commit("c000000", "Root", &[]);
        let choices = (0..6)
            .map(|i| choice(&format!("b{i:06}"), &format!("branch {i}"), i, false, &[]))
            .collect();
        let mut popup = CommitBranchPopup::new(&current, false, choices);
        let full = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 40,
        };
        let rect = popup_rect(full, 6);
        assert_eq!(rect.height, 5 * CHOICE_HEIGHT + 8);
        let mut buf = Buffer::empty(full);
        render_commit_branch_popup(&mut popup, rect, &mut buf, theme, None);

        assert_eq!(popup.last_choice_rects.len(), 5);
        let text = flat(&buffer_text(&buf));
        assert!(text.contains(&flat("第 1 个分支")));
        assert!(text.contains(&flat("第 5 个分支")));
        assert!(!text.contains(&flat("第 6 个分支")), "第 6 项在滚动窗口外");
        assert!(text.contains("\u{2588}"), "溢出列表应画滚动条滑块");
        assert_ne!(popup.last_scrollbar, Rect::default());

        // 选中第 6 项再绘制：可见窗口向下滚动，第 1 项滚出、第 6 项出现。
        popup.selected = 5;
        let mut scrolled = Buffer::empty(full);
        render_commit_branch_popup(&mut popup, rect, &mut scrolled, theme, None);
        let text = flat(&buffer_text(&scrolled));
        assert!(text.contains(&flat("第 6 个分支")));
        assert!(!text.contains(&flat("第 1 个分支")));
        assert_eq!(popup.last_choice_rects[0].0, 1, "窗口从第 2 项开始");
        let first_visible = popup.last_choice_rects[0].1;
        assert_eq!(
            popup.choice_at(first_visible.x + 2, first_visible.y + 1),
            Some(1)
        );
        let last_rect = popup.last_choice_rects.last().unwrap().1;
        assert!(card_has_symbol(&scrolled, last_rect, "✓"), "第 6 项应选中");

        // 极小矩形：安全返回并清空所有命中区域。
        let tiny = Rect {
            x: 0,
            y: 0,
            width: 10,
            height: 6,
        };
        let mut tiny_buf = Buffer::empty(tiny);
        render_commit_branch_popup(&mut popup, tiny, &mut tiny_buf, theme, None);
        assert_eq!(popup.last_rect, tiny);
        assert!(popup.last_choice_rects.is_empty());
        assert_eq!(popup.last_confirm, Rect::default());
        assert_eq!(popup.last_cancel, Rect::default());
        assert_eq!(popup.last_scrollbar, Rect::default());
    }
}
