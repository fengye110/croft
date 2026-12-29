//! launch.json 里 `$(getstring ...)` / `$(choice ...)` 指令的统一输入页面。
//!
//! 页面把所有指令一次性列在一个模态表单里：`getstring` 是可编辑文本字段，
//! `choice` 是横向选项；字段按 `Tab`/`↑`/`↓` 切换，`←`/`→` 切换选项，
//! `Enter` 提交、`Esc` 取消。带 `timeout` 的字段到期后自动采用默认值，当
//! 页面里所有字段都已按超时默认完成时表单返回自动提交信号，让启动过程继续。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;
use crate::widgets::input_prompt::field_scroll;

/// 一个字段的当前值：可编辑文本或单选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormValue {
    /// `cursor` 按字符计；`selected` 表示预填的默认值整段选中，首次输入
    /// 会替换整个默认值（与现有 InputPrompt 的预填行为一致）。
    Text {
        value: String,
        cursor: usize,
        selected: bool,
    },
    Choice {
        options: Vec<String>,
        selected: usize,
    },
}

/// 表单中的一个问题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFormField {
    /// 对应 launch.json 中指令的原文，提交后按它把答案填回配置。
    pub key: String,
    pub prompt: String,
    pub value: FormValue,
    /// 超时时采用的默认文本；`None` 时 `getstring` 取空串，`choice` 取第一项。
    pub default: Option<String>,
    pub timeout: Option<Duration>,
    /// 当前尚未触发的超时截止时间；用户编辑/选择后清除。
    pub deadline: Option<Instant>,
    /// 本字段是否因超时自动采用了默认值。
    pub auto_done: bool,
}

impl InputFormField {
    pub fn text(
        key: impl Into<String>,
        prompt: impl Into<String>,
        default: Option<&str>,
        timeout: Option<Duration>,
    ) -> Self {
        let value = default.unwrap_or_default().to_string();
        let cursor = value.chars().count();
        let selected = default.is_some_and(|d| !d.is_empty());
        Self {
            key: key.into(),
            prompt: prompt.into(),
            value: FormValue::Text {
                value,
                cursor,
                selected,
            },
            default: default.map(str::to_string),
            timeout,
            deadline: None,
            auto_done: false,
        }
    }

    pub fn choice(
        key: impl Into<String>,
        prompt: impl Into<String>,
        options: Vec<String>,
        default: Option<&str>,
        timeout: Option<Duration>,
    ) -> Self {
        let selected = default
            .and_then(|d| options.iter().position(|o| o == d))
            .unwrap_or(0);
        let default_value = default
            .map(str::to_string)
            .or_else(|| options.first().cloned());
        Self {
            key: key.into(),
            prompt: prompt.into(),
            value: FormValue::Choice { options, selected },
            default: default_value,
            timeout,
            deadline: None,
            auto_done: false,
        }
    }

