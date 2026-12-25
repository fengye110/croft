//! COMMITS Settings 弹层：图 2 中的四个提交图显示选项。
//!
//! 与分支过滤弹层共用 COMMITS 标题行的弹出入口；选项本身保存在 App 的
//! [`CommitGraphOptions`] 里，这里只负责绘制、键盘高亮与命中区域。

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

use crate::git::CommitGraphOptions;
use crate::widgets::picker_colours;

/// 四个设置项的顺序与图 2 一致。
pub const LABELS: [&str; 4] = [
    "Show Stashes",
    "Show Tags",
    "Include commits only mentioned by reflogs",
    "Only follow the first parent of commits",
];

/// `(i)` 提示对应的说明；前两项没有信息图标。
pub const INFOS: [Option<&str>; 4] = [
    None,
    None,
    Some("Include commits that only reflog entries mention."),
    Some(
        "Instead of following all parents of commits, only follow the first parent when discovering the commits to load.",
    ),
];

/// COMMITS Settings 弹层的标准宽度；窄终端下会被夹到屏幕宽度。
pub const POPUP_WIDTH: u16 = 58;

/// 底部快捷键提示行。
pub const HINT: &str = "↑↓ Ctrl+J/K  Space/Enter toggle  Esc close";

/// 弹层布局的固定行数份额：上下边框、选项列表、分隔线、说明与提示之间
/// 的空行、底部提示行。`popup_height`、渲染和测试统一基于这些常量计算，
/// 增删 `LABELS` 项时不会彼此失步。
const BORDER_ROWS: u16 = 2;
const LIST_ROWS: u16 = LABELS.len() as u16;
const SEP_ROWS: u16 = 1;
const GAP_ROWS: u16 = 1;
const HINT_ROWS: u16 = 1;

/// 按弹层宽度估算单条 `(i)` 说明折行后的行数（与渲染时的
/// `Paragraph::wrap` 使用同一套折行规则）。
fn info_line_count(info: &str, inner_width: u16) -> usize {
    Paragraph::new(format!("(i) {info}"))
        .wrap(Wrap { trim: false })
        .line_count(inner_width)
}

/// 给定弹层宽度，返回能完整显示最长 `(i)` 说明所需的标准弹层高度。
pub fn popup_height(width: u16) -> u16 {
    let inner_width = width.saturating_sub(2);
    let info_lines = INFOS
        .iter()
        .flatten()
        .map(|info| info_line_count(info, inner_width))
        .max()
        .unwrap_or(0)
        .max(1) as u16;
    BORDER_ROWS + LIST_ROWS + SEP_ROWS + info_lines + GAP_ROWS + HINT_ROWS
}

pub struct CommitSettingsPopup {
    pub selected: usize,
    pub last_rect: Rect,
    /// 四个选项行所在的区域，供鼠标点击映射到具体下标。
    pub last_list: Rect,
}

impl CommitSettingsPopup {
    pub fn new() -> Self {
        Self {
            selected: 0,
            last_rect: Rect::default(),
            last_list: Rect::default(),
        }
    }

    /// 上下移动高亮项，首尾循环。
    pub fn move_selection(&mut self, delta: isize) {
        let count = LABELS.len() as isize;
        let cur = self.selected as isize;
        self.selected = (cur + delta).rem_euclid(count) as usize;
    }

    pub fn row_at(&self, x: u16, y: u16) -> Option<usize> {
        let list = self.last_list;
        if list.width == 0
            || x < list.x
            || x >= list.x.saturating_add(list.width)
            || y < list.y
            || y >= list.y.saturating_add(list.height)
        {
            return None;
        }
        let idx = usize::from(y - list.y);
        (idx < LABELS.len()).then_some(idx)
    }
}

impl Default for CommitSettingsPopup {
    fn default() -> Self {
        Self::new()
    }
}

/// 设置项当前是否勾选。
pub fn setting_value(opts: &CommitGraphOptions, idx: usize) -> bool {
    match idx {
        0 => opts.show_stashes,
        1 => opts.show_tags,
        2 => opts.show_reflogs,
        3 => opts.first_parent,
        _ => false,
    }
}

