//! COMMITS 分支过滤弹层：顶部已选摘要、Filter Branches 输入框、Show All
//! 开关行、多选分支列表（本地与远端统一按最近提交从新到旧）以及底部的
//! Show Remote Branches 开关。
//!
//! Show All 处于逻辑全选模式时只勾选 Show All 行，分支行保持未勾选外观；
//! 点击任意分支会退出 Show All 并只选中该分支，之后可继续多选其他分支。
//!
//! 与其它 picker 一样，本模块只管理弹层自己的输入文本、光标、滚动和命中
//! 区域，不直接跑 git；分支列表和选中的分支集合都由 App 层传入。

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::git::{CommitGraphOptions, GraphBranch};
use crate::widgets::picker_colours;
use crate::widgets::picker_query;
use crate::widgets::scrollbar;

pub struct CommitFilterPopup {
    /// 本地与远端分支，已按最近提交从新到旧排序。
    pub branches: Vec<GraphBranch>,
    pub query: String,
    pub cursor: usize,
    /// 键盘高亮行：0 = Show All 行，1..=匹配分支数 = 对应的匹配分支。
    pub selected: usize,
    pub scroll: usize,
    pub last_rect: Rect,
    /// 上一次绘制时各可点击区域的屏幕矩形，供鼠标命中测试。
    pub last_list: Rect,
    pub last_show_all: Rect,
    pub last_remote: Rect,
    pub last_scrollbar: Rect,
    pub last_input: Rect,
    pub last_summary: Rect,
}

impl CommitFilterPopup {
    pub fn new(branches: Vec<GraphBranch>) -> Self {
        let selected = if branches.is_empty() { 0 } else { 1 };
        Self {
            branches,
            query: String::new(),
            cursor: 0,
            selected,
            scroll: 0,
            last_rect: Rect::default(),
            last_list: Rect::default(),
            last_show_all: Rect::default(),
            last_remote: Rect::default(),
            last_scrollbar: Rect::default(),
            last_input: Rect::default(),
            last_summary: Rect::default(),
        }
    }

    /// 当前可见且匹配输入过滤文本的分支下标（保留下拉列表的原有顺序）。
    pub fn matched_branches(&self, opts: &CommitGraphOptions) -> Vec<usize> {
        let needle = self.query.trim().to_lowercase();
        self.branches
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                (opts.show_remote_branches || !b.is_remote)
                    && (needle.is_empty() || b.name.to_lowercase().contains(&needle))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Show All 行是否处于逻辑全选模式：所有可见分支都选中时，界面只勾选
    /// Show All，不勾选各个分支行。
    pub fn show_all_checked(&self, opts: &CommitGraphOptions) -> bool {
        !opts.filter_active(&self.branches)
    }

    /// 上下移动高亮行，首尾循环（loopback）。`delta` 可以是任意行数。
    pub fn move_selection(&mut self, delta: isize, opts: &CommitGraphOptions) {
        let count = self.matched_branches(opts).len() + 1;
        if count == 0 {
            return;
        }
        let cur = self.selected.min(count - 1) as isize;
        self.selected = (cur + delta).rem_euclid(count as isize) as usize;
    }

    /// 输入过滤词变化后，把高亮落到第一个匹配分支（没有匹配则回到首行）。
    pub fn reset_after_query_change(&mut self, opts: &CommitGraphOptions) {
        let count = self.matched_branches(opts).len();
        self.selected = if count == 0 { 0 } else { 1 };
        self.scroll = 0;
    }

    /// 远端开关变化后，把高亮下标压回当前匹配列表范围。
    pub fn clamp_selection(&mut self, opts: &CommitGraphOptions) {
        let count = self.matched_branches(opts).len();
        self.selected = self.selected.min(count);
    }

    pub fn push_char(&mut self, c: char) {
        picker_query::insert(&mut self.query, &mut self.cursor, c);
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

    /// 鼠标落在分支列表第几行（匹配列表的下标），不在列表内返回 `None`。
    pub fn list_row_at(
        &self,
        x: u16,
        y: u16,
        opts: &CommitGraphOptions,
    ) -> Option<usize> {
        let list = self.last_list;
        if !rect_contains(list, x, y) {
            return None;
        }
        let offset = usize::from(y - list.y);
        let idx = self.scroll + offset;
        (idx < self.matched_branches(opts).len()).then_some(idx)
    }
}

/// 用逗号连接前面的名字，最后两个之间用 ` & `（与图 3 顶部摘要一致）。
pub fn join_branch_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} & {b}"),
        rest => {
            let (last, head) = rest.split_last().expect("non-empty");
            format!("{} & {last}", head.join(", "))
        }
    }
}