    fn apply_default(&mut self) {
        match &mut self.value {
            FormValue::Text {
                value,
                cursor,
                selected,
            } => {
                *value = self.default.clone().unwrap_or_default();
                *cursor = value.chars().count();
                *selected = false;
            }
            FormValue::Choice { options, selected } => {
                *selected = self
                    .default
                    .as_deref()
                    .and_then(|d| options.iter().position(|o| o == d))
                    .unwrap_or(0);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputFormTick {
    /// 有字段因为超时采用了默认值（需要重绘）。
    pub changed: bool,
    /// 所有字段都已按超时默认完成，可以自动提交整页。
    pub auto_submit: bool,
}

/// 一次性收集 launch 配置里所有输入指令的表单状态。
pub struct InputForm {
    pub title: String,
    pub fields: Vec<InputFormField>,
    pub focus: usize,
    pub last_rect: Rect,
    /// `surfaces` 主题及终端 caret 模式下当前文本光标所在单元格。
    pub last_caret: Option<(u16, u16)>,
    pub opened_at: Instant,
}

impl InputForm {
    pub fn new(title: impl Into<String>, fields: Vec<InputFormField>, now: Instant) -> Self {
        let mut form = Self {
            title: title.into(),
            fields,
            focus: 0,
            last_rect: Rect::default(),
            last_caret: None,
            opened_at: now,
        };
        for field in &mut form.fields {
            if let Some(timeout) = field.timeout {
                field.deadline = now.checked_add(timeout);
            }
        }
        form
    }

    pub fn focused_field(&self) -> Option<&InputFormField> {
        self.fields.get(self.focus)
    }

    pub fn focus_next(&mut self) -> bool {
        if self.fields.len() <= 1 {
            return false;
        }
        self.focus = (self.focus + 1) % self.fields.len();
        true
    }

    pub fn focus_prev(&mut self) -> bool {
        if self.fields.len() <= 1 {
            return false;
        }
        self.focus = (self.focus + self.fields.len() - 1) % self.fields.len();
        true
    }

    fn touched(&mut self) {
        if let Some(field) = self.fields.get_mut(self.focus) {
            field.deadline = None;
            field.auto_done = false;
        }
    }

    pub fn push_char(&mut self, c: char) -> bool {
        self.push_str(&c.to_string())
    }

    pub fn push_str(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let changed = {
            let FormValue::Text {
                value,
                cursor,
                selected,
            } = &mut field.value
            else {
                return false;
            };
            if *selected {
                value.clear();
                *cursor = 0;
                *selected = false;
            }
            let len = value.chars().count();
            if *cursor > len {
                *cursor = len;
            }
            let at = byte_offset(value, *cursor);
            value.insert_str(at, text);
            *cursor += text.chars().count();
            true
        };
        if changed {
            self.touched();
        }
        changed
    }

    pub fn backspace(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let changed = {
            let FormValue::Text {
                value,
                cursor,
                selected,
            } = &mut field.value
            else {
                return false;
            };
            if *selected {
                if value.is_empty() {
                    false
                } else {
                    value.clear();
                    *cursor = 0;
                    *selected = false;
                    true
                }
            } else if *cursor == 0 {
                false
            } else {
                let len = value.chars().count();
                *cursor = (*cursor).min(len);
                let end = byte_offset(value, *cursor);
                let start = byte_offset(value, *cursor - 1);
                value.replace_range(start..end, "");
                *cursor -= 1;
                true
            }
        };
        if changed {
            self.touched();
        }
        changed
    }

    pub fn delete(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let changed = {
            let FormValue::Text {
                value,
                cursor,
                selected,
            } = &mut field.value
            else {
                return false;
            };
            if *selected {
                if value.is_empty() {
                    false
                } else {
                    value.clear();
                    *cursor = 0;
                    *selected = false;
                    true
                }
            } else {
                let len = value.chars().count();
                *cursor = (*cursor).min(len);
                if *cursor >= len {
                    false
                } else {
                    let start = byte_offset(value, *cursor);
                    let end = byte_offset(value, *cursor + 1);
                    value.replace_range(start..end, "");
                    true
                }
            }
        };
        if changed {
            self.touched();
        }
        changed
    }

    pub fn move_cursor_left(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let FormValue::Text {
            cursor, selected, ..
        } = &mut field.value
        else {
            return false;
        };
        if *selected {
            *selected = false;
            return true;
        }
        if *cursor > 0 {
            *cursor -= 1;
            true
        } else {
            false
        }
    }

    pub fn move_cursor_right(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let FormValue::Text {
            value,
            cursor,
            selected,
        } = &mut field.value
        else {
            return false;
        };
        if *selected {
            *selected = false;
            return true;
        }
        if *cursor < value.chars().count() {
            *cursor += 1;
            true
        } else {
            false
        }
    }

    pub fn cursor_home(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let FormValue::Text {
            cursor, selected, ..
        } = &mut field.value
        else {
            return false;
        };
        let changed = *cursor != 0 || *selected;
        *cursor = 0;
        *selected = false;
        changed
    }

    pub fn cursor_end(&mut self) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let FormValue::Text {
            value,
            cursor,
            selected,
        } = &mut field.value
        else {
            return false;
        };
        let end = value.chars().count();
        let changed = *cursor != end || *selected;
        *cursor = end;
        *selected = false;
        changed
    }

    /// 选中 `choice` 字段的第 `index` 项（按 0 起）。
    pub fn select_choice(&mut self, index: usize) -> bool {
        let Some(field) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let changed = {
            let FormValue::Choice { options, selected } = &mut field.value else {
                return false;
            };
            if options.is_empty() {
                return false;
            }
            let index = index.min(options.len() - 1);
            if *selected == index {
                false
            } else {
                *selected = index;
                true
            }
        };
        if changed {
            self.touched();
        }
        changed
    }

    pub fn select_prev_choice(&mut self) -> bool {
        let Some(field) = self.fields.get(self.focus) else {
            return false;
        };
        let FormValue::Choice { options, selected } = &field.value else {
            return false;
        };
        if options.is_empty() {
            return false;
        }
        let index = (*selected + options.len() - 1) % options.len();
        self.select_choice(index)
    }

    pub fn select_next_choice(&mut self) -> bool {
        let Some(field) = self.fields.get(self.focus) else {
            return false;
        };
        let FormValue::Choice { options, selected } = &field.value else {
            return false;
        };
        if options.is_empty() {
            return false;
        }
        let index = (*selected + 1) % options.len();
        self.select_choice(index)
    }

    /// 检查各字段的 `timeout` 截止时间，到期字段采用默认值。
    pub fn tick(&mut self, now: Instant) -> InputFormTick {
        let mut changed = false;
        for field in &mut self.fields {
            if let Some(deadline) = field.deadline
                && now >= deadline
            {
                field.apply_default();
                field.deadline = None;
                field.auto_done = true;
                changed = true;
            }
        }
        let auto_submit = !self.fields.is_empty() && self.fields.iter().all(|f| f.auto_done);
        InputFormTick {
            changed,
            auto_submit,
        }
    }

    /// 下一个需要唤醒检查的超时截止时间；没有待处理的超时则 `None`。
    pub fn next_deadline(&self) -> Option<Instant> {
        self.fields.iter().filter_map(|f| f.deadline).min()
    }

    /// 提交时的答案：指令原文 -> 字段当前值。
    pub fn answers(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for field in &self.fields {
            let value = match &field.value {
                FormValue::Text { value, .. } => value.clone(),
                FormValue::Choice { options, selected } => {
                    options.get(*selected).cloned().unwrap_or_default()
                }
            };
            out.insert(field.key.clone(), value);
        }
        out
    }
}

fn byte_offset(value: &str, char_index: usize) -> usize {
    value
        .char_indices()
        .nth(char_index)
        .map_or(value.len(), |(i, _)| i)
}

fn field_info(field: &InputFormField) -> String {
    if field.auto_done {
        return String::from("timeout default");
    }
    if field.deadline.is_some()
        && let Some(timeout) = field.timeout
    {
        let secs = timeout.as_secs_f64();
        if secs.fract() == 0.0 {
            return format!("timeout {}s", secs as u64);
        }
        return format!("timeout {secs}s");
    }
    String::new()
}

pub fn render_input_form(form: &mut InputForm, screen: Rect, buf: &mut Buffer, theme: Theme) {
    form.last_caret = None;
    if screen.width < 10 || screen.height < 5 {
        return;
    }
    let width = (screen.width.saturating_mul(6) / 10)
        .clamp(44, 100)
        .min(screen.width);
    let max_inner_h = screen.height.saturating_sub(2) as usize;
    let wanted_inner_h = form.fields.len().saturating_mul(2).saturating_add(1);
    let inner_h = wanted_inner_h.min(max_inner_h).max(2) as u16;
    let height = (inner_h + 2).min(screen.height);
    let rect = Rect {
        x: screen.x + (screen.width.saturating_sub(width)) / 2,
        y: screen.y + (screen.height.saturating_sub(height)) / 3,
        width,
        height,
    };
    form.last_rect = rect;
    Widget::render(Clear, rect, buf);
    let title = Span::styled(
        format!(" Launch Inputs — {} ", form.title),
        Style::default()
            .fg(theme.ui(Color::Rgb(0xff, 0xff, 0xff)))
            .add_modifier(Modifier::BOLD),
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.ui(Color::Rgb(0x4e, 0x9a, 0xff))))
        .title(title.clone())
        .style(Style::default().bg(theme.ui(Color::Rgb(0x16, 0x18, 0x1f))));
    Widget::render(block, rect, buf);
    if theme.framed_overlays() {
        crate::widgets::surface::paint_overlay_frame(buf, rect, theme);
        buf.set_span(rect.x + 1, rect.y, &title, rect.width.saturating_sub(2));
    }
    let inner = Rect {
        x: rect.x + 2,
        y: rect.y + 1,
        width: rect.width.saturating_sub(4),
        height: rect.height.saturating_sub(2),
    };
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let footer_y = inner.y + inner.height.saturating_sub(1);
    let fields_height = inner.height.saturating_sub(1);
    let visible = (fields_height / 2).max(1) as usize;
    let first = if form.focus >= visible {
        form.focus + 1 - visible
    } else {
        0
    };
    let text_style = Style::default().fg(theme.ui(Color::Rgb(0xec, 0xef, 0xf4)));
    let dim_style = Style::default().fg(theme.ui(Color::Rgb(0x6c, 0x7d, 0x9c)));
    let accent_style = Style::default()
        .fg(theme.ui(Color::Rgb(0x4e, 0x9a, 0xff)))
        .add_modifier(Modifier::BOLD);
    let selection_bg = theme.ui(Color::Rgb(0x26, 0x4f, 0x78));
    let selected_style = Style::default()
        .fg(theme.ui(Color::Rgb(0xff, 0xff, 0xff)))
        .bg(selection_bg);
    let end = (first + visible).min(form.fields.len());
    let text_room = usize::from(inner.width.saturating_sub(2));
    for idx in first..end {
        let fy = inner.y + (idx - first) as u16 * 2;
        if fy + 1 >= footer_y {
            break;
        }
        let focused = idx == form.focus;
        let field = &form.fields[idx];
        let marker = if field.auto_done {
            "✓ "
        } else if focused {
            "› "
        } else {
            "? "
        };
        let prompt_style = if focused { accent_style } else { text_style };
        let info = field_info(field);
        let info_width = UnicodeWidthStr::width(info.as_str()) as u16;
        let prefix = format!("{marker}{} ", field.prompt);
        let prompt_room = inner
            .width
            .saturating_sub(info_width.saturating_add(3))
            .max(1);
        buf.set_stringn(
            inner.x,
            fy,
            &prefix,
            usize::from(prompt_room),
            prompt_style,
        );
        if !info.is_empty() && info_width < inner.width {
            let ix = inner.x + inner.width.saturating_sub(info_width);
            buf.set_stringn(ix, fy, &info, usize::from(info_width), dim_style);
        }
        let value_y = fy + 1;
        match &field.value {
            FormValue::Text {
                value,
                cursor,
                selected,
            } => {
                if value.is_empty() {
                    if focused {
                        let caret_x = inner.x.saturating_add(2).min(inner.x + inner.width - 1);
                        form.last_caret = Some((caret_x, value_y));
                    }
                    continue;
                }
                let cursor = (*cursor).min(value.chars().count());
                let (skip, lead) = field_scroll(value, cursor, text_room);
                let shown: String = value.chars().skip(skip).collect();
                let mut x = inner.x.saturating_add(2);
                let style = if focused { text_style } else { dim_style };
                if lead {
                    buf.set_stringn(x, value_y, "…", 1, dim_style);
                    x = x.saturating_add(1);
                }
                let room = usize::from(inner.x + inner.width - x).min(text_room);
                if *selected && focused {
                    let shown_w = UnicodeWidthStr::width(shown.as_str()).min(room) as u16;
                    buf.set_stringn(x, value_y, &shown, usize::from(shown_w), selected_style);
                    let caret = x
                        .saturating_add(shown_w)
                        .min(inner.x + inner.width.saturating_sub(1));
                    form.last_caret = Some((caret, value_y));
                } else {
                    let before_count = cursor.saturating_sub(skip);
                    let before: String = shown.chars().take(before_count).collect();
                    let after: String = shown.chars().skip(before_count).collect();
                    let before_w = UnicodeWidthStr::width(before.as_str()) as u16;
                    buf.set_stringn(x, value_y, &before, usize::from(room), style);
                    let rest = room.saturating_sub(usize::from(before_w));
                    buf.set_stringn(
                        x.saturating_add(before_w),
                        value_y,
                        &after,
                        rest,
                        style,
                    );
                    if focused {
                        let caret = x
                            .saturating_add(before_w)
                            .min(inner.x + inner.width.saturating_sub(1));
                        form.last_caret = Some((caret, value_y));
                    }
                }
            }
            FormValue::Choice { options, selected } => {
                if options.is_empty() {
                    continue;
                }
                let selected = (*selected).min(options.len() - 1);
                let mut spans = vec![Span::styled("  ", dim_style)];
                for (i, option) in options.iter().enumerate() {
                    if i == selected {
                        let style = if focused { selected_style } else { text_style };
                        spans.push(Span::styled(format!("‹{option}›"), style));
                    } else {
                        spans.push(Span::styled(format!(" {option} "), dim_style));
                    }
                    if i + 1 < options.len() {
                        spans.push(Span::styled(" ", dim_style));
                    }
                }
                Widget::render(
                    Paragraph::new(Line::from(spans)),
                    Rect {
                        x: inner.x,
                        y: value_y,
                        width: inner.width,
                        height: 1,
                    },
                    buf,
                );
            }
        }
    }
    let count = if form.fields.len() > visible {
        format!(
            "Field {}/{} · ",
            form.focus.min(form.fields.len().saturating_sub(1)) + 1,
            form.fields.len()
        )
    } else {
        String::new()
    };
    let footer = format!("{count}Tab/↑↓ switch · ←/→ choose · Enter submit · Esc cancel");
    buf.set_stringn(
        inner.x,
        footer_y,
        &footer,
        usize::from(inner.width),
        dim_style,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn render_text(form: &mut InputForm, theme: Theme) -> String {
        let mut term = Terminal::new(TestBackend::new(110, 24)).unwrap();
        term.draw(|f| render_input_form(form, f.area(), f.buffer_mut(), theme))
            .unwrap();
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn text_default_is_prefilled_selected_and_typing_replaces_it() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Demo",
            vec![InputFormField::text(
                "$(getstring \"serial\" default=\"11\")",
                "serial",
                Some("11"),
                None,
            )],
            now,
        );
        assert_eq!(
            form.fields[0].value,
            FormValue::Text {
                value: String::from("11"),
                cursor: 2,
                selected: true,
            }
        );
        assert!(form.push_char('2'));
        assert_eq!(
            form.fields[0].value,
            FormValue::Text {
                value: String::from("2"),
                cursor: 1,
                selected: false,
            }
        );
        assert!(form.push_char('2'));
        assert_eq!(
            form.answers().get("$(getstring \"serial\" default=\"11\")").map(String::as_str),
            Some("22")
        );
        assert!(form.backspace());
        assert_eq!(
            form.fields[0].value,
            FormValue::Text {
                value: String::from("2"),
                cursor: 1,
                selected: false,
            }
        );
        assert!(form.move_cursor_left());
        assert!(!form.move_cursor_left());
        assert!(form.cursor_end());
        assert!(form.cursor_home());
        assert!(form.move_cursor_right());
        assert!(!form.delete());
        assert!(form.cursor_home());
        assert!(form.delete());
        assert_eq!(form.answers().values().next().map(String::as_str), Some(""));
    }

    #[test]
    fn choice_selection_wraps_and_answers_returns_selected_option() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Demo",
            vec![
                InputFormField::choice(
                    "$(choice \"mode\" \"opt1 | opt2 | opt3\" default=\"opt2\")",
                    "mode",
                    vec![
                        String::from("opt1"),
                        String::from("opt2"),
                        String::from("opt3"),
                    ],
                    Some("opt2"),
                    None,
                ),
                InputFormField::text("$(getstring \"name\")", "name", None, None),
            ],
            now,
        );
        assert_eq!(
            form.fields[0].value,
            FormValue::Choice {
                options: vec![
                    String::from("opt1"),
                    String::from("opt2"),
                    String::from("opt3")
                ],
                selected: 1,
            }
        );
        assert!(form.select_next_choice());
        assert_eq!(form.answers().values().next().map(String::as_str), Some("opt3"));
        assert!(form.select_next_choice());
        assert_eq!(form.answers().values().next().map(String::as_str), Some("opt1"));
        assert!(form.select_prev_choice());
        assert_eq!(form.answers().values().next().map(String::as_str), Some("opt3"));
        assert!(form.select_choice(1));
        assert!(!form.select_choice(1));
        assert_eq!(form.answers().values().next().map(String::as_str), Some("opt2"));
        assert!(form.focus_next());
        assert_eq!(form.focus, 1);
        assert!(form.focus_next());
        assert_eq!(form.focus, 0);
        assert!(form.focus_prev());
        assert_eq!(form.focus, 1);
    }