/// 切换一个设置项。
pub fn toggle_setting(opts: &mut CommitGraphOptions, idx: usize) {
    match idx {
        0 => opts.show_stashes = !opts.show_stashes,
        1 => opts.show_tags = !opts.show_tags,
        2 => opts.show_reflogs = !opts.show_reflogs,
        3 => opts.first_parent = !opts.first_parent,
        _ => {}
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

/// 绘制 COMMITS Settings 弹层。
pub fn render_commit_settings(
    popup: &mut CommitSettingsPopup,
    opts: &CommitGraphOptions,
    rect: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
) {
    popup.last_rect = rect;
    popup.last_list = Rect::default();
    if rect.width < 8 || rect.height < 4 {
        return;
    }
    let title = Span::styled(
        " COMMITS Settings ",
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
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let selection_bg = if theme.gradient() {
        let (r, g, b) = crate::gradient::POPUP_SEL_BG;
        Color::Rgb(r, g, b)
    } else {
        theme.ui(picker_colours::SELECTION)
    };
    let bottom = inner.y + inner.height;
    let list_h = LIST_ROWS.min(inner.height);
    let list_rect = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: list_h,
    };
    popup.last_list = list_rect;
    for idx in 0..LABELS.len() {
        let y = inner.y + idx as u16;
        if y >= bottom {
            break;
        }
        let row = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        let is_selected = popup.selected == idx;
        let hovered = crate::widgets::hover::contains(row, pointer) && !is_selected;
        if is_selected {
            buf.set_style(
                clipped(row, buf),
                Style::default().bg(selection_bg).fg(theme.ui(Color::White)),
            );
        } else if hovered {
            buf.set_style(
                clipped(row, buf),
                Style::default().bg(crate::widgets::hover::hover_bg(theme)),
            );
        }
        let checked = setting_value(opts, idx);
        let label = LABELS[idx];
        let checkbox = if checked { "[✓]" } else { "[ ]" };
        let mut spans: Vec<Span<'static>> = Vec::new();
        if is_selected {
            spans.push(Span::styled("▌", Style::default().fg(theme.accent())));
        } else {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            checkbox,
            Style::default()
                .fg(if checked {
                    if is_selected {
                        theme.ui(Color::White)
                    } else {
                        theme.accent()
                    }
                } else {
                    theme.ui(picker_colours::DIM)
                })
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
        let has_info = INFOS[idx].is_some();
        let right_reserved = if has_info { 4usize } else { 0usize };
        let label_max = usize::from(inner.width)
            .saturating_sub(5)
            .saturating_sub(right_reserved);
        spans.push(Span::styled(
            crate::widgets::commit_filter::ellipsize(label, label_max),
            Style::default().fg(if is_selected {
                theme.ui(Color::White)
            } else {
                theme.ui(picker_colours::TEXT)
            }),
        ));
        if has_info {
            let used: usize = spans
                .iter()
                .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                .sum();
            let pad = usize::from(inner.width).saturating_sub(used + 3);
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(
                "(i)",
                Style::default().fg(if is_selected {
                    theme.ui(Color::White)
                } else {
                    theme.ui(picker_colours::DIM)
                }),
            ));
        }
        paint_line(buf, row, Line::from(spans));
    }

    // 分隔线、聚焦项说明和底部按键提示。
    let sep_y = inner.y + list_h;
    if sep_y < bottom {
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
    let info_y = sep_y + 1;
    let hint_y = bottom.saturating_sub(1);
    if info_y < bottom {
        if let Some(info) = INFOS[popup.selected] {
            // 图 3 的 first-parent 说明较长，说明区占满分隔线与底部提示行之间
            // 的全部可用行；弹层高度由 `popup_height` 按实际宽度推导，保证
            // 说明完整折行显示，不截断成省略号也不压到快捷键提示行。
            let info_h = hint_y.saturating_sub(info_y);
            if info_h > 0 {
                let rect = clipped(
                    Rect {
                        x: inner.x,
                        y: info_y,
                        width: inner.width,
                        height: info_h,
                    },
                    buf,
                );
                if rect.width > 0 && rect.height > 0 {
                    Widget::render(
                        Paragraph::new(Line::from(Span::styled(
                            format!("(i) {info}"),
                            Style::default().fg(theme.ui(picker_colours::DETAIL)),
                        )))
                        .wrap(Wrap { trim: false }),
                        rect,
                        buf,
                    );
                }
            }
        }
    }
    if hint_y > info_y {
        paint_line(
            buf,
            Rect {
                x: inner.x,
                y: hint_y,
                width: inner.width,
                height: 1,
            },
            Line::from(Span::styled(
                crate::widgets::commit_filter::ellipsize(HINT, usize::from(inner.width)),
                Style::default().fg(theme.ui(picker_colours::DIM)),
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// 去掉边框/空白并把折行合并成空格，便于匹配被自动换行的说明文本。
    fn flat_text(buf: &Buffer) -> String {
        buffer_text(buf)
            .chars()
            .map(|c| {
                if matches!(
                    c,
                    '│' | '┌' | '┐' | '└' | '┘' | '─' | '▏' | '▕' | '▌' | '▾' | '✓'
                ) {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn labels_and_infos_match_the_four_design_options() {
        assert_eq!(
            LABELS,
            [
                "Show Stashes",
                "Show Tags",
                "Include commits only mentioned by reflogs",
                "Only follow the first parent of commits",
            ]
        );
        assert_eq!(INFOS[0], None, "Show Stashes 没有 (i) 说明");
        assert_eq!(INFOS[1], None, "Show Tags 没有 (i) 说明");
        assert!(
            INFOS[2].unwrap().contains("reflog"),
            "reflogs 项的说明应解释 reflog 提交"
        );
        assert_eq!(
            INFOS[3],
            Some(
                "Instead of following all parents of commits, only follow the first parent when discovering the commits to load."
            ),
            "first-parent 项的 (i) 说明应与图 3 原文一致"
        );
    }

    #[test]
    fn setting_value_and_toggle_setting_cover_every_option() {
        let mut opts = CommitGraphOptions::default();
        assert_eq!(setting_value(&opts, 0), opts.show_stashes);
        assert!(setting_value(&opts, 0), "默认勾选 Show Stashes");
        assert!(setting_value(&opts, 1), "默认勾选 Show Tags");
        assert!(!setting_value(&opts, 2), "默认不勾选 reflogs");
        assert!(!setting_value(&opts, 3), "默认不勾选 first-parent");
        assert!(!setting_value(&opts, 4), "越界下标返回 false");
        let before = opts.clone();
        toggle_setting(&mut opts, 4);
        assert_eq!(opts, before, "越界下标切换不改变任何选项");

        for idx in 0..LABELS.len() {
            let before = opts.clone();
            toggle_setting(&mut opts, idx);
            assert_eq!(
                setting_value(&opts, idx),
                !setting_value(&before, idx),
                "第 {idx} 项应翻转"
            );
            // 其余项不受影响。
            for other in 0..LABELS.len() {
                if other != idx {
                    assert_eq!(
                        setting_value(&opts, other),
                        setting_value(&before, other),
                        "切换第 {idx} 项不应改变第 {other} 项"
                    );
                }
            }
            toggle_setting(&mut opts, idx);
            assert_eq!(opts, before, "再切一次恢复原值");
        }
    }

    #[test]
    fn move_selection_loops_at_both_ends() {
        let mut p = CommitSettingsPopup::new();
        assert_eq!(p.selected, 0);
        p.move_selection(-1);
        assert_eq!(p.selected, 3, "从第一项向上回绕到最后一项");
        p.move_selection(1);
        assert_eq!(p.selected, 0, "从最后一项向下回绕到第一项");
        p.move_selection(2);
        assert_eq!(p.selected, 2);
        p.move_selection(-10);
        assert_eq!(p.selected, 0, "(-10) mod 4 == 2，从 2 回到 0");
        p.move_selection(1);
        assert_eq!(p.selected, 1);
        p.move_selection(3);
        assert_eq!(p.selected, 0);
    }

    #[test]
    fn row_at_maps_only_inside_the_list_rect() {
        let mut p = CommitSettingsPopup::new();
        assert_eq!(p.row_at(0, 0), None, "默认零矩形不命中");
        p.last_list = Rect {
            x: 5,
            y: 10,
            width: 20,
            height: 4,
        };
        assert_eq!(p.row_at(5, 10), Some(0));
        assert_eq!(p.row_at(24, 13), Some(3));
        assert_eq!(p.row_at(4, 10), None, "左边界外");
        assert_eq!(p.row_at(25, 10), None, "右边界外");
        assert_eq!(p.row_at(5, 9), None, "上方");
        assert_eq!(p.row_at(5, 14), None, "下方");
        // 列表区域被画得比 4 项高时，多出的行不映射到设置项。
        p.last_list.height = 6;
        assert_eq!(p.row_at(5, 14), None, "超出四个设置项的行不命中");
        assert_eq!(p.row_at(5, 13), Some(3));
    }

    #[test]
    fn settings_popup_renders_checkboxes_info_line_and_hit_list() {
        let theme = crate::theme::Theme::BLACK;
        let opts = CommitGraphOptions::default();
        let rect = Rect {
            x: 0,
            y: 0,
            width: POPUP_WIDTH,
            height: popup_height(POPUP_WIDTH),
        };
        let mut p = CommitSettingsPopup::new();
        let mut buf = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf, theme, None);
        assert_eq!(p.last_rect, rect);
        assert_eq!(p.last_list.height, 4);
        let text = buffer_text(&buf);
        assert!(text.contains("COMMITS Settings"), "got:\n{text}");
        for label in LABELS {
            assert!(text.contains(label), "缺少设置项 {label:?}：\n{text}");
        }
        assert!(text.contains("[✓] Show Stashes"), "got:\n{text}");
        assert!(text.contains("[✓] Show Tags"), "got:\n{text}");
        assert!(
            text.contains("[ ] Include commits only mentioned by reflogs"),
            "got:\n{text}"
        );
        assert!(
            text.contains("[ ] Only follow the first parent of commits"),
            "got:\n{text}"
        );
        assert_eq!(text.matches("(i)").count(), 2, "后两项各有一个 (i)：\n{text}");
        assert!(
            text.contains("Space/Enter toggle"),
            "底部应有交互提示：\n{text}"
        );
        assert!(
            !text.contains("Include commits that only reflog entries mention."),
            "前两项不应显示说明行：\n{text}"
        );
        assert!(
            buffer_text(&buf)
                .lines()
                .nth(usize::from(p.last_list.y))
                .is_some_and(|row| row.contains('▌')),
            "默认高亮第一项"
        );

        // 第 3、4 项各自显示对应说明；第 2 项不显示说明。
        p.selected = 2;
        let mut buf2 = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf2, theme, None);
        let text2 = buffer_text(&buf2);
        assert!(
            text2.contains("(i) Include commits that only reflog entries mention."),
            "选中 reflogs 项应显示说明：\n{text2}"
        );
        p.selected = 3;
        let mut buf3 = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf3, theme, None);
        let text3 = buffer_text(&buf3);
        let flat3 = flat_text(&buf3);
        assert!(
            flat3.contains(
                "(i) Instead of following all parents of commits, only follow the first parent when discovering the commits to load."
            ),
            "选中 first-parent 项应完整显示图 3 说明（折行不截断）：\n{text3}"
        );
        p.selected = 1;
        let mut buf4 = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf4, theme, None);
        assert!(
            !buffer_text(&buf4).contains("Include commits that only reflog entries mention."),
            "未选中第 3 项时不显示它的说明"
        );

        // 复选框反映切换后的值。
        let mut toggled = opts.clone();
        toggled.show_stashes = false;
        toggled.show_reflogs = true;
        let mut buf5 = Buffer::empty(rect);
        render_commit_settings(&mut p, &toggled, rect, &mut buf5, theme, None);
        let text5 = buffer_text(&buf5);
        assert!(text5.contains("[ ] Show Stashes"), "got:\n{text5}");
        assert!(
            text5.contains("[✓] Include commits only mentioned by reflogs"),
            "got:\n{text5}"
        );

        // 鼠标悬浮未选中行改变底色。
        let hover_x = p.last_list.x + 2;
        let hover_y = p.last_list.y + 2;
        let plain_bg = buf5[(hover_x, hover_y)].bg;
        let mut hovered = Buffer::empty(rect);
        render_commit_settings(
            &mut p,
            &toggled,
            rect,
            &mut hovered,
            theme,
            Some((hover_x, hover_y)),
        );
        assert_ne!(
            hovered[(hover_x, hover_y)].bg, plain_bg,
            "悬浮行应有不同底色"
        );
    }

    #[test]
    fn popup_height_grows_for_narrow_widths_and_keeps_full_first_parent_info() {
        let theme = crate::theme::Theme::BLACK;
        let opts = CommitGraphOptions::default();
        let wide = popup_height(POPUP_WIDTH);
        let narrow_width = 36;
        let narrow = popup_height(narrow_width);
        assert!(
            narrow > wide,
            "窄宽度下应增加说明行数：宽 {wide}，窄 {narrow}"
        );
        let rect = Rect {
            x: 0,
            y: 0,
            width: narrow_width,
            height: narrow,
        };
        let mut p = CommitSettingsPopup::new();
        p.selected = 3;
        let mut buf = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf, theme, None);
        let flat = flat_text(&buf);
        assert!(
            flat.contains(
                "(i) Instead of following all parents of commits, only follow the first parent when discovering the commits to load."
            ),
            "窄宽度下图 3 说明也应完整显示（不裁剪）：\n{}",
            buffer_text(&buf)
        );
        // 选项行/提示行在窄宽度下会正常 ellipsize；说明区本身不能出现省略号。
        let text = buffer_text(&buf);
        let info_first_row = usize::from(rect.y + 1 + LIST_ROWS + SEP_ROWS);
        let info_rows = usize::from(
            narrow.saturating_sub(BORDER_ROWS + LIST_ROWS + SEP_ROWS + GAP_ROWS + HINT_ROWS),
        );
        let info_region: Vec<&str> = text
            .lines()
            .skip(info_first_row)
            .take(info_rows)
            .collect();
        assert!(
            info_region.iter().all(|row| !row.contains('…')),
            "说明区不应被省略号截断：{info_region:?}"
        );
    }

    #[test]
    fn settings_popup_tiny_rect_clears_hit_areas() {
        let theme = crate::theme::Theme::BLACK;
        let opts = CommitGraphOptions::default();
        let mut p = CommitSettingsPopup::new();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 7,
            height: 3,
        };
        let mut buf = Buffer::empty(rect);
        render_commit_settings(&mut p, &opts, rect, &mut buf, theme, None);
        assert_eq!(p.last_rect, rect);
        assert_eq!(p.last_list, Rect::default());
    }
}
