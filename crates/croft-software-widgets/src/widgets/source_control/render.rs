//! Drawing the panel: the header, the branch summary, the message box, the Commit button,
//! the change list and the commit feedback, wrapped to fit.

use super::*;

pub(super) fn badge_color(kind: ChangeKind, theme: crate::theme::Theme) -> Color {
    match kind {
        ChangeKind::StagedAdded | ChangeKind::CommittedAdded => {
            theme.ui(Color::Rgb(0x81, 0xb8, 0x8c))
        }
        ChangeKind::StagedModified | ChangeKind::Modified | ChangeKind::CommittedModified => {
            theme.ui(Color::Rgb(0xeb, 0xcb, 0x8b))
        }
        ChangeKind::StagedDeleted | ChangeKind::Deleted | ChangeKind::CommittedDeleted => {
            theme.ui(Color::Rgb(0xe7, 0x70, 0x70))
        }
        ChangeKind::StagedRenamed | ChangeKind::CommittedRenamed => {
            theme.ui(Color::Rgb(0xb4, 0x8e, 0xad))
        }
        ChangeKind::Untracked => theme.ui(Color::Rgb(0x88, 0xc0, 0xd0)),
        ChangeKind::Conflicted => theme.ui(Color::Rgb(0xe7, 0x4c, 0x3c)),
    }
}