    #[test]
    fn timeout_fills_defaults_for_choice_and_getstring_and_auto_submits_when_all_done() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Demo",
            vec![
                InputFormField::text(
                    "t",
                    "serial",
                    Some("11"),
                    Some(Duration::from_secs(1)),
                ),
                InputFormField::choice(
                    "c",
                    "mode",
                    vec![String::from("fast"), String::from("safe")],
                    Some("safe"),
                    Some(Duration::from_secs(2)),
                ),
                // choice 没有 default：超时采用第一项。
                InputFormField::choice(
                    "d",
                    "other",
                    vec![String::from("a"), String::from("b")],
                    None,
                    Some(Duration::from_secs(1)),
                ),
                InputFormField::text("e", "empty", None, Some(Duration::from_secs(1))),
            ],
            now,
        );
        assert_eq!(form.next_deadline(), Some(now + Duration::from_secs(1)));
        let tick = form.tick(now + Duration::from_secs(1));
        assert!(tick.changed);
        assert!(!tick.auto_submit, "choice c still waits for its 2s timeout");
        assert!(form.fields[0].auto_done);
        assert_eq!(
            form.fields[0].value,
            FormValue::Text {
                value: String::from("11"),
                cursor: 2,
                selected: false,
            }
        );
        assert!(form.fields[2].auto_done);
        assert_eq!(form.answers()["d"], "a");
        assert!(!form.fields[3].auto_done || form.answers()["e"].is_empty());
        assert_eq!(form.next_deadline(), Some(now + Duration::from_secs(2)));

        let tick = form.tick(now + Duration::from_secs(2));
        assert!(tick.changed);
        assert!(tick.auto_submit, "all fields completed by timeout");
        assert_eq!(form.answers()["t"], "11");
        assert_eq!(form.answers()["c"], "safe");
        assert_eq!(form.answers()["d"], "a");
        assert_eq!(form.answers()["e"], "");
        assert_eq!(form.next_deadline(), None);
    }

    #[test]
    fn editing_cancels_timeout_so_auto_submit_waits_for_enter() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Demo",
            vec![
                InputFormField::text(
                    "t",
                    "serial",
                    Some("11"),
                    Some(Duration::from_secs(1)),
                ),
                InputFormField::choice(
                    "c",
                    "mode",
                    vec![String::from("fast"), String::from("safe")],
                    None,
                    Some(Duration::from_secs(1)),
                ),
            ],
            now,
        );
        assert!(form.push_char('x'));
        assert_eq!(form.next_deadline(), Some(now + Duration::from_secs(1)));
        assert!(form.focus_next());
        assert!(form.select_next_choice());
        assert_eq!(form.next_deadline(), None);
        let tick = form.tick(now + Duration::from_secs(5));
        assert!(!tick.changed);
        assert!(!tick.auto_submit);
        assert_eq!(form.answers()["t"], "x");
        assert_eq!(form.answers()["c"], "safe");
    }

    #[test]
    fn render_shows_prompts_options_values_timeout_and_footer() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Directives form",
            vec![
                InputFormField::text(
                    "$(getstring \"serial\" timeout=4 default=\"11\")",
                    "serial",
                    Some("11"),
                    Some(Duration::from_secs(4)),
                ),
                InputFormField::choice(
                    "$(choice \"mode\" \"opt1 | opt2 | opt3\" default=\"opt2\")",
                    "mode",
                    vec![
                        String::from("opt1"),
                        String::from("opt2"),
                        String::from("opt3"),
                    ],
                    Some("opt2"),
                    None,
                ),
            ],
            now,
        );
        for theme in [Theme::BLACK, Theme::from_id("loch")] {
            let text = render_text(&mut form, theme);
            assert!(text.contains("Launch Inputs — Directives form"), "{text}");
            assert!(text.contains("serial"), "{text}");
            assert!(text.contains("11"), "{text}");
            assert!(text.contains("timeout 4s"), "{text}");
            assert!(text.contains("mode"), "{text}");
            assert!(text.contains("opt1"), "{text}");
            assert!(text.contains("‹opt2›"), "{text}");
            assert!(text.contains("opt3"), "{text}");
            assert!(text.contains("Enter submit"), "{text}");
        }
        // 单字段 timeout 到期后显示默认完成标记，不崩溃。
        let tick = form.tick(now + Duration::from_secs(4));
        assert!(tick.changed);
        let text = render_text(&mut form, Theme::BLACK);
        assert!(text.contains("timeout default"), "{text}");
        assert!(text.contains("✓ serial"), "{text}");
        // 再次 tick 不会重复报告变化。
        assert!(!form.tick(now + Duration::from_secs(5)).changed);
    }

    #[test]
    fn unicode_editing_moves_and_deletes_by_char_and_choice_blocks_text_edits() {
        let now = Instant::now();
        let mut form = InputForm::new(
            "Unicode",
            vec![InputFormField::text("k", "中文输入", None, None)],
            now,
        );
        assert!(!form.push_str(""));
        assert!(form.push_str("参数"));
        assert!(form.push_char('!'));
        assert_eq!(form.answers()["k"], "参数!");
        // 光标在 ! 前，退格删掉多字节字符“数”，Delete 再删掉 !。
        assert!(form.move_cursor_left());
        assert!(form.backspace());
        assert_eq!(form.answers()["k"], "参!");
        assert!(form.delete());
        assert_eq!(form.answers()["k"], "参");
        assert!(form.cursor_home());
        assert!(form.move_cursor_right());
        assert!(form.push_str("🙂文"));
        assert_eq!(form.answers()["k"], "参🙂文");
        assert!(form.move_cursor_left());
        assert!(form.move_cursor_left());
        assert!(form.backspace());
        assert_eq!(form.answers()["k"], "🙂文");
        // 单字段表单没有下一个焦点。
        assert!(!form.focus_next());
        assert!(!form.focus_prev());

        let mut choice_form = InputForm::new(
            "Choice",
            vec![
                InputFormField::text("t", "文本", None, None),
                InputFormField::choice(
                    "c",
                    "选项",
                    vec![String::from("第一项"), String::from("第二项")],
                    None,
                    None,
                ),
            ],
            now,
        );
        assert_eq!(
            choice_form.fields[1],
            InputFormField {
                key: String::from("c"),
                prompt: String::from("选项"),
                value: FormValue::Choice {
                    options: vec![String::from("第一项"), String::from("第二项")],
                    selected: 0,
                },
                default: Some(String::from("第一项")),
                timeout: None,
                deadline: None,
                auto_done: false,
            }
        );
        assert!(choice_form.focus_next());
        assert!(!choice_form.push_char('x'));
        assert!(!choice_form.push_str("x"));
        assert!(!choice_form.backspace());
        assert!(!choice_form.delete());
        assert!(!choice_form.move_cursor_left());
        assert!(!choice_form.move_cursor_right());
        assert!(!choice_form.cursor_home());
        assert!(!choice_form.cursor_end());
        assert!(!choice_form.select_choice(0), "第一项已是当前项");
        assert!(choice_form.select_choice(99), "越界索引夹到最后一项");
        assert_eq!(choice_form.answers()["c"], "第二项");
        assert!(choice_form.select_prev_choice());
        assert_eq!(choice_form.answers()["c"], "第一项");
        assert_eq!(choice_form.next_deadline(), None);
    }

    #[test]
    fn fields_without_timeout_or_with_mixed_timeouts_never_auto_submit() {
        let now = Instant::now();
        let mut no_timeout = InputForm::new(
            "No timeout",
            vec![
                InputFormField::text("a", "文本", None, None),
                InputFormField::choice(
                    "b",
                    "选项",
                    vec![String::from("x")],
                    None,
                    None,
                ),
            ],
            now,
        );
        assert_eq!(no_timeout.next_deadline(), None);
        let tick = no_timeout.tick(now + Duration::from_secs(60));
        assert!(!tick.changed);
        assert!(!tick.auto_submit);

        let mut mixed = InputForm::new(
            "Mixed",
            vec![
                InputFormField::text(
                    "t",
                    "带超时",
                    Some("d"),
                    Some(Duration::from_secs(1)),
                ),
                InputFormField::text("u", "无超时", None, None),
            ],
            now,
        );
        let tick = mixed.tick(now + Duration::from_secs(5));
        assert!(tick.changed);
        assert!(!tick.auto_submit, "还有无超时字段等待用户按 Enter");
        assert_eq!(mixed.fields[0].deadline, None);
        assert!(mixed.fields[0].auto_done);
        assert_eq!(mixed.answers()["t"], "d");
        assert!(!mixed.fields[1].auto_done);
        assert_eq!(mixed.fields[1].deadline, None);
        assert_eq!(mixed.next_deadline(), None);
    }

    #[test]
    fn long_form_scrolls_to_focus_and_caret_only_shows_on_text_fields() {
        let now = Instant::now();
        let mut fields: Vec<_> = (0..30)
            .map(|i| {
                InputFormField::text(
                    format!("k{i}"),
                    format!("f{i}"),
                    Some(format!("v{i}").as_str()),
                    None,
                )
            })
            .collect();
        fields.push(InputFormField::choice(
            "last",
            "last_choice",
            vec![String::from("x"), String::from("y")],
            Some("y"),
            None,
        ));
        let mut form = InputForm::new("Long", fields, now);
        form.focus = 29;
        let text = render_text(&mut form, Theme::BLACK);
        assert!(text.contains("Field 30/31"), "{text}");
        assert!(text.contains("f29"), "{text}");
        assert!(text.contains("v29"), "{text}");
        assert!(!text.contains("f0 "), "first field scrolled out:\n{text}");
        assert!(form.last_caret.is_some(), "text field has a caret");

        form.focus = 30;
        let text = render_text(&mut form, Theme::BLACK);
        assert!(text.contains("Field 31/31"), "{text}");
        assert!(text.contains("last_choice"), "{text}");
        assert!(text.contains("‹y›"), "{text}");
        assert_eq!(form.last_caret, None, "choice field has no text caret");
    }
}