/// 按终端显示宽度截断文本，超出时保留前缀并加 `…`。`max_width` 为 0 时
/// 返回空字符串，为 1 时只返回省略号。
pub fn ellipsize(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_width - 1 {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

fn rect_contains(rect: Rect, x: u16, y: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && x >= rect.x
        && x < rect.x.saturating_add(rect.width)
        && y >= rect.y
        && y < rect.y.saturating_add(rect.height)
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

/// 绘制过滤输入框的一行文本：超出宽度时向左滚动，保证光标可见。
fn query_spans(query: &str, cursor: usize, width: usize, theme: crate::theme::Theme) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    if query.is_empty() {
        // 空输入也要画出闪烁光标，否则过滤框聚焦时看不出光标位置。
        let caret_style = Style::default()
            .fg(theme.ui(picker_colours::BODY))
            .bg(theme.ui(picker_colours::TEXT))
            .add_modifier(Modifier::SLOW_BLINK);
        let mut spans = vec![Span::styled(" ", caret_style)];
        let placeholder_max = width.saturating_sub(1);
        if placeholder_max > 0 {
            spans.push(Span::styled(
                ellipsize("Filter Branches...", placeholder_max),
                Style::default().fg(theme.ui(picker_colours::DIM)),
            ));
        }
        return spans;
    }
    let chars: Vec<char> = query.chars().collect();
    let cursor = cursor.min(chars.len());
    // 先从光标往回截出一段能放进 width 的可见窗口。
    let mut start = 0usize;
    let width_of = |cs: &[char]| -> usize {
        cs.iter()
            .map(|c| UnicodeWidthChar::width(*c).unwrap_or(0))
            .sum()
    };
    while start < cursor && width_of(&chars[start..cursor]) + 1 > width {
        start += 1;
    }
    let mut window_end = cursor;
    let mut used = width_of(&chars[start..window_end]);
    while window_end < chars.len() {
        let w = UnicodeWidthChar::width(chars[window_end]).unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        window_end += 1;
    }
    let end = window_end;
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

/// 绘制分支过滤弹层。`opts` 是 App 当前的过滤选项；`pointer` 用于鼠标悬浮行
/// 底色，`rect` 必须是已经裁剪到屏幕内的位置。
pub fn render_commit_filter(
    popup: &mut CommitFilterPopup,
    opts: &CommitGraphOptions,
    rect: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
    pointer: Option<(u16, u16)>,
) {
    popup.last_rect = rect;
    popup.last_list = Rect::default();
    popup.last_show_all = Rect::default();
    popup.last_remote = Rect::default();
    popup.last_scrollbar = Rect::default();
    popup.last_input = Rect::default();
    popup.last_summary = Rect::default();
    if rect.width < 8 || rect.height < 6 {
        return;
    }

    let title = Span::styled(
        " Filter Branches ",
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

    // --- 顶部已选摘要行 ---
    let summary_y = inner.y;
    let summary_rect = Rect {
        x: inner.x,
        y: summary_y,
        width: inner.width,
        height: 1,
    };
    popup.last_summary = summary_rect;
    buf.set_style(
        clipped(summary_rect, buf),
        Style::default().bg(theme.ui(Color::Rgb(0x24, 0x28, 0x31))),
    );
    let selected_names: Vec<String> = opts
        .selected_branches(&popup.branches)
        .into_iter()
        .map(|b| b.name.clone())
        .collect();
    let active = opts.filter_active(&popup.branches);
    let show_all_checked = !active;
    let summary_text = if show_all_checked {
        "Show All".to_string()
    } else if selected_names.is_empty() {
        "(no branches selected)".to_string()
    } else {
        join_branch_names(&selected_names)
    };
    let summary_color = if active && selected_names.is_empty() {
        theme.ui(picker_colours::DIM)
    } else {
        theme.ui(picker_colours::TEXT)
    };
    let summary_max = usize::from(inner.width.saturating_sub(3));
    let summary_shown = ellipsize(&summary_text, summary_max);
    let mut summary_spans = vec![
        Span::styled(" ", Style::default()),
        Span::styled(
            summary_shown,
            Style::default()
                .fg(summary_color)
                .add_modifier(if active && !selected_names.is_empty() {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
    ];
    // 右侧的折叠箭头，仅在宽度允许时绘制。
    if inner.width >= 4 {
        let shown_w = UnicodeWidthStr::width(ellipsize(&summary_text, summary_max).as_str());
        let pad = usize::from(inner.width)
            .saturating_sub(1 + shown_w)
            .saturating_sub(1);
        summary_spans.push(Span::raw(" ".repeat(pad)));
        summary_spans.push(Span::styled(
            "▾",
            Style::default().fg(theme.ui(picker_colours::DIM)),
        ));
    }
    paint_line(buf, summary_rect, Line::from(summary_spans));

    // --- 过滤输入框（3 行，带边框）---
    let input_top = summary_y + 1;
    let input_h = 3u16;
    let input_max_y = inner.y + inner.height;
    let input_bottom = input_top.saturating_add(input_h).min(input_max_y);
    if input_bottom > input_top {
        let border_style = Style::default().fg(theme.ui(picker_colours::BORDER));
        let box_rect = Rect {
            x: inner.x + 1,
            y: input_top,
            width: inner.width.saturating_sub(2),
            height: input_bottom - input_top,
        };
        if box_rect.width >= 2 {
            let top_y = box_rect.y;
            let bottom_y = box_rect.y + box_rect.height - 1;
            let inner_x = box_rect.x + 1;
            let inner_w = box_rect.width.saturating_sub(2);
            // 顶边
            let top_line = Line::from(vec![
                Span::styled("┌", border_style),
                Span::styled(
                    "─".repeat(usize::from(inner_w)),
                    border_style,
                ),
                Span::styled("┐", border_style),
            ]);
            paint_line(
                buf,
                Rect {
                    x: box_rect.x,
                    y: top_y,
                    width: box_rect.width,
                    height: 1,
                },
                top_line,
            );
            // 内容行
            let mid_y = top_y + 1;
            if mid_y < bottom_y {
                paint_line(
                    buf,
                    Rect {
                        x: box_rect.x,
                        y: mid_y,
                        width: 1,
                        height: 1,
                    },
                    Line::from(Span::styled("│", border_style)),
                );
                paint_line(
                    buf,
                    Rect {
                        x: box_rect.x + box_rect.width - 1,
                        y: mid_y,
                        width: 1,
                        height: 1,
                    },
                    Line::from(Span::styled("│", border_style)),
                );
                let spans = query_spans(&popup.query, popup.cursor, usize::from(inner_w), theme);
                paint_line(
                    buf,
                    Rect {
                        x: inner_x,
                        y: mid_y,
                        width: inner_w,
                        height: 1,
                    },
                    Line::from(spans),
                );
                popup.last_input = Rect {
                    x: box_rect.x,
                    y: mid_y,
                    width: box_rect.width,
                    height: 1,
                };
            }
            // 底边
            if bottom_y > top_y {
                paint_line(
                    buf,
                    Rect {
                        x: box_rect.x,
                        y: bottom_y,
                        width: box_rect.width,
                        height: 1,
                    },
                    Line::from(vec![
                        Span::styled("└", border_style),
                        Span::styled("─".repeat(usize::from(inner_w)), border_style),
                        Span::styled("┘", border_style),
                    ]),
                );
            }
        }
    }

    // --- 底部固定区域：Show Remote Branches 与快捷键提示 ---
    let bottom = inner.y + inner.height;
    let hint_y = bottom.saturating_sub(1);
    let remote_y = bottom.saturating_sub(2);
    let sep_y = bottom.saturating_sub(3);
    let show_all_y = input_top.saturating_add(input_h);
    let list_top = show_all_y.saturating_add(1);
    let list_bottom = sep_y.min(bottom);

    // Show All 开关行（固定在分支列表上方）：逻辑全选时带勾，分支行不重复
    // 打勾；点击任意分支退出 Show All 并只选中该分支。
    if show_all_y < inner.y + inner.height {
        let row = Rect {
            x: inner.x,
            y: show_all_y,
            width: inner.width,
            height: 1,
        };
        popup.last_show_all = row;
        let selected_row = popup.selected == 0;
        let hovered = crate::widgets::hover::contains(row, pointer) && !selected_row;
        if selected_row {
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
        let mark = if selected_row {
            Span::styled("▌", Style::default().fg(theme.accent()))
        } else {
            Span::raw(" ")
        };
        let check_span = if popup.show_all_checked(opts) {
            Span::styled(
                "✓",
                Style::default()
                    .fg(if selected_row {
                        theme.ui(Color::White)
                    } else {
                        theme.accent()
                    })
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::raw(" ")
        };
        paint_line(
            buf,
            row,
            Line::from(vec![
                mark,
                check_span,
                Span::raw(" "),
                Span::styled(
                    "Show All",
                    Style::default().fg(if selected_row {
                        theme.ui(Color::White)
                    } else {
                        theme.ui(picker_colours::TEXT)
                    }),
                ),
            ]),
        );
    }

    // --- 分支列表 ---
    let matches = popup.matched_branches(opts);
    let show_all_checked = popup.show_all_checked(opts);
    let mut list_w = inner.width;
    if list_bottom > list_top && list_top < inner.y + inner.height {
        let list_h = list_bottom - list_top;
        popup.last_list = Rect {
            x: inner.x,
            y: list_top,
            width: list_w,
            height: list_h,
        };
        let visible = usize::from(list_h);
        if visible > 0 {
            if let Some(sel) = popup.selected.checked_sub(1) {
                if sel >= popup.scroll + visible {
                    popup.scroll = sel + 1 - visible;
                }
                if sel < popup.scroll {
                    popup.scroll = sel;
                }
            }
            let max_scroll = matches.len().saturating_sub(visible);
            popup.scroll = popup.scroll.min(max_scroll);
        }
        let bar = if matches.len() > visible && list_w > 4 {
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
        if matches.is_empty() {
            paint_line(
                buf,
                Rect {
                    x: inner.x,
                    y: list_top,
                    width: inner.width,
                    height: 1,
                },
                Line::from(Span::styled(
                    "  No branches",
                    Style::default().fg(theme.ui(picker_colours::DIM)),
                )),
            );
        } else {
            for row in 0..visible {
                let y = list_top + row as u16;
                if y >= list_bottom {
                    break;
                }
                let Some(&branch_idx) = matches.get(popup.scroll + row) else {
                    break;
                };
                let branch = &popup.branches[branch_idx];
                let row_rect = Rect {
                    x: inner.x,
                    y,
                    width: list_w,
                    height: 1,
                };
                let is_selected = popup.selected == row + 1 + popup.scroll;
                let hovered = crate::widgets::hover::contains(row_rect, pointer);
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
                // Show All 模式下逻辑全选，界面上各分支行不重复打勾。
                let checked =
                    !show_all_checked && !opts.unselected.contains(&branch.name);
                let base_fg = if is_selected {
                    theme.ui(Color::White)
                } else if show_all_checked || checked {
                    theme.ui(picker_colours::TEXT)
                } else {
                    theme.ui(picker_colours::DIM)
                };
                let mark = if is_selected {
                    Span::styled("▌", Style::default().fg(theme.accent()))
                } else {
                    Span::raw(" ")
                };
                let check_span = if checked {
                    Span::styled(
                        "✓",
                        Style::default()
                            .fg(if is_selected {
                                theme.ui(Color::White)
                            } else {
                                theme.accent()
                            })
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::raw(" ")
                };
                let name_max = usize::from(list_w).saturating_sub(4);
                let name_shown = ellipsize(&branch.name, name_max.max(1));
                let mut spans = vec![
                    mark,
                    check_span,
                    Span::raw(" "),
                    Span::styled(name_shown, Style::default().fg(base_fg)),
                ];
                // 右侧淡色的相对时间，宽度不够时省略。
                let age = crate::git::humanize_age(branch.age_secs);
                let used: usize = spans
                    .iter()
                    .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
                    .sum();
                let age_w = UnicodeWidthStr::width(age.as_str());
                if used + age_w + 1 <= usize::from(list_w) {
                    let pad = usize::from(list_w) - used - age_w - 1;
                    spans.push(Span::raw(" ".repeat(pad)));
                    spans.push(Span::styled(
                        age,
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

    // --- 分隔线 ---
    if sep_y >= inner.y + 1 && sep_y < bottom {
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

    // --- Show Remote Branches 复选框（固定在底部）---
    if remote_y >= inner.y && remote_y < bottom {
        let row = Rect {
            x: inner.x,
            y: remote_y,
            width: inner.width,
            height: 1,
        };
        popup.last_remote = row;
        let hovered = crate::widgets::hover::contains(row, pointer);
        if hovered {
            buf.set_style(
                clipped(row, buf),
                Style::default().bg(crate::widgets::hover::hover_bg(theme)),
            );
        }
        let box_str = if opts.show_remote_branches { "[✓]" } else { "[ ]" };
        let label = "Show Remote Branches";
        let max = usize::from(inner.width);
        let label_max = max.saturating_sub(6);
        paint_line(
            buf,
            row,
            Line::from(vec![
                Span::raw(" "),
                Span::styled(
                    box_str,
                    Style::default()
                        .fg(if opts.show_remote_branches {
                            theme.accent()
                        } else {
                            theme.ui(picker_colours::DIM)
                        })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    ellipsize(label, label_max.max(1)),
                    Style::default().fg(theme.ui(picker_colours::TEXT)),
                ),
            ]),
        );
    }

    // --- 底部快捷键提示 ---
    if hint_y >= inner.y && hint_y < bottom {
        let hint = "↑↓/Ctrl+J/K loop  Space  Ctrl+R remote  Enter/Esc close";
        paint_line(
            buf,
            Rect {
                x: inner.x,
                y: hint_y,
                width: inner.width,
                height: 1,
            },
            Line::from(Span::styled(
                ellipsize(hint, usize::from(inner.width)),
                Style::default().fg(theme.ui(picker_colours::DIM)),
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, is_remote: bool, age_secs: i64) -> GraphBranch {
        GraphBranch {
            name: name.to_string(),
            full_ref: if is_remote {
                format!("refs/remotes/{name}")
            } else {
                format!("refs/heads/{name}")
            },
            commit_hash: String::new(),
            is_remote,
            age_secs,
        }
    }

    fn branches() -> Vec<GraphBranch> {
        vec![
            branch("yaoj/40g-otp", false, 10),
            branch("develop", false, 20),
            branch("s30/develop", false, 30),
            branch("origin/remote-only", true, 40),
        ]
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

    fn buffer_line(buf: &Buffer, y: u16) -> String {
        let area = buf.area;
        (area.x..area.x + area.width)
            .map(|x| buf[(x, y)].symbol())
            .collect()
    }

    #[test]
    fn join_branch_names_formats_zero_one_two_and_many() {
        assert_eq!(join_branch_names(&[]), "");
        assert_eq!(join_branch_names(&["main".to_string()]), "main");
        assert_eq!(
            join_branch_names(&["a".to_string(), "b".to_string()]),
            "a & b"
        );
        assert_eq!(
            join_branch_names(&["a".to_string(), "b".to_string(), "c".to_string()]),
            "a, b & c"
        );
        assert_eq!(
            join_branch_names(&[
                "a".to_string(),
                "b".to_string(),
                "c".to_string(),
                "d".to_string()
            ]),
            "a, b, c & d"
        );
    }

    #[test]
    fn ellipsize_respects_display_width_and_ellipsis() {
        assert_eq!(ellipsize("main", 4), "main");
        assert_eq!(ellipsize("main", 10), "main");
        assert_eq!(ellipsize("main", 0), "");
        assert_eq!(ellipsize("main", 1), "…");
        assert_eq!(ellipsize("develop", 4), "dev…");
        assert_eq!(ellipsize("develop", 5), "deve…");
        // 宽字符按终端显示宽度计算：两个汉字占 4 列，加省略号正好 5 列。
        assert_eq!(ellipsize("分支名称", 5), "分支…");
        assert_eq!(ellipsize("分支名称", 4), "分…");
    }

    #[test]
    fn matched_branches_honors_remote_toggle_and_case_insensitive_query() {
        let p = CommitFilterPopup::new(branches());
        let default = CommitGraphOptions::default();
        assert_eq!(p.matched_branches(&default), vec![0, 1, 2, 3]);

        let mut local_only = CommitGraphOptions::default();
        local_only.show_remote_branches = false;
        assert_eq!(p.matched_branches(&local_only), vec![0, 1, 2]);

        let mut q = CommitFilterPopup::new(branches());
        q.query = "  DEV ".to_string();
        assert_eq!(
            q.matched_branches(&default),
            vec![1, 2],
            "输入过滤词应 trim 并忽略大小写"
        );
        assert_eq!(
            q.matched_branches(&local_only),
            vec![1, 2],
            "本地匹配不受远端开关影响"
        );

        q.query = "REMOTE".to_string();
        assert_eq!(q.matched_branches(&default), vec![3]);
        assert!(
            q.matched_branches(&local_only).is_empty(),
            "关闭远端后远端分支不应匹配"
        );

        q.query = "no-such-branch".to_string();
        assert!(q.matched_branches(&default).is_empty());
    }

    #[test]
    fn move_selection_loops_through_toggle_and_filtered_matches() {
        let opts = CommitGraphOptions::default();
        let mut p = CommitFilterPopup::new(branches());
        assert_eq!(p.selected, 1, "默认高亮第一个分支");
        // 4 个分支 + 首行切换项 = 5 项，index 0 是首行。
        p.move_selection(-1, &opts);
        assert_eq!(p.selected, 0, "从第一个分支向上到首行切换项");
        p.move_selection(-1, &opts);
        assert_eq!(p.selected, 4, "首行向上回绕到最后一个分支");
        p.move_selection(1, &opts);
        assert_eq!(p.selected, 0, "最后一个分支向下回绕到首行");
        p.move_selection(10, &opts);
        assert_eq!(p.selected, 0, "大 delta 取模回绕");
        p.move_selection(-10, &opts);
        assert_eq!(p.selected, 0);
        p.move_selection(-10 + 2, &opts);
        assert_eq!(p.selected, 2);

        // 输入过滤词后按当前匹配结果循环。
        p.query = "dev".to_string();
        p.selected = 1;
        p.move_selection(1, &opts);
        assert_eq!(p.selected, 2, "匹配两项时从第一个到第二个");
        p.move_selection(1, &opts);
        assert_eq!(p.selected, 0, "从最后一个匹配回绕首行");
        p.move_selection(-1, &opts);
        assert_eq!(p.selected, 2, "从首行上移回到最后一个匹配");

        // 无匹配时只剩首行，移动保持 0。
        p.query = "zzz".to_string();
        p.selected = 0;
        p.move_selection(1, &opts);
        assert_eq!(p.selected, 0);
        p.move_selection(-1, &opts);
        assert_eq!(p.selected, 0);

        // 空分支列表同样只有首行。
        let mut empty = CommitFilterPopup::new(Vec::new());
        assert_eq!(empty.selected, 0);
        empty.move_selection(1, &opts);
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn reset_and_clamp_selection_follow_query_and_remote_changes() {
        let opts = CommitGraphOptions::default();
        let mut p = CommitFilterPopup::new(branches());
        p.selected = 3;
        p.scroll = 2;
        p.query = "dev".to_string();
        p.reset_after_query_change(&opts);
        assert_eq!(p.selected, 1, "有匹配时高亮第一个匹配分支");
        assert_eq!(p.scroll, 0);

        p.query = "zzz".to_string();
        p.reset_after_query_change(&opts);
        assert_eq!(p.selected, 0, "无匹配时回到首行");

        p.query.clear();
        p.selected = 4;
        p.clamp_selection(&opts);
        assert_eq!(p.selected, 4, "仍在范围内时不变");
        p.query = "dev".to_string();
        p.clamp_selection(&opts);
        assert_eq!(p.selected, 2, "超出匹配数时压回最后一项");
    }

    #[test]
    fn show_all_checked_follows_filter_active() {
        let opts = CommitGraphOptions::default();
        let p = CommitFilterPopup::new(branches());
        assert!(p.show_all_checked(&opts), "默认逻辑全选显示 Show All 勾选");

        // 部分分支未选：Show All 不再勾选。
        let mut partial = opts.clone();
        partial.unselected.insert("develop".to_string());
        assert!(!p.show_all_checked(&partial));

        // 搜索只影响列表可见项，不改变全局的 Show All 状态。
        let mut q = CommitFilterPopup::new(branches());
        q.query = "s30".to_string();
        assert!(!q.show_all_checked(&partial));
        q.query = "zzz".to_string();
        assert!(!q.show_all_checked(&partial));

        // 关闭远端后仅取消远端：远端不可见，本地仍全选 → Show All 仍勾选。
        let mut local_only = CommitGraphOptions::default();
        local_only.show_remote_branches = false;
        local_only
            .unselected
            .insert("origin/remote-only".to_string());
        assert!(p.show_all_checked(&local_only));

        // 全部取消选中：Show All 不勾选。
        let all_off = CommitGraphOptions {
            unselected: [
                "yaoj/40g-otp",
                "develop",
                "s30/develop",
                "origin/remote-only",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            ..CommitGraphOptions::default()
        };
        assert!(!p.show_all_checked(&all_off));

        // 显式选择后再全选（unselected 清空）又回到 Show All 勾选。
        assert!(p.show_all_checked(&opts));
    }

    #[test]
    fn list_row_at_maps_visible_rows_and_respects_scroll_and_query() {
        let mut opts = CommitGraphOptions::default();
        let mut p = CommitFilterPopup::new(branches());
        p.last_list = Rect {
            x: 10,
            y: 5,
            width: 20,
            height: 4,
        };
        assert_eq!(p.list_row_at(10, 5, &opts), Some(0));
        assert_eq!(p.list_row_at(29, 8, &opts), Some(3));
        assert_eq!(p.list_row_at(9, 5, &opts), None, "列表左边界外");
        assert_eq!(p.list_row_at(30, 5, &opts), None, "列表右边界外");
        assert_eq!(p.list_row_at(10, 4, &opts), None, "列表上方");
        assert_eq!(p.list_row_at(10, 9, &opts), None, "列表下方");

        // 滚动偏移：列表第一行对应 scroll + 0。
        p.scroll = 1;
        assert_eq!(p.list_row_at(10, 5, &opts), Some(1));
        assert_eq!(p.list_row_at(10, 8, &opts), None, "滚动后可见行不足");

        // 过滤后只映射匹配列表，超出匹配数的行不命中。
        p.scroll = 0;
        p.query = "dev".to_string();
        assert_eq!(p.list_row_at(10, 5, &opts), Some(0));
        assert_eq!(p.list_row_at(10, 6, &opts), Some(1));
        assert_eq!(p.list_row_at(10, 7, &opts), None);

        // 远端开关关闭后同样按可见匹配映射。
        p.query.clear();
        opts.show_remote_branches = false;
        p.last_list.height = 4;
        assert_eq!(p.list_row_at(10, 8, &opts), None, "第四行是远端分支，已隐藏");
    }

    #[test]
    fn filter_popup_renders_toggle_checkboxes_placeholder_and_hit_areas() {
        let theme = crate::theme::Theme::BLACK;
        let opts = CommitGraphOptions::default();
        let mut p = CommitFilterPopup::new(branches());
        let rect = Rect {
            x: 0,
            y: 0,
            width: 58,
            height: 14,
        };
        let mut buf = Buffer::empty(rect);
        render_commit_filter(&mut p, &opts, rect, &mut buf, theme, None);
        assert_eq!(p.last_rect, rect);
        assert_eq!(p.last_summary.height, 1);
        assert!(p.last_input.width > 0, "输入框应有命中区域");
        assert_eq!(p.last_show_all.height, 1);
        assert_eq!(p.last_remote.height, 1);
        assert_eq!(p.last_list.height, 4, "4 个分支时列表显示 4 行");
        let text = buffer_text(&buf);
        assert!(text.contains("Filter Branches"), "got:\n{text}");
        assert!(
            text.contains("Filter Branches..."),
            "空输入应显示占位文案：\n{text}"
        );
        assert!(text.contains("Show All"), "got:\n{text}");
        for banned in ["All branches", "Select All", "Deselect All"] {
            assert!(!text.contains(banned), "不应出现旧文案 {banned:?}：\n{text}");
        }
        // Show All 模式：顶部摘要为 Show All；Show All 选项行带勾，各分支行
        // 不重复打勾。
        let summary_line = buffer_line(&buf, p.last_summary.y);
        assert!(summary_line.contains("Show All"), "摘要应显示 Show All：{summary_line:?}");
        let toggle_line = buffer_line(&buf, p.last_show_all.y);
        assert!(toggle_line.contains("✓ Show All"), "Show All 行应带勾：{toggle_line:?}");
        assert!(text.contains("[✓] Show Remote Branches"), "got:\n{text}");
        assert!(text.contains("yaoj/40g-otp"), "got:\n{text}");
        assert!(text.contains("develop"), "got:\n{text}");
        assert!(text.contains("origin/remote-only"), "got:\n{text}");
        assert!(text.contains("Ctrl+J/K"), "底部提示：\n{text}");
        let list_y = p.last_list.y;
        for row in 0..4 {
            assert!(
                !buffer_line(&buf, list_y + row).contains('✓'),
                "Show All 模式下第 {row} 行不应重复打勾：{:?}",
                buffer_line(&buf, list_y + row)
            );
        }
        assert!(
            buffer_line(&buf, list_y).contains('▌'),
            "高亮标记应在第一个分支行：{:?}",
            buffer_line(&buf, list_y)
        );

        // 空输入框的第一格是反色闪烁光标（不是普通底色）。
        assert_eq!(
            buf[(p.last_input.x, p.last_input.y)].symbol(),
            "│",
            "输入框左侧边框"
        );
        let input_x = p.last_input.x + 1;
        assert_eq!(buf[(input_x, p.last_input.y)].symbol(), " ");
        assert!(buf[(input_x, p.last_input.y)]
            .modifier
            .contains(Modifier::SLOW_BLINK));

        // 悬停未高亮的第二行会改变该行背景。
        let hover_x = p.last_list.x + 2;
        let hover_y = p.last_list.y + 1;
        let plain_bg = buf[(hover_x, hover_y)].bg;
        let mut hovered = Buffer::empty(rect);
        render_commit_filter(
            &mut p,
            &opts,
            rect,
            &mut hovered,
            theme,
            Some((hover_x, hover_y)),
        );
        assert_ne!(
            hovered[(hover_x, hover_y)].bg, plain_bg,
            "鼠标悬浮行应有不同底色"
        );
    }

    #[test]
    fn filter_popup_renders_explicit_selection_remote_off_and_empty_states() {
        let theme = crate::theme::Theme::BLACK;
        let rect = Rect {
            x: 0,
            y: 0,
            width: 58,
            height: 14,
        };

        // 显式选择（只选 yaoj，取消其他分支）+ 远端关闭：Show All 无勾，只有
        // yaoj 行带勾，develop 不勾，远端行隐藏。
        let mut opts = CommitGraphOptions::default();
        opts.show_remote_branches = false;
        for name in ["develop", "s30/develop", "origin/remote-only"] {
            opts.unselected.insert(name.to_string());
        }
        let mut p = CommitFilterPopup::new(branches());
        p.selected = 0;
        let mut buf = Buffer::empty(rect);
        render_commit_filter(&mut p, &opts, rect, &mut buf, theme, None);
        let text = buffer_text(&buf);
        assert!(text.contains("Show All"), "got:\n{text}");
        assert!(!text.contains("✓ Show All"), "显式选择时 Show All 不应带勾：\n{text}");
        assert!(text.contains("[ ] Show Remote Branches"), "got:\n{text}");
        assert!(!text.contains("origin/remote-only"), "远端行应隐藏：\n{text}");
        assert_eq!(p.last_list.height, 4, "列表区高度固定 4 行");
        let summary = buffer_line(&buf, p.last_summary.y);
        assert!(
            summary.contains("yaoj/40g-otp"),
            "摘要应显示已选分支：{summary:?}"
        );
        assert!(
            !summary.contains("develop"),
            "摘要不应显示未选分支：{summary:?}"
        );
        let toggle_line = buffer_line(&buf, p.last_show_all.y);
        assert!(toggle_line.contains('▌'), "高亮在 Show All 行：{toggle_line:?}");
        assert!(!toggle_line.contains('✓'), "Show All 行无勾：{toggle_line:?}");
        let yaoj_line = buffer_line(&buf, p.last_list.y);
        assert!(
            yaoj_line.contains("yaoj/40g-otp") && yaoj_line.contains('✓'),
            "已选分支应带勾：{yaoj_line:?}"
        );
        let develop_line = buffer_line(&buf, p.last_list.y + 1);
        assert!(develop_line.contains("develop"), "got: {develop_line:?}");
        assert!(
            !develop_line.contains('✓'),
            "未选中的分支不应勾选：{develop_line:?}"
        );
        let s30_line = buffer_line(&buf, p.last_list.y + 2);
        assert!(!s30_line.contains('✓'), "{s30_line:?}");

        // 无匹配时显示 No branches；显式模式下 Show All 仍无勾。
        p.query = "zzz".to_string();
        p.selected = 0;
        let mut empty_buf = Buffer::empty(rect);
        render_commit_filter(&mut p, &opts, rect, &mut empty_buf, theme, None);
        let empty_text = buffer_text(&empty_buf);
        assert!(empty_text.contains("No branches"), "got:\n{empty_text}");
        assert!(!empty_text.contains("✓ Show All"), "got:\n{empty_text}");

        // 过滤生效但一个分支都没选：顶部显示 (no branches selected)，Show All
        // 无勾，所有分支行都不带勾。
        let all_off = CommitGraphOptions {
            unselected: [
                "yaoj/40g-otp",
                "develop",
                "s30/develop",
                "origin/remote-only",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            ..CommitGraphOptions::default()
        };
        let mut none = CommitFilterPopup::new(branches());
        none.query.clear();
        none.selected = 0;
        let mut none_buf = Buffer::empty(rect);
        render_commit_filter(&mut none, &all_off, rect, &mut none_buf, theme, None);
        let none_text = buffer_text(&none_buf);
        assert!(
            none_text.contains("(no branches selected)"),
            "got:\n{none_text}"
        );
        assert!(!none_text.contains("✓ Show All"), "got:\n{none_text}");
        for row in 0..4 {
            assert!(
                !buffer_line(&none_buf, none.last_list.y + row).contains('✓'),
                "全不选时第 {row} 行不应勾选"
            );
        }
    }

    #[test]
    fn filter_popup_tiny_rect_clears_hit_areas() {
        let theme = crate::theme::Theme::BLACK;
        let opts = CommitGraphOptions::default();
        let mut p = CommitFilterPopup::new(branches());
        let rect = Rect {
            x: 0,
            y: 0,
            width: 7,
            height: 5,
        };
        let mut buf = Buffer::empty(rect);
        render_commit_filter(&mut p, &opts, rect, &mut buf, theme, None);
        assert_eq!(p.last_rect, rect);
        assert_eq!(p.last_list, Rect::default());
        assert_eq!(p.last_show_all, Rect::default());
        assert_eq!(p.last_remote, Rect::default());
        assert_eq!(p.last_input, Rect::default());
        assert_eq!(p.last_summary, Rect::default());
    }
}