impl SourceControlPanel {
    /// Draw the view into `area` with this frame's [`ViewCx`].
    pub fn draw(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        // Only a stop on screen draws as having the keys (#871).
        self.settle_keys();
        let focus_blue = cx.theme.ui(Color::Rgb(0x4e, 0x9a, 0xff));
        // Black theme: the commit-input focus ring wears the muted brand teal
        // instead of the legacy blue (the outer border becomes the gradient).
        let accent = if cx.theme.gradient() {
            crate::gradient::rgb_color(crate::gradient::INNER_ACCENT)
        } else {
            focus_blue
        };
        let outer_style = if cx.focused {
            Style::default().fg(focus_blue)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        let outer = crate::widgets::surface::view_block(cx.theme, true, outer_style);
        let inner = outer.inner(area);
        outer.render(area, buf);
        // Black theme: replace the solid focus border with the brand gradient.
        // The SOURCE CONTROL header sits inside the border, so nothing on the
        // border itself needs re-stamping.
        crate::widgets::surface::paint_view_focus(
            buf,
            area,
            cx.theme,
            cx.focused,
            cx.theme.gradient(),
        );
        self.last_area = area;
        self.last_inner = inner;
        self.last_input_area = Rect::default();
        self.commit_header_area = Rect::default();
        self.last_message_splitter = Rect::default();
        self.last_button_area = Rect::default();
        self.last_commit_caret_area = Rect::default();
        self.last_list_area = Rect::default();
        self.last_scrollbar = Rect::default();
        self.detail_close_area = Rect::default();
        self.last_row_actions = None;
        self.clipped.clear();
        let mut clipped: Vec<usize> = Vec::new();
        self.header_refresh_btn = Rect::default();
        self.last_branch_area = Rect::default();
        self.header_more_btn = Rect::default();
        self.changes_prev_btn = Rect::default();
        self.changes_next_btn = Rect::default();
        self.changes_view_btn = Rect::default();
        // Frame-truth (#103): a zero-sized frame must not leave last
        // frame's repository rows clickable.
        self.repo_row_areas.clear();

        if inner.height == 0 || inner.width == 0 {
            return;
        }

        // Row 0: SOURCE CONTROL header (light grey bold), inside the panel.
        let header_title = crate::i18n::tr("SOURCE CONTROL");
        // Header pills must start past the (translated) title plus a gap.
        let title_end = inner.x
            + u16::try_from(unicode_width::UnicodeWidthStr::width(header_title.as_ref()))
                .unwrap_or(u16::MAX)
                .saturating_add(1);
        // Croft Loch: the view title is the strong ink while the view has
        // the keyboard and muted otherwise, never bold, as the Explorer's.
        let tones = crate::theme::tones(cx.theme);
        let title_style = match tones {
            Some(t) => Style::default().fg(if cx.focused { t.strong() } else { t.muted() }),
            None => Style::default()
                .fg(cx.theme.ui(Color::Rgb(0xb0, 0xb8, 0xc8)))
                .add_modifier(Modifier::BOLD),
        };
        buf.set_stringn(
            inner.x,
            inner.y,
            &header_title,
            inner.width as usize,
            title_style,
        );
        // Refresh pill at the right of the header row, mirroring the Remote
        // Explorer affordance. Live FS-driven refresh already keeps the panel
        // current; this is the manual override for the rare case the watcher
        // misses an edit. Only painted in a repo with room past the title.
        let pill_w: u16 = 2;
        let refresh_x = (inner.x + inner.width).saturating_sub(pill_w + 1);
        if self.status.in_repo && refresh_x > title_end {
            let rect = Rect {
                x: refresh_x,
                y: inner.y,
                width: pill_w,
                height: 1,
            };
            self.header_refresh_btn = rect;
            let hovered = crate::widgets::hover::contains(rect, cx.pointer);
            crate::widgets::header_pill::render(
                buf,
                refresh_x,
                inner.y,
                crate::widgets::header_pill::REFRESH_GLYPH,
                cx.theme,
                hovered,
            );
            // "⋯" actions pill, one pill-plus-gap to the left of refresh,
            // opening the full Source Control actions menu (VS Code's title
            // "⋯" menu). cod-ellipsis (U+EA7C).
            let more_x = refresh_x.saturating_sub(pill_w + 1);
            if more_x > title_end {
                let more_rect = Rect {
                    x: more_x,
                    y: inner.y,
                    width: pill_w,
                    height: 1,
                };
                self.header_more_btn = more_rect;
                let more_hovered = crate::widgets::hover::contains(more_rect, cx.pointer);
                // Croft Loch draws the Explorer's midline ellipsis, so the
                // two views' "more" buttons are one glyph.
                let more_glyph = match tones {
                    Some(_) => '\u{22ef}',
                    None => crate::widgets::scm_menu::ICON_ELLIPSIS,
                };
                crate::widgets::header_pill::render(
                    buf,
                    more_x,
                    inner.y,
                    more_glyph,
                    cx.theme,
                    more_hovered,
                );
            }
        }

        // Non-repo workspace: render the "No repository detected" card -
        // bordered card with illustration, title, description, primary
        // (Initialize Repository) and secondary (Open Folder) buttons,
        // plus a "Learn more about Git" help link. Mirrors the reference
        // design the user supplied.
        if !self.status.in_repo {
            self.last_init_repo_button_area = Rect::default();
            self.nested_repo_button_areas.clear();
            self.last_hero_area = Rect::default();
            self.render_no_repo_empty_state(cx, inner, buf);
            // With several folders open, the OTHER folders' repositories
            // stay reachable from the empty state too (#161): the
            // overview paints over the card's top rows.
            self.render_repositories_section(cx, inner, inner.y + 2, buf);
            return;
        }
        // Repo path: the hero and the card's buttons are only for the empty
        // state, and a button area left from its last frame would take a
        // click meant for what is drawn there now (#2736).
        self.last_hero_area = Rect::default();
        self.last_init_repo_button_area = Rect::default();
        self.nested_repo_button_areas.clear();

        // Row 1: branch row — a green branch glyph plus the branch name,
        // right under the SOURCE CONTROL header rather than a blank row
        // down, so the message area keeps the rows.
        let mut y = inner.y + 1;
        y = self.render_repositories_section(cx, inner, y, buf);
        if y >= inner.y + inner.height {
            return;
        }
        let mut spans: Vec<Span> = Vec::with_capacity(5);
        // Codicon `cod-source-control` (U+EA68, verified against the
        // upstream codicon mapping.json AND the Nerd Fonts CSS) — the
        // Y-fork branch glyph in cyan, matching VS Code's mockup.
        // U+EB14 was wrong: that's `cod-link-external`, the share-arrow
        // the user spotted; ACTIVITY_SOURCE_CONTROL in icons.rs had the
        // same mis-pin and is fixed in the same commit.
        // Croft Loch keeps the accent for focus and selection: the glyph is
        // a muted icon beside the branch name.
        spans.push(Span::styled(
            "\u{ea68} ",
            Style::default().fg(match tones {
                Some(t) => t.muted(),
                None => cx.theme.ui(Color::Rgb(0x88, 0xc0, 0xd0)),
            }),
        ));
        let label = self.status.head_label().to_string();
        // The glyph (2 cells) plus the name is the clickable target that
        // opens the branch picker, clamped to the panel width.
        let branch_w = (2 + label.chars().count() as u16).min(inner.width);
        self.last_branch_area = Rect {
            x: inner.x,
            y,
            width: branch_w,
            height: 1,
        };
        spans.push(Span::styled(
            label,
            Style::default()
                .fg(tones.map_or_else(|| cx.theme.ui(Color::White), |t| t.text()))
                .add_modifier(Modifier::BOLD),
        ));
        // What git stopped in the middle of (#1356): the ⋯ menu holds its
        // Continue / Abort.
        if let Some(op) = self.status.operation {
            spans.push(Span::styled(
                format!("  {}", op.label()),
                Style::default()
                    .fg(cx.theme.ui(Color::Rgb(0xeb, 0xcb, 0x8b)))
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if self.status.ahead > 0 {
            spans.push(Span::styled(
                format!("  \u{2191}{}", self.status.ahead),
                Style::default().fg(cx.theme.ui(Color::Rgb(0xa3, 0xbe, 0x8c))),
            ));
        }
        if self.status.behind > 0 {
            spans.push(Span::styled(
                format!("  \u{2193}{}", self.status.behind),
                Style::default().fg(cx.theme.ui(Color::Rgb(0xeb, 0xcb, 0x8b))),
            ));
        }
        buf.set_line(inner.x, y, &Line::from(spans), inner.width);
        y += 1;

        // 历史详情态：COMMIT 只读显示 message(s)，CHANGES 显示当前查看的
        // commit 或比较两端的改动文件；退出详情后恢复工作区提交区与列表。
        if self.detail.is_some() {
            self.render_commit_detail(cx, inner, y, buf);
            return;
        }

        // The commit composer's section header: like CHANGES and COMMITS,
        // its chevron folds the block and a click on the row toggles it.
        if y >= inner.y + inner.height {
            return;
        }
        let commit_header_rect = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        self.commit_header_area = commit_header_rect;
        crate::widgets::surface::paint_section_header(
            buf,
            commit_header_rect,
            cx.theme,
            !self.commit_collapsed,
            COMMIT_SECTION_LABEL,
            &[],
            crate::widgets::hover::contains(commit_header_rect, cx.pointer),
        );
        y += 1;

        if !self.commit_collapsed {
            // Rows y..y+3: commit-message input, a rounded box one row per
            // message line (unpinned: at least `MESSAGE_DEFAULT_ROWS`, up to
            // MESSAGE_MAX_ROWS, then it scrolls; dragged: `message_rows` up
            // to the layout's `max_message_rows`, which may exceed that cap).
            if y + 3 > inner.y + inner.height {
                return;
            }
            let line_count = self.message.split('\n').count();
            // Below the box: the Commit button, the feedback line when there is
            // one, the separator and the change-list rows. A long message gives
            // up rows (and scrolls) before any of those do; a short panel still
            // gets a one-line box. The button is one row under the soft
            // (surfaces) theme and three under a boxed theme, where the rounded
            // button needs its corner rows. The list's reserve is the rows it
            // actually has, up to `MESSAGE_LIST_MIN_ROWS`, so a folded list
            // does not hold empty rows against the message box.
            let button_h: u16 = if tones.is_some() { 1 } else { 3 };
            let list_rows = self.list_layout().len().max(1) as u16;
            let list_reserve = list_rows.min(MESSAGE_LIST_MIN_ROWS);
            let feedback_rows = if self.commit_feedback.is_some() { 2 } else { 0 };
            let below = button_h + feedback_rows + 1 + list_reserve;
            let left = inner.y + inner.height - y;
            // 拖拽上限由实际可用空间决定（不只是自动增长的 MESSAGE_MAX_ROWS），
            // 下方仍为 Commit 按钮、反馈、分隔条和最少列表行留出空间。
            let max_box = left.saturating_sub(below).max(3).min(left);
            let max_rows = max_box.saturating_sub(2).max(MESSAGE_MIN_ROWS);
            self.max_message_rows = max_rows;
            let shown_rows = match self.message_rows {
                Some(rows) => rows.clamp(MESSAGE_MIN_ROWS, max_rows),
                None => (line_count.clamp(1, MESSAGE_MAX_ROWS) as u16)
                    .max(MESSAGE_DEFAULT_ROWS)
                    .min(max_rows),
            };
            let input_box = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: (shown_rows + 2).min(max_box).min(left),
            };
            self.last_input_area = input_box;
            let input_border_style = if cx.focused && self.keys == KeyStop::Message {
                Style::default().fg(accent)
            } else {
                Style::default().fg(cx.theme.ui(Color::Rgb(0x60, 0x68, 0x78)))
            };
            let input_block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(input_border_style);
            let input_inner = input_block.inner(input_box);
            // Croft Loch: a raised well with a hairline edge (the rim at rest,
            // the accent while it has the keyboard) in place of the rounded line
            // box. The inner rect is the box's, so the text and the caret land on
            // the same cells.
            let field_focused = cx.focused && self.keys == KeyStop::Message;
            match tones {
                Some(t) => crate::widgets::surface::paint_field(
                    buf,
                    input_box,
                    t,
                    if field_focused { t.accent() } else { t.rim() },
                ),
                None => input_block.render(input_box, buf),
            }
            if input_inner.width > 0 && input_inner.height > 0 {
                let content_y = input_inner.y;
                // 1-cell left padding inside the rounded border, and clamp the
                // available text width to `input_inner.width - 2` so the
                // string can never overflow past the right border into the
                // editor pane. The previous `buf.set_string` call had no width
                // cap and bled "r = push)" past the sidebar's right edge into
                // the editor area on narrow sidebar widths, which the user
                // reported as the placeholder visibly leaking out of the box.
                let text_x = input_inner.x + 1;
                let text_max = (input_inner.width as usize).saturating_sub(2);
                if self.message.is_empty() {
                    self.message_scroll = 0;
                    self.message_line_scroll = 0;
                    self.message_scroll_detached = false;
                    if let Some(t) = tones {
                        // Croft Loch: "Message" in the muted ink, and the keys
                        // as a faint hint at the field's right edge, as long a
                        // hint as fits whole: never cut mid-word.
                        buf.set_stringn(
                            text_x,
                            content_y,
                            COMMIT_PLACEHOLDER,
                            text_max,
                            Style::default()
                                .fg(t.muted())
                                .add_modifier(Modifier::ITALIC),
                        );
                        if let Some(hint) = commit_placeholder_hint(text_max) {
                            let w = unicode_width::UnicodeWidthStr::width(hint);
                            buf.set_string(
                                text_x + (text_max - w) as u16,
                                content_y,
                                hint,
                                Style::default().fg(t.faint()),
                            );
                        }
                    } else {
                        buf.set_stringn(
                            text_x,
                            content_y,
                            "Message (Enter = new line)",
                            text_max,
                            Style::default()
                                .fg(Color::Rgb(
                                    INPUT_PROMPT_RGB.0,
                                    INPUT_PROMPT_RGB.1,
                                    INPUT_PROMPT_RGB.2,
                                ))
                                .add_modifier(Modifier::ITALIC),
                        );
                    }
                } else {
                    // Horizontal scroll: keep the caret inside the box so a
                    // message wider than the input (e.g. a pasted path) stays
                    // editable. Without this the box always shows byte 0, the
                    // caret falls off the right edge, and edits at the tail are
                    // invisible — the field reads as frozen. Vertical scroll
                    // does the same for the caret's line in a long message.
                    let (line, cursor) = self.caret_line_col();
                    if cursor < self.message_scroll {
                        self.message_scroll = cursor;
                    } else if text_max > 0 && cursor > self.message_scroll + text_max {
                        self.message_scroll = cursor - text_max;
                    }
                    let rows = input_inner.height as usize;
                    let max_scroll = line_count.saturating_sub(rows);
                    if self.message_scroll_detached {
                        // 鼠标滚轮滚动后保持用户滚到的位置，不把光标行拉回。
                        self.message_line_scroll = self.message_line_scroll.min(max_scroll);
                    } else {
                        if line < self.message_line_scroll {
                            self.message_line_scroll = line;
                        } else if line >= self.message_line_scroll + rows {
                            self.message_line_scroll = line + 1 - rows;
                        }
                        self.message_line_scroll = self.message_line_scroll.min(max_scroll);
                    }
                    for (row, text) in self
                        .message
                        .split('\n')
                        .skip(self.message_line_scroll)
                        .take(rows)
                        .enumerate()
                    {
                        let visible: String = text
                            .chars()
                            .skip(self.message_scroll)
                            .take(text_max)
                            .collect();
                        buf.set_stringn(
                            text_x,
                            content_y + row as u16,
                            &visible,
                            text_max,
                            Style::default()
                                .fg(tones.map_or_else(|| cx.theme.ui(Color::White), |t| t.text())),
                        );
                    }
                }
            }
            y += input_box.height;

            // Rows y..y+button_h: chunky split-button — wide "Commit" main +
            // narrow chevron caret. The caret reveals a "Commit & Push"
            // dropdown so users have the same affordance VS Code surfaces.
            // Narrow panels skip the split and render a plain Commit button so
            // the caret never collides with the label.
            if y + button_h > inner.y + inner.height {
                return;
            }
            // Black theme: brand-teal Commit button; Croft Dark keeps VS Code blue.
            let (blue, white) = primary_button_colors(cx.theme, cx.theme.gradient());
            let split_caret_w: u16 = 3;
            let split_gap_w: u16 = 1;
            if inner.width >= 16 + split_caret_w + split_gap_w {
                let main_w = inner.width.saturating_sub(split_caret_w + split_gap_w);
                let main_area = Rect {
                    x: inner.x,
                    y,
                    width: main_w,
                    height: button_h,
                };
                let caret_area = Rect {
                    x: inner.x + main_w + split_gap_w,
                    y,
                    width: split_caret_w,
                    height: button_h,
                };
                self.last_button_area = main_area;
                self.last_commit_caret_area = caret_area;
                // Nerd Fonts `cod-check` (U+EAB2, verified against
                // ryanoasis/nerd-fonts glyphnames.json v3.4.0) — the same crisp
                // codicon VS Code paints on its Commit button, replacing the
                // generic Unicode check that did not match the dropdown glyphs.
                if tones.is_some() {
                    self.render_soft_split_button(cx, buf, main_area, caret_area);
                } else {
                    render_rounded_button(buf, main_area, "\u{eab2} Commit", blue, white);
                    render_rounded_button(buf, caret_area, "▾", blue, white);
                }
            } else {
                let button_area = Rect {
                    x: inner.x,
                    y,
                    width: inner.width,
                    height: button_h,
                };
                self.last_button_area = button_area;
                let hovered = crate::widgets::hover::contains(button_area, cx.pointer);
                render_button(buf, button_area, "Commit", blue, white, cx.theme, hovered);
            }
            y += button_h;

            // Optional feedback line: its first line only, cut at the panel's
            // edge. Git's output runs to several lines and past any sidebar, and
            // an uncapped `set_string` painted it across the editor (#858).
            // Leave the separator and the change-list rows their room.
            let reserved_rows = 1 + list_reserve;
            let feedback_space = inner
                .bottom()
                .saturating_sub(y)
                .saturating_sub(reserved_rows);
            if let Some(msg) = self.commit_feedback.as_ref()
                && feedback_space > 0
            {
                let style = if self.commit_feedback_is_error {
                    Style::default().fg(cx.theme.ui(Color::Rgb(0xe7, 0x70, 0x70)))
                } else {
                    Style::default().fg(cx.theme.ui(Color::Rgb(0xa3, 0xbe, 0x8c)))
                };
                // git's headline (#858), wrapped to the panel: a refusal ran on
                // past its edge into the editor, which painted over it (#989).
                let line = crate::git::headline(msg);
                let max_rows = FEEDBACK_MAX_ROWS.min(usize::from(feedback_space));
                let rows = wrap_feedback(line, inner.width as usize, max_rows);
                for row in &rows {
                    buf.set_stringn(inner.x, y, row, inner.width as usize, style);
                    y += 1;
                }
                if rows.len() < usize::from(feedback_space) {
                    y += 1;
                }
            }

            // Thin separator line; it is also the drag grip for the message
            // area (a press on it starts a resize drag), so it lifts to the
            // accent under the pointer.
            if y >= inner.y + inner.height {
                return;
            }
            // Croft Loch: a hairline seam hugging the list below, not a line
            // twice as bright as every other seam in the side bar.
            self.last_message_splitter = paint_message_splitter(buf, cx, tones, inner, y);
            y += 1;
        }

        // List of changes.
        if y >= inner.y + inner.height {
            return;
        }
        let list_area = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: inner.y + inner.height - y,
        };
        self.last_list_area = list_area;
        let (open_lines, folded_lines, viewport) = self.visible_list_layout();
        let list_h = list_area.height as usize;
        let folded_visible = folded_lines.len().min(list_h);
        let total = open_lines.len();
        if list_area.height == 0 {
            return;
        }
        if self.scroll > total.saturating_sub(viewport) {
            self.scroll = total.saturating_sub(viewport);
        }

        // The scrollbar belongs to the open rows' scrolling region above the
        // folded headers pinned to the bottom.
        let scrollbar_area = Rect {
            x: list_area.x + list_area.width.saturating_sub(1),
            y: list_area.y,
            width: u16::from(list_area.width > 0),
            height: viewport as u16,
        };
        let scrollbar_metrics =
            scrollbar::vertical_metrics(scrollbar_area, total, viewport, self.scroll);
        if let Some(m) = scrollbar_metrics {
            self.last_scrollbar = m.area;
        }
        let row_width = list_area
            .width
            .saturating_sub(u16::from(scrollbar_metrics.is_some()));

        if total == 0 && folded_visible == 0 {
            buf.set_stringn(
                list_area.x,
                list_area.y,
                "No changes",
                list_area.width as usize,
                Style::default().fg(tones.map_or(Color::DarkGray, |t| t.muted())),
            );
            return;
        }

        let end = (self.scroll + viewport).min(total);
        // Open-section rows scroll in the upper region; folded-section
        // headers sit in the bottom rows of the list area, right above
        // COMMITS, leaving the rows above them to the area above.
        let mut draws: Vec<(u16, ListLine)> = Vec::with_capacity(viewport + folded_visible);
        for idx in self.scroll..end {
            draws.push((
                list_area.y + (idx - self.scroll) as u16,
                open_lines[idx].clone(),
            ));
        }
        let pinned_start = folded_lines.len() - folded_visible;
        let pinned_y = list_area.y + viewport as u16;
        for (offset, line) in folded_lines[pinned_start..].iter().enumerate() {
            draws.push((pinned_y + offset as u16, line.clone()));
        }
        for (row_y, line) in draws {
            match line {
                ListLine::Header(section) => {
                    let (count, sec_add, sec_del) = self
                        .entries
                        .iter()
                        .filter(|e| e.kind.section() == section)
                        .fold((0usize, 0usize, 0usize), |(c, a, d), e| {
                            (c + 1, a + e.additions, d + e.deletions)
                        });
                    let open = !self.section_collapsed(section);
                    let chev = crate::widgets::surface::chevron(cx.theme, open);
                    let header_rect = Rect {
                        x: list_area.x,
                        y: row_y,
                        width: row_width,
                        height: 1,
                    };
                    let header_hovered = crate::widgets::hover::contains(header_rect, cx.pointer);
                    if let Some(t) = tones
                        && header_hovered
                    {
                        buf.set_style(
                            Rect {
                                width: row_width.saturating_sub(1).max(1),
                                ..header_rect
                            },
                            Style::default().bg(t.hover_on(t.chrome)),
                        );
                    }
                    let mut header_spans = match tones {
                        // Croft Loch: the side bar's section header (a muted
                        // codicon chevron, the label in body text) and a
                        // quiet count chip, muted on a faint lift.
                        Some(t) => vec![
                            Span::styled(format!("{chev} "), Style::default().fg(t.muted())),
                            Span::styled(
                                section_label(section),
                                Style::default()
                                    .fg(if header_hovered {
                                        t.strong()
                                    } else if open {
                                        t.text()
                                    } else {
                                        t.muted()
                                    })
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::raw("  "),
                            Span::styled(
                                format!(" {count} "),
                                Style::default().fg(t.muted()).bg(t.keycap_on(t.chrome())),
                            ),
                        ],
                        None => vec![
                            Span::styled(
                                format!("{chev} "),
                                Style::default().fg(cx.theme.ui(Color::Rgb(0xb0, 0xb8, 0xc8))),
                            ),
                            Span::styled(
                                section_label(section),
                                Style::default()
                                    .fg(Color::Rgb(
                                        SECTION_HEADER_RGB.0,
                                        SECTION_HEADER_RGB.1,
                                        SECTION_HEADER_RGB.2,
                                    ))
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::raw("  "),
                            Span::styled(
                                format!(" {count} "),
                                Style::default()
                                    .fg(cx.theme.ui(Color::White))
                                    .bg(cx.theme.ui(Color::Rgb(0x2a, 0x33, 0x42)))
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ],
                    };
                    if sec_add > 0 || sec_del > 0 {
                        header_spans.push(Span::raw("  "));
                        if sec_add > 0 {
                            header_spans.push(Span::styled(
                                format!("+{sec_add}"),
                                Style::default()
                                    .fg(Color::Rgb(
                                        ADDITIONS_RGB.0,
                                        ADDITIONS_RGB.1,
                                        ADDITIONS_RGB.2,
                                    ))
                                    .add_modifier(Modifier::BOLD),
                            ));
                        }
                        if sec_add > 0 && sec_del > 0 {
                            header_spans.push(Span::raw(" "));
                        }
                        if sec_del > 0 {
                            header_spans.push(Span::styled(
                                format!("-{sec_del}"),
                                Style::default()
                                    .fg(Color::Rgb(
                                        DELETIONS_RGB.0,
                                        DELETIONS_RGB.1,
                                        DELETIONS_RGB.2,
                                    ))
                                    .add_modifier(Modifier::BOLD),
                            ));
                        }
                    }
                    // CHANGES 标题行右侧留出显示方式切换 icon 与 `↑ ↓` 切换
                    // 文件按钮的位置：标题、计数与增删统计不得画进按钮区域。
                    // 宽 15 列起三个按钮都画；12..15 列只画 ↑ ↓。
                    let changes_buttons = section == ChangeSection::Changes && row_width >= 12;
                    let changes_with_toggle = changes_buttons && row_width >= 15;
                    let header_w = if changes_with_toggle {
                        row_width.saturating_sub(7)
                    } else if changes_buttons {
                        row_width.saturating_sub(5)
                    } else {
                        row_width
                    };
                    buf.set_line(list_area.x, row_y, &Line::from(header_spans), header_w);
                    if changes_buttons {
                        let (toggle, prev, next) = paint_changes_header_buttons(
                            buf,
                            cx,
                            header_rect,
                            self.changes_view,
                        );
                        self.changes_view_btn = toggle;
                        self.changes_prev_btn = prev;
                        self.changes_next_btn = next;
                    }
                }
                ListLine::Dir {
                    section,
                    path,
                    name,
                    depth,
                    open,
                } => {
                    let row_rect = Rect {
                        x: list_area.x,
                        y: row_y,
                        width: row_width,
                        height: 1,
                    };
                    let selected = self
                        .selected_dir
                        .as_ref()
                        .is_some_and(|(sel_section, sel_path)| {
                            *sel_section == section && sel_path == &path
                        });
                    let full_row_rect = Rect {
                        x: area.x,
                        width: row_width.saturating_add(list_area.x.saturating_sub(area.x)),
                        ..row_rect
                    };
                    paint_change_dir_row(
                        buf,
                        cx,
                        row_rect,
                        full_row_rect,
                        &name,
                        depth,
                        open,
                        selected,
                        cx.focused && self.keys == KeyStop::List,
                    );
                }
                ListLine::Entry(entry_idx) => {
                    let entry = self.entries[entry_idx].clone();
                    self.paint_change_entry_row(
                        buf,
                        cx,
                        area.x,
                        list_area,
                        row_width,
                        row_y,
                        entry_idx,
                        &entry,
                        None,
                        &mut clipped,
                    );
                }
                ListLine::TreeEntry { idx, depth } => {
                    let entry = self.entries[idx].clone();
                    self.paint_change_entry_row(
                        buf,
                        cx,
                        area.x,
                        list_area,
                        row_width,
                        row_y,
                        idx,
                        &entry,
                        Some(depth),
                        &mut clipped,
                    );
                }
            }
        }
        self.clipped = clipped;
        if let Some(metrics) = scrollbar_metrics {
            scrollbar::render_vertical_on_chrome(buf, metrics, cx.focused, cx.theme);
        }
    }

    /// 画一条 CHANGES 文件行（工作区与历史详情共用）：选中/多选/悬停背景、
    /// 文件图标、名称与右侧状态徽章；工作区选中行还画 stage/unstage/discard
    /// 动作图标。`tree_depth` 为 Some 时按 tree 模式缩进并只显示文件名。
    #[allow(clippy::too_many_arguments)]
    fn paint_change_entry_row(
        &mut self,
        buf: &mut Buffer,
        cx: &ViewCx,
        panel_x: u16,
        list_area: Rect,
        row_width: u16,
        row_y: u16,
        entry_idx: usize,
        entry: &ChangeEntry,
        tree_depth: Option<usize>,
        clipped: &mut Vec<usize>,
    ) {
        let tones = crate::theme::tones(cx.theme);
        let in_detail = self.detail.is_some();
        let selected_bg = cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78));
        let row_rect = Rect {
            x: list_area.x,
            y: row_y,
            width: row_width,
            height: 1,
        };
        let is_primary = if in_detail {
            self.detail_selected == Some(entry_idx)
        } else {
            self.selected_change == Some(entry_idx)
        };
        let is_in_multi = !in_detail && self.multi_selection.contains(&entry_idx);
        // Multi-selected rows all carry the VS Code list-active blue bg so a
        // Cmd+A → Cmd+S sweep makes its scope visible; the primary row (the
        // one driving the diff) keeps the brightest tone, secondary rows a
        // slightly dimmer one so the user still sees which file the editor
        // is bound to.
        //
        // Croft Loch: the one selected-row anatomy (band plus the accent bar
        // in the pane's left padding column, greyed while the list does not
        // have the keyboard), and a softer tint of the band for the rest of a
        // multi-row selection instead of the legacy navy.
        if let Some(t) = tones
            && is_primary
        {
            crate::widgets::surface::paint_selected_row(
                buf,
                Rect {
                    x: panel_x,
                    width: row_width.saturating_add(list_area.x.saturating_sub(panel_x)),
                    ..row_rect
                },
                t,
                t.chrome,
                cx.focused && self.keys == KeyStop::List,
            );
        }
        let row_bg = if is_primary {
            tones.is_none().then_some(selected_bg)
        } else if is_in_multi {
            Some(match tones {
                Some(t) => crate::gradient::rgb_color(crate::gradient::lerp_rgb(
                    t.chrome, t.accent, 0.12,
                )),
                None => cx.theme.ui(Color::Rgb(0x1f, 0x3a, 0x5c)),
            })
        } else {
            crate::widgets::hover::row_hover_bg(row_rect, cx.pointer, cx.theme)
        };
        let is_selected = is_primary;
        if let Some(bg) = row_bg {
            let row_bg_style = Style::default().bg(bg);
            for rx in 0..row_rect.width {
                buf[(row_rect.x + rx, row_rect.y)]
                    .set_symbol(" ")
                    .set_style(row_bg_style);
            }
        }
        let path_str = entry.path.as_str();
        let is_dir = path_str.ends_with('/');
        let icon = if is_dir {
            icons::FOLDER_CLOSED
        } else {
            let basename = std::path::Path::new(path_str)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path_str.to_string());
            let suffix = std::path::Path::new(&basename)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            icons::for_path(&basename, &suffix)
        };
        let badge = entry.kind.badge();
        let badge_str = badge.to_string();
        let badge_w: u16 = 1;
        let row_padding: u16 = 1;
        let badge_x = row_rect
            .x
            .saturating_add(row_rect.width.saturating_sub(badge_w + row_padding));
        let mut badge_style = Style::default()
            .fg(badge_color(entry.kind, cx.theme))
            .add_modifier(Modifier::BOLD);
        let mut icon_style = Style::default().fg(cx.theme.icon_fg(icon.color));
        let mut path_style = Style::default().fg(cx.theme.ui(Color::White));
        if let Some(bg) = row_bg {
            badge_style = badge_style.bg(bg);
            icon_style = icon_style.bg(bg);
            path_style = path_style.bg(bg);
        }
        if row_rect.width > badge_w + row_padding + 4 {
            buf.set_string(badge_x, row_y, badge_str.as_str(), badge_style);
        }
        // Tree 模式下文件行比平铺多缩进：目录行在 depth 处画折叠箭头，
        // 文件图标与同级目录的文件夹图标对齐（箭头 + 空格占 2 列）。
        let icon_x = row_rect.x.saturating_add(1).saturating_add(
            tree_depth.map_or(0, |depth| {
                (depth as u16).saturating_mul(2).saturating_add(2)
            }),
        );
        if icon_x < badge_x {
            buf.set_string(icon_x, row_y, icon.glyph.to_string(), icon_style);
        }
        let text_x = icon_x.saturating_add(2);
        // Reserve a 4-cell strip before the badge for inline action icons on
        // the selected row. An unstaged row gets [discard][gap][stage]; a
        // staged row gets the single [unstage] minus, mirroring VS Code
        // (staged changes only offer Unstage; the Changes section offers
        // Discard + Stage).
        let is_staged = entry.kind.section() == ChangeSection::Staged;
        let text_w_unreserved = badge_x.saturating_sub(text_x).saturating_sub(1);
        let show_actions = !in_detail && is_selected && text_w_unreserved > ROW_ACTIONS_WIDTH;
        let text_w_reserved = if show_actions { ROW_ACTIONS_WIDTH } else { 0 };
        let text_w = text_w_unreserved.saturating_sub(text_w_reserved);
        if let Some(t) = tones
            && text_w > 0
        {
            let mut spans = Vec::new();
            if tree_depth.is_some() {
                spans.push(Span::styled(
                    entry_basename(path_str).to_string(),
                    path_style.fg(t.text()),
                ));
            } else {
                // Croft Loch: the file name in body text, then its folder in
                // the muted ink, as VS Code lists changes, so the eye finds
                // the file before the path.
                let trimmed = path_str.trim_end_matches('/');
                let (dir, name) = match trimmed.rsplit_once('/') {
                    Some((dir, name)) if !is_dir => (Some(dir), name),
                    _ => (None, path_str),
                };
                spans.push(Span::styled(name.to_string(), path_style.fg(t.text())));
                if let Some(dir) = dir {
                    spans.push(Span::styled(format!(" {dir}"), path_style.fg(t.muted())));
                }
            }
            let line = Line::from(spans);
            if line.width() > usize::from(text_w) {
                clipped.push(entry_idx);
            }
            buf.set_line(text_x, row_y, &line, text_w);
            if line.width() > usize::from(text_w) {
                crate::widgets::surface::mark_clipped(buf, text_x, row_y, text_w);
            }
        } else if text_w > 0 {
            let label = if tree_depth.is_some() {
                entry_basename(path_str).to_string()
            } else {
                path_str.to_string()
            };
            let label_w = unicode_width::UnicodeWidthStr::width(label.as_str());
            if label_w > usize::from(text_w) {
                clipped.push(entry_idx);
            }
            let path_para = Paragraph::new(label).style(path_style);
            path_para.render(
                Rect {
                    x: text_x,
                    y: row_y,
                    width: text_w,
                    height: 1,
                },
                buf,
            );
            if label_w > usize::from(text_w) {
                crate::widgets::surface::mark_clipped(buf, text_x, row_y, text_w);
            }
        }
        if show_actions {
            let action_fg = tones.map_or_else(
                || cx.theme.ui(Color::Rgb(0xd4, 0xd9, 0xe2)),
                |t| t.text(),
            );
            let mut action_style = Style::default().fg(action_fg);
            if let Some(bg) = row_bg {
                action_style = action_style.bg(bg);
            }
            let cell = |x: u16| Rect {
                x,
                y: row_y,
                width: 1,
                height: 1,
            };
            if is_staged {
                let unstage_x = badge_x - 2;
                buf.set_string(
                    unstage_x,
                    row_y,
                    UNSTAGE_GLYPH.to_string(),
                    action_style,
                );
                self.last_row_actions = Some(RowActionAreas {
                    entry_idx,
                    discard: Rect::default(),
                    stage: Rect::default(),
                    unstage: cell(unstage_x),
                });
            } else {
                let discard_x = badge_x - 4;
                let stage_x = badge_x - 2;
                buf.set_string(
                    discard_x,
                    row_y,
                    DISCARD_GLYPH.to_string(),
                    action_style,
                );
                buf.set_string(stage_x, row_y, STAGE_GLYPH.to_string(), action_style);
                self.last_row_actions = Some(RowActionAreas {
                    entry_idx,
                    discard: cell(discard_x),
                    stage: cell(stage_x),
                    unstage: Rect::default(),
                });
            }
        }
    }

    /// 历史详情态的画法：COMMIT 只读显示 message(s)，CHANGES 显示改动文件。
    /// 文件行与工作区列表的外观一致，但没有 stage/unstage/discard 动作。
    pub(super) fn render_commit_detail(
        &mut self,
        cx: &ViewCx,
        inner: Rect,
        mut y: u16,
        buf: &mut Buffer,
    ) {
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        if inner.width == 0 || y >= inner.y + inner.height {
            return;
        }
        let tones = crate::theme::tones(cx.theme);
        let accent = if cx.theme.gradient() {
            crate::gradient::rgb_color(crate::gradient::INNER_ACCENT)
        } else {
            cx.theme.ui(Color::Rgb(0x4e, 0x9a, 0xff))
        };

        // COMMIT 标题：详情态与工作区一样可折叠（点击标题或按 B）；右侧
        // 始终显示当前短标识与关闭按钮。
        let commit_open = !self.commit_collapsed;
        let header_rect = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        self.commit_header_area = header_rect;
        let header_hovered = crate::widgets::hover::contains(header_rect, cx.pointer);
        crate::widgets::surface::paint_section_header(
            buf,
            header_rect,
            cx.theme,
            commit_open,
            COMMIT_SECTION_LABEL,
            &[],
            header_hovered,
        );
        // 默认窄侧栏放不下“提交人 + 完整北京时间”与短标识、关闭按钮同在
        // 标题行：空间足够时全部放标题行，否则标题行显示提交人，完整北京
        // 时间换到紧邻的下一行（折叠时不显示元信息，保持标题贴底行为）。
        let mut wrapped_meta: Option<String> = None;
        if inner.width >= 2 {
            let close_x = inner.x + inner.width - 1;
            let close_rect = Rect {
                x: close_x,
                y,
                width: 1,
                height: 1,
            };
            self.detail_close_area = close_rect;
            let close_hovered = crate::widgets::hover::contains(close_rect, cx.pointer);
            let close_style = match tones {
                Some(t) => Style::default().fg(if close_hovered { t.strong() } else { t.muted() }),
                None => Style::default().fg(if close_hovered {
                    cx.theme.ui(Color::White)
                } else {
                    cx.theme.ui(Color::Rgb(0x9a, 0xa4, 0xb4))
                }),
            };
            buf.set_string(close_x, y, "\u{2715}", close_style);
            let label = detail.mode.short_label();
            let label_w = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;
            let title_end =
                inner.x + 2 + unicode_width::UnicodeWidthStr::width(COMMIT_SECTION_LABEL) as u16;
            let avail = close_x
                .saturating_sub(1)
                .saturating_sub(title_end.saturating_add(1));
            let label_style = match tones {
                Some(t) => Style::default().fg(t.muted()),
                None => Style::default().fg(cx.theme.ui(Color::Rgb(0x88, 0xc0, 0xd0))),
            };
            let label_x = if label_w > 0 && label_w <= avail {
                let label_x = close_x.saturating_sub(1).saturating_sub(label_w);
                buf.set_string(label_x, y, &label, label_style);
                Some(label_x)
            } else {
                None
            };
            // 历史详情标题在 COMMIT 与右侧短标识之间显示提交人与详细北京
            // 时间。宽度足够时作者在左、时间靠右同排；否则标题行显示作者
            // （过长则截断），完整时间留给下一行，短标识与关闭按钮始终保留。
            if let Some(meta) = detail.meta.as_ref() {
                if !self.commit_collapsed {
                    let meta_start = title_end.saturating_add(1);
                    let meta_limit =
                        label_x.map_or(close_x.saturating_sub(1), |x| x.saturating_sub(1));
                    let meta_avail = meta_limit.saturating_sub(meta_start);
                    // 切换详情时旧标题的提交人/时间长度可能更长，先清掉元
                    // 信息区的旧符号（保留 hover/close 区域）。
                    for x in meta_start..meta_limit {
                        buf[(x, y)].set_symbol(" ");
                    }
                    let when = crate::git::commit_datetime_label(meta.timestamp);
                    let time_w = unicode_width::UnicodeWidthStr::width(when.as_str()) as u16;
                    let author = meta.author.trim();
                    let author_w = unicode_width::UnicodeWidthStr::width(author) as u16;
                    if !author.is_empty()
                        && meta_avail >= author_w.saturating_add(2).saturating_add(time_w)
                    {
                        let time_x = meta_limit.saturating_sub(time_w);
                        buf.set_string(meta_start, y, author, label_style);
                        buf.set_string(time_x, y, &when, label_style);
                    } else {
                        if !author.is_empty() && meta_avail > 0 {
                            let shown = crate::widgets::commit_filter::ellipsize(
                                author,
                                usize::from(meta_avail),
                            );
                            buf.set_string(meta_start, y, &shown, label_style);
                        }
                        wrapped_meta = Some(when);
                    }
                }
            }
        }
        y += 1;
        if y >= inner.y + inner.height {
            return;
        }
        if let Some(when) = wrapped_meta {
            if !self.commit_collapsed && inner.width > 1 {
                let avail = inner.width.saturating_sub(1);
                let shown = crate::widgets::commit_filter::ellipsize(&when, usize::from(avail));
                let style = match tones {
                    Some(t) => Style::default().fg(t.muted()),
                    None => Style::default().fg(cx.theme.ui(Color::Rgb(0x88, 0xc0, 0xd0))),
                };
                // 详情加载完成前该行可能是消息框顶线的位置，先清掉整行旧
                // 符号，避免上一帧残留字符出现在时间行。
                for x in inner.x..inner.x + inner.width {
                    buf[(x, y)].set_symbol(" ");
                }
                buf.set_string(inner.x + 1, y, &shown, style);
                y += 1;
                if y >= inner.y + inner.height {
                    return;
                }
            }
        }

        // 只读 message 框：默认高度随消息行数展开（不再封顶在 MESSAGE_MAX_ROWS，
        // 直到为分隔线和 CHANGES 留出空间为止），也可拖动下方分隔条调整（使用
        // 独立的 `detail_message_rows`，与工作区提交框共用同一种分隔条拖拽
        // 手势，互不影响高度）；超出可见行数可用键盘滚动、悬浮查看完整消息。
        // 面板够高时为分隔线和 CHANGES 标题/至少一行文件留空间，避免长
        // message 把文件列表完全挤掉。
        if !self.commit_collapsed {
            let lines = detail.message_lines();
            let rem = inner.bottom().saturating_sub(y);
            let message_box_h = if rem >= 3 {
                // 分隔线 1 行 + CHANGES 标题 1 行（空间足够时再留一行文件）。
                let reserve = if rem >= 6 {
                    3
                } else if rem >= 4 {
                    2
                } else {
                    0
                };
                let max_box = rem.saturating_sub(reserve).max(3.min(rem)).min(rem);
                let max_rows = max_box.saturating_sub(2).max(MESSAGE_MIN_ROWS);
                self.max_message_rows = max_rows;
                let wanted_rows = match self.detail_message_rows {
                    Some(rows) => rows.clamp(MESSAGE_MIN_ROWS, max_rows),
                    None => lines.len().clamp(1, max_rows as usize) as u16,
                };
                let wanted = wanted_rows + 2;
                let box_h = wanted.min(max_box).min(rem).max(3.min(rem));
                let box_rect = Rect {
                    x: inner.x,
                    y,
                    width: inner.width,
                    height: box_h,
                };
                self.last_input_area = box_rect;
                let focused = cx.focused && self.keys == KeyStop::Message;
                let input_border_style = if focused {
                    Style::default().fg(accent)
                } else {
                    Style::default().fg(cx.theme.ui(Color::Rgb(0x60, 0x68, 0x78)))
                };
                let input_block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(input_border_style);
                match tones {
                    Some(t) => crate::widgets::surface::paint_field(
                        buf,
                        box_rect,
                        t,
                        if focused { t.accent() } else { t.rim() },
                    ),
                    None => input_block.render(box_rect, buf),
                }
                let visible_rows = box_h.saturating_sub(2) as usize;
                let max_scroll = lines.len().saturating_sub(visible_rows);
                if self.detail_message_scroll > max_scroll {
                    self.detail_message_scroll = max_scroll;
                }
                let text_x = box_rect.x + 2;
                let content_y = box_rect.y + 1;
                let text_max = box_rect.width.saturating_sub(4) as usize;
                let text_style = Style::default()
                    .fg(tones.map_or_else(|| cx.theme.ui(Color::White), |t| t.text()));
                let placeholder_style = Style::default()
                    .fg(tones
                        .map_or_else(|| cx.theme.ui(Color::Rgb(0x88, 0x90, 0xa0)), |t| t.muted()))
                    .add_modifier(Modifier::ITALIC);
                let label_style = Style::default()
                    .fg(tones
                        .map_or_else(|| cx.theme.ui(Color::Rgb(0x88, 0xc0, 0xd0)), |t| t.accent()))
                    .add_modifier(Modifier::BOLD);
                for (row, line) in lines
                    .iter()
                    .skip(self.detail_message_scroll)
                    .take(visible_rows)
                    .enumerate()
                {
                    let (text, style) = match line {
                        super::detail::DetailMessageLine::Label(short) => {
                            (short.as_str(), label_style)
                        }
                        super::detail::DetailMessageLine::Text(text) => (text.as_str(), text_style),
                        super::detail::DetailMessageLine::Placeholder(text) => {
                            (*text, placeholder_style)
                        }
                        super::detail::DetailMessageLine::Blank => ("", text_style),
                    };
                    if text_max > 0 {
                        buf.set_stringn(text_x, content_y + row as u16, text, text_max, style);
                    }
                }
                box_h
            } else {
                0
            };
            y += message_box_h;
            // 只读消息框下的分隔条：与工作区提交框共享同一种绘制与拖拽抓手。
            if message_box_h > 0 && y < inner.bottom() {
                self.last_message_splitter = paint_message_splitter(buf, cx, tones, inner, y);
                y += 1;
            }
        }

        // CHANGES 区域：标题固定在顶部，文件行在其下滚动。
        let list_area = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: inner.bottom().saturating_sub(y),
        };
        self.last_list_area = list_area;
        if list_area.width == 0 || list_area.height == 0 {
            return;
        }
        let entries = detail.entries.clone();
        let detail_lines = change_list_lines(
            self.changes_view,
            ChangeSection::Changes,
            &entries,
            0..entries.len(),
            &self.collapsed_change_dirs,
        );
        if entries.is_empty() {
            buf.set_stringn(
                list_area.x,
                list_area.y,
                "No changes",
                list_area.width as usize,
                Style::default().fg(tones.map_or(Color::DarkGray, |t| t.muted())),
            );
            return;
        }
        let (count, total_add, total_del) =
            entries
                .iter()
                .fold((0usize, 0usize, 0usize), |(count, adds, dels), entry| {
                    (count + 1, adds + entry.additions, dels + entry.deletions)
                });
        let mut tail = vec![
            Span::raw("  "),
            Span::styled(
                format!(" {count} "),
                match tones {
                    Some(t) => Style::default().fg(t.muted()).bg(t.keycap_on(t.chrome())),
                    None => Style::default()
                        .fg(cx.theme.ui(Color::White))
                        .bg(cx.theme.ui(Color::Rgb(0x2a, 0x33, 0x42)))
                        .add_modifier(Modifier::BOLD),
                },
            ),
        ];
        if total_add > 0 || total_del > 0 {
            tail.push(Span::raw("  "));
            if total_add > 0 {
                tail.push(Span::styled(
                    format!("+{total_add}"),
                    Style::default()
                        .fg(Color::Rgb(
                            ADDITIONS_RGB.0,
                            ADDITIONS_RGB.1,
                            ADDITIONS_RGB.2,
                        ))
                        .add_modifier(Modifier::BOLD),
                ));
            }
            if total_add > 0 && total_del > 0 {
                tail.push(Span::raw(" "));
            }
            if total_del > 0 {
                tail.push(Span::styled(
                    format!("-{total_del}"),
                    Style::default()
                        .fg(Color::Rgb(
                            DELETIONS_RGB.0,
                            DELETIONS_RGB.1,
                            DELETIONS_RGB.2,
                        ))
                        .add_modifier(Modifier::BOLD),
                ));
            }
        }
        // CHANGES 标题可点击折叠：展开时在列表顶部，折叠后与工作区折叠
        // section 一样贴底停在 COMMITS 上方，只保留标题、数量和增删统计。
        let changes_open = !self.detail_changes_collapsed;
        let changes_y = if changes_open {
            list_area.y
        } else {
            list_area.y + list_area.height - 1
        };
        let changes_header = Rect {
            x: list_area.x,
            y: changes_y,
            width: list_area.width,
            height: 1,
        };
        let changes_hovered = crate::widgets::hover::contains(changes_header, cx.pointer);
        let changes_buttons = changes_header.width >= 12;
        let changes_with_toggle = changes_buttons && changes_header.width >= 15;
        let header_body = if changes_with_toggle {
            Rect {
                width: changes_header.width.saturating_sub(7),
                ..changes_header
            }
        } else if changes_buttons {
            Rect {
                width: changes_header.width.saturating_sub(5),
                ..changes_header
            }
        } else {
            changes_header
        };
        crate::widgets::surface::paint_section_header(
            buf,
            header_body,
            cx.theme,
            changes_open,
            section_label(ChangeSection::Changes),
            &tail,
            changes_hovered,
        );
        if changes_buttons {
            let (toggle, prev, next) =
                paint_changes_header_buttons(buf, cx, changes_header, self.changes_view);
            self.changes_view_btn = toggle;
            self.changes_prev_btn = prev;
            self.changes_next_btn = next;
        }
        if !changes_open {
            return;
        }
        let rows_area = Rect {
            x: list_area.x,
            y: list_area.y + 1,
            width: list_area.width,
            height: list_area.height.saturating_sub(1),
        };
        if rows_area.height == 0 {
            return;
        }
        let line_count = detail_lines.len();
        let viewport = rows_area.height as usize;
        let max_scroll = line_count.saturating_sub(viewport);
        if self.detail_scroll > max_scroll {
            self.detail_scroll = max_scroll;
        }
        let scrollbar_area = Rect {
            x: list_area.x + list_area.width.saturating_sub(1),
            y: rows_area.y,
            width: u16::from(list_area.width > 0),
            height: rows_area.height,
        };
        let scrollbar_metrics = scrollbar::vertical_metrics(
            scrollbar_area,
            line_count,
            viewport,
            self.detail_scroll,
        );
        if let Some(metrics) = scrollbar_metrics {
            self.last_scrollbar = metrics.area;
        }
        let row_width = list_area
            .width
            .saturating_sub(u16::from(scrollbar_metrics.is_some()));
        let end = (self.detail_scroll + viewport).min(line_count);
        for (offset, line) in detail_lines[self.detail_scroll..end].iter().enumerate() {
            let row_y = rows_area.y + offset as u16;
            match line {
                ListLine::Dir {
                    path,
                    name,
                    depth,
                    open,
                    ..
                } => {
                    let row_rect = Rect {
                        x: list_area.x,
                        y: row_y,
                        width: row_width,
                        height: 1,
                    };
                    let selected = self.detail_selected_dir.as_deref() == Some(path.as_str());
                    let full_row_rect = Rect {
                        x: self.last_area.x,
                        width: row_width
                            .saturating_add(list_area.x.saturating_sub(self.last_area.x)),
                        ..row_rect
                    };
                    paint_change_dir_row(
                        buf,
                        cx,
                        row_rect,
                        full_row_rect,
                        name,
                        *depth,
                        *open,
                        selected,
                        cx.focused && self.keys == KeyStop::List,
                    );
                }
                ListLine::Entry(idx) | ListLine::TreeEntry { idx, .. } => {
                    let tree_depth = match line {
                        ListLine::TreeEntry { depth, .. } => Some(*depth),
                        _ => None,
                    };
                    if let Some(entry) = entries.get(*idx).cloned() {
                        self.paint_change_entry_row(
                            buf,
                            cx,
                            self.last_area.x,
                            list_area,
                            row_width,
                            row_y,
                            *idx,
                            &entry,
                            tree_depth,
                            &mut Vec::new(),
                        );
                    }
                }
                ListLine::Header(_) => {}
            }
        }
        if let Some(metrics) = scrollbar_metrics {
            scrollbar::render_vertical_on_chrome(buf, metrics, cx.focused, cx.theme);
        }
    }
}

/// Test-only height the repository panel naturally uses, its border
/// included: the header, the repositories overview when shown, the branch
/// row, the commit composer (message field, Commit button, feedback,
/// divider) unless folded, and the change list as laid out now (a folded
/// section is just its header, an empty list its "No changes" row). The
/// live layout docks COMMITS at the bottom and lets the strip fill the rest,
/// so this is kept only for the sizing tests.
#[cfg(test)]
impl SourceControlPanel {
    pub fn natural_height(&self, outer_width: u16, soft_buttons: bool) -> u16 {
        self.natural_height_with_folds(outer_width, soft_buttons, true)
    }

    /// The height the panel would use with the commit composer and every
    /// change-list section open. Subtracting [`Self::natural_height`] from
    /// this is how many rows the current folds released.
    pub fn unfolded_natural_height(&self, outer_width: u16, soft_buttons: bool) -> u16 {
        self.natural_height_with_folds(outer_width, soft_buttons, false)
    }

    fn natural_height_with_folds(&self, outer_width: u16, soft_buttons: bool, folds: bool) -> u16 {
        let inner_width = outer_width.saturating_sub(2).max(1) as usize;
        let mut rows: u16 = 1; // SOURCE CONTROL header
        if self.repositories.len() >= 2 {
            // REPOSITORIES label + one row per repository + its spacer.
            rows = rows.saturating_add(2 + self.repositories.len() as u16);
        }
        rows = rows.saturating_add(1); // branch row
        rows = rows.saturating_add(1); // commit composer's section header
        if !(folds && self.commit_collapsed) {
            let line_count = self.message.split('\n').count();
            let shown_rows = match self.message_rows {
                // 拖拽后的高度可以超过自动增长上限（实时布局再按
                // `max_message_rows` clamp），自然高度按拖拽行数计算。
                Some(rows) => rows.max(MESSAGE_MIN_ROWS),
                None => (line_count.clamp(1, MESSAGE_MAX_ROWS) as u16).max(MESSAGE_DEFAULT_ROWS),
            };
            rows = rows.saturating_add(shown_rows + 2); // message field
            rows = rows.saturating_add(if soft_buttons { 1 } else { 3 }); // Commit button
            if let Some(msg) = self.commit_feedback.as_ref() {
                let line = crate::git::headline(msg);
                let wrapped = wrap_feedback(line, inner_width, FEEDBACK_MAX_ROWS);
                // Its rows plus the quiet row under them while there is room.
                rows = rows.saturating_add(wrapped.len() as u16 + 1);
            }
            rows = rows.saturating_add(1); // divider / resize grip
        }
        let list_rows = if folds {
            self.list_layout().len()
        } else {
            let mut sections = BTreeSet::new();
            for entry in &self.entries {
                sections.insert(entry.kind.section());
            }
            self.entries.len() + sections.len()
        };
        rows = rows.saturating_add(list_rows.max(1) as u16);
        rows.saturating_add(2) // outer border top and bottom
    }
}

/// Most rows a commit feedback message takes before it is cut with `…`.
pub(super) const FEEDBACK_MAX_ROWS: usize = 4;

/// `msg` broken into rows of at most `width` columns, at spaces where it can
/// be and mid-word where a word is wider than a row; at most `max_rows`,
/// the last ending in `…` when the message runs longer.
pub(super) fn wrap_feedback(msg: &str, width: usize, max_rows: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthStr as _;
    if width == 0 || max_rows == 0 {
        return Vec::new();
    }
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    for word in msg.split_whitespace() {
        let gap = usize::from(!row.is_empty());
        if row.width() + gap + word.width() <= width {
            if gap == 1 {
                row.push(' ');
            }
            row.push_str(word);
            continue;
        }
        if !row.is_empty() {
            rows.push(std::mem::take(&mut row));
        }
        for c in word.chars() {
            if row.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) > width {
                rows.push(std::mem::take(&mut row));
            }
            row.push(c);
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    if rows.len() > max_rows {
        rows.truncate(max_rows);
        let last = &mut rows[max_rows - 1];
        while last.width() + 1 > width {
            last.pop();
        }
        last.push('…');
    }
    rows
}

/// 画提交框 / 历史详情只读消息框下方的细分隔线，返回拖拽命中矩形（调用方
/// 记录到 `last_message_splitter`）；hover 时抬到强调色。
fn paint_message_splitter(
    buf: &mut Buffer,
    cx: &ViewCx,
    tones: Option<crate::theme::Tones>,
    inner: Rect,
    y: u16,
) -> Rect {
    let splitter_rect = Rect {
        x: inner.x,
        y,
        width: inner.width,
        height: 1,
    };
    let splitter_hovered = crate::widgets::hover::contains(splitter_rect, cx.pointer);
    let (sep_glyph, sep_style) = match tones {
        Some(t) => (
            "\u{2581}",
            Style::default().fg(if splitter_hovered {
                t.accent()
            } else {
                t.hairline()
            }),
        ),
        None => (
            "─",
            Style::default().fg(if splitter_hovered {
                cx.theme.ui(Color::Rgb(0x6e, 0x86, 0xa8))
            } else {
                cx.theme.ui(Color::Rgb(0x40, 0x48, 0x58))
            }),
        ),
    };
    for x in inner.x..inner.x + inner.width {
        buf.set_string(x, y, sep_glyph, sep_style);
    }
    splitter_rect
}

/// CHANGES 标题行“平铺 / tree”显示方式切换图标：`F`（Flat）表示平铺列表，
/// `T`（Tree）表示 tree（均为字母，不依赖特殊字体/私有区字符）。
/// 按钮上画的是点击后将切换到的目标视图：平铺模式显示 `T`（切到 tree），
/// tree 模式显示 `F`（切回平铺列表）。
pub(super) const CHANGES_FLAT_ICON: char = 'F';
pub(super) const CHANGES_TREE_ICON: char = 'T';

/// 在 CHANGES 标题行右侧绘制显示方式切换 icon 与 `↑ ↓` 切换文件按钮
/// （与 diff 标题栏的变更导航箭头同形），返回 `(toggle, prev, next)` 命中
/// 矩形。行宽不足 12 列时不画（三个都为空）；12..15 列只画 `↑ ↓`
/// （toggle 为空，与旧行为兼容）；15 列起三个都画。
fn paint_changes_header_buttons(
    buf: &mut Buffer,
    cx: &ViewCx,
    row: Rect,
    view: ChangesListView,
) -> (Rect, Rect, Rect) {
    if row.width < 12 || row.height == 0 {
        return (Rect::default(), Rect::default(), Rect::default());
    }
    let next_x = row.right().saturating_sub(2);
    let prev_x = next_x.saturating_sub(2);
    let prev = Rect {
        x: prev_x,
        y: row.y,
        width: 1,
        height: 1,
    };
    let next = Rect {
        x: next_x,
        y: row.y,
        width: 1,
        height: 1,
    };
    let tones = crate::theme::tones(cx.theme);
    let style_for = |rect: Rect| {
        let hovered = crate::widgets::hover::contains(rect, cx.pointer);
        match tones {
            Some(t) => Style::default().fg(if hovered { t.strong() } else { t.muted() }),
            None => Style::default().fg(if hovered {
                cx.theme.ui(Color::White)
            } else {
                cx.theme.ui(Color::Rgb(0xb0, 0xb8, 0xc8))
            }),
        }
    };
    buf.set_string(prev_x, row.y, "\u{2191}", style_for(prev));
    buf.set_string(next_x, row.y, "\u{2193}", style_for(next));
    if row.width < 15 {
        return (Rect::default(), prev, next);
    }
    let toggle_x = prev_x.saturating_sub(2);
    let toggle = Rect {
        x: toggle_x,
        y: row.y,
        width: 1,
        height: 1,
    };
    // 图标表示点击后的目标视图：平铺态指向 tree，tree 态指向平铺列表。
    let glyph = match view {
        ChangesListView::Flat => CHANGES_TREE_ICON,
        ChangesListView::Tree => CHANGES_FLAT_ICON,
    };
    buf.set_string(toggle_x, row.y, glyph.to_string(), style_for(toggle));
    (toggle, prev, next)
}

/// Tree 模式下的目录行（工作区与历史详情共用）：按 `depth` 缩进，画折叠
/// 箭头、打开/关闭文件夹图标与目录名，并处理选中/悬停背景。
#[allow(clippy::too_many_arguments)]
fn paint_change_dir_row(
    buf: &mut Buffer,
    cx: &ViewCx,
    row_rect: Rect,
    full_row_rect: Rect,
    name: &str,
    depth: usize,
    open: bool,
    selected: bool,
    list_has_focus: bool,
) {
    let tones = crate::theme::tones(cx.theme);
    let selected_bg = cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78));
    let row_bg = if selected {
        if let Some(t) = tones {
            crate::widgets::surface::paint_selected_row(
                buf,
                full_row_rect,
                t,
                t.chrome,
                list_has_focus,
            );
            None
        } else {
            Some(selected_bg)
        }
    } else {
        crate::widgets::hover::row_hover_bg(row_rect, cx.pointer, cx.theme)
    };
    if let Some(bg) = row_bg {
        let style = Style::default().bg(bg);
        for rx in 0..row_rect.width {
            let cell = &mut buf[(row_rect.x + rx, row_rect.y)];
            cell.set_symbol(" ");
            cell.set_style(style);
        }
    }
    let chev = crate::widgets::surface::chevron(cx.theme, open);
    let icon = if open {
        icons::FOLDER_OPEN
    } else {
        icons::FOLDER_CLOSED
    };
    let hovered = crate::widgets::hover::contains(row_rect, cx.pointer);
    let (chev_fg, name_fg) = match tones {
        Some(t) => (
            if hovered { t.text() } else { t.muted() },
            if selected || hovered { t.strong() } else { t.text() },
        ),
        None => (
            cx.theme.ui(Color::Rgb(0xb0, 0xb8, 0xc8)),
            cx.theme.ui(Color::White),
        ),
    };
    let mut chev_style = Style::default().fg(chev_fg);
    let mut icon_style = Style::default().fg(cx.theme.icon_fg(icon.color));
    let mut name_style = Style::default().fg(name_fg);
    if let Some(bg) = row_bg {
        chev_style = chev_style.bg(bg);
        icon_style = icon_style.bg(bg);
        name_style = name_style.bg(bg);
    }
    let base_x = row_rect
        .x
        .saturating_add(1)
        .saturating_add((depth as u16).saturating_mul(2));
    let avail = row_rect.right().saturating_sub(base_x);
    if avail == 0 {
        return;
    }
    let line = Line::from(vec![
        Span::styled(format!("{chev} "), chev_style),
        Span::styled(format!("{} ", icon.glyph), icon_style),
        Span::styled(name.to_string(), name_style),
    ]);
    buf.set_line(base_x, row_rect.y, &line, avail);
}
