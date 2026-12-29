//! launch.json `$(getstring ...)` / `$(choice ...)` 用户输入页面的打开、
//! 按键与粘贴、超时自动提交，以及提交后继续启动配置或 compound。

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::dap::configs::{Directive, DirectiveKind};
use crate::widgets::input_form::{FormValue, InputForm, InputFormField};

/// 输入页面提交后要继续的启动目标。
pub(in crate::app) enum InputFormThen {
    Launch(Box<crate::dap::configs::DebugConfig>),
    Compound(Box<crate::dap::configs::Compound>),
}

impl App {
    /// 打开包含全部指令的统一输入页面；`then` 在用户提交（或全部字段按
    /// timeout 默认完成）后继续执行。
    pub(in crate::app) fn open_launch_directives(
        &mut self,
        title: impl Into<String>,
        directives: &[Directive],
        then: InputFormThen,
    ) {
        let now = Instant::now();
        let fields = directives
            .iter()
            .filter_map(|directive| match &directive.kind {
                DirectiveKind::GetString {
                    prompt,
                    default,
                    timeout,
                } => Some(InputFormField::text(
                    directive.raw.clone(),
                    prompt.clone(),
                    default.as_deref(),
                    *timeout,
                )),
                DirectiveKind::Choice {
                    prompt,
                    options,
                    default,
                    timeout,
                } => Some(InputFormField::choice(
                    directive.raw.clone(),
                    prompt.clone(),
                    options.clone(),
                    default.as_deref(),
                    *timeout,
                )),
                // `readfile` / `shell` 在解析配置时自动求值，不进入询问页面。
                DirectiveKind::ReadFile { .. } | DirectiveKind::Shell { .. } => None,
            })
            .collect();
        self.close_scm_menus();
        self.input_form = Some(InputForm::new(title, fields, now));
        self.input_form_then = Some(then);
        self.overlays.popup_clear.request();
    }

    /// 配置里还有未回答的 `$(...)` 指令时打开统一输入页面并返回 `true`，
    /// 调用方应直接返回；提交后 `submit_input_form` 会带着答案重入启动流程。
    pub(in crate::app) fn ask_launch_directives(
        &mut self,
        cfg: &crate::dap::configs::DebugConfig,
    ) -> Result<bool, String> {
        let directives = cfg.directives()?;
        let pending: Vec<_> = directives
            .into_iter()
            .filter(|directive| !cfg.directive_answers.contains_key(&directive.raw))
            .collect();
        if pending.is_empty() {
            return Ok(false);
        }
        self.open_launch_directives(
            cfg.name.clone(),
            &pending,
            InputFormThen::Launch(Box::new(cfg.clone())),
        );
        Ok(true)
    }

    /// compound 的所有成员配置共享同一个输入页面，按指令原文去重收集。
    pub(in crate::app) fn ask_compound_directives(
        &mut self,
        compound: &crate::dap::configs::Compound,
        members: &[crate::dap::configs::DebugConfig],
    ) -> Result<bool, String> {
        let mut directives: Vec<Directive> = Vec::new();
        for member in members {
            for directive in member.directives()? {
                if !directives
                    .iter()
                    .any(|existing| existing.raw == directive.raw)
                {
                    directives.push(directive);
                }
            }
        }
        let pending: Vec<_> = directives
            .into_iter()
            .filter(|directive| !compound.directive_answers.contains_key(&directive.raw))
            .collect();
        if pending.is_empty() {
            return Ok(false);
        }
        self.open_launch_directives(
            compound.name.clone(),
            &pending,
            InputFormThen::Compound(Box::new(compound.clone())),
        );
        Ok(true)
    }

    pub(super) fn handle_input_form_key(&mut self, key: KeyEvent) {
        if self.input_form.is_none() {
            return;
        }
        if super::key_input::is_clipboard_paste_key(key) {
            if let Some(text) = self.clipboard_text() {
                self.insert_input_form_text(&text);
            }
            return;
        }
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) => {
                self.cancel_input_form();
                return;
            }
            (KeyCode::Enter, _) => {
                self.submit_input_form();
                return;
            }
            (KeyCode::Tab, _) | (KeyCode::Down, _) => {
                if let Some(form) = self.input_form.as_mut() {
                    form.focus_next();
                }
                return;
            }
            (KeyCode::BackTab, _) | (KeyCode::Up, _) => {
                if let Some(form) = self.input_form.as_mut() {
                    form.focus_prev();
                }
                return;
            }
            _ => {}
        }
        let Some(form) = self.input_form.as_mut() else {
            return;
        };
        let is_text = matches!(
            form.focused_field().map(|field| &field.value),
            Some(FormValue::Text { .. })
        );
        if is_text {
            match key.code {
                KeyCode::Backspace => {
                    form.backspace();
                }
                KeyCode::Delete => {
                    form.delete();
                }
                KeyCode::Left => {
                    form.move_cursor_left();
                }
                KeyCode::Right => {
                    form.move_cursor_right();
                }
                KeyCode::Home => {
                    form.cursor_home();
                }
                KeyCode::End => {
                    form.cursor_end();
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER) =>
                {
                    form.push_char(c);
                }
                _ => {}
            }
        } else {
            match key.code {
                KeyCode::Left => {
                    form.select_prev_choice();
                }
                KeyCode::Right => {
                    form.select_next_choice();
                }
                KeyCode::Home => {
                    form.select_choice(0);
                }
                KeyCode::End => {
                    let last = match form.focused_field().map(|field| &field.value) {
                        Some(FormValue::Choice { options, .. }) => options.len().saturating_sub(1),
                        _ => 0,
                    };
                    form.select_choice(last);
                }
                KeyCode::Char(' ') => {
                    form.select_next_choice();
                }
                KeyCode::Char(c) if c.is_ascii_digit() => {
                    if let Some(index) = c.to_digit(10).filter(|digit| *digit >= 1) {
                        form.select_choice((index - 1) as usize);
                    }
                }
                _ => {}
            }
        }
    }

    /// 粘贴内容写入当前聚焦的文本字段；换行和制表符压成空格。
    pub(super) fn insert_input_form_text(&mut self, text: &str) {
        let flat: String = text
            .chars()
            .map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                other => other,
            })
            .filter(|c| !c.is_control())
            .collect();
        if let Some(form) = self.input_form.as_mut() {
            form.push_str(&flat);
        }
    }

    /// 检查输入页面的超时字段；到期采用默认值，所有字段都按超时完成后
    /// 自动提交并继续原来的启动流程。
    pub(super) fn tick_input_form(&mut self, now: Instant) -> bool {
        let tick = match self.input_form.as_mut() {
            Some(form) => form.tick(now),
            None => return false,
        };
        if tick.auto_submit {
            self.submit_input_form();
        }
        tick.changed || tick.auto_submit
    }

    pub(super) fn input_form_deadline(&self) -> Option<Instant> {
        self.input_form
            .as_ref()
            .and_then(|form| form.next_deadline())
    }

    pub(super) fn submit_input_form(&mut self) {
        let Some(form) = self.input_form.take() else {
            return;
        };
        let answers = form.answers();
        let then = self.input_form_then.take();
        self.finish_input_form();
        let Some(then) = then else {
            return;
        };
        match then {
            InputFormThen::Launch(mut cfg) => {
                cfg.directive_answers.extend(answers);
                self.launch_debug_config(&cfg);
            }
            InputFormThen::Compound(mut compound) => {
                compound.directive_answers.extend(answers);
                self.launch_compound(&compound);
            }
        }
    }

    pub(super) fn cancel_input_form(&mut self) {
        if self.input_form.take().is_none() {
            return;
        }
        self.input_form_then = None;
        self.finish_input_form();
    }

    fn finish_input_form(&mut self) {
        self.overlays.popup_clear.request();
        self.overlays.activity.mark_dirty();
        self.overlays.welcome.mark_dirty();
        self.overlays.hero.mark_dirty();
        self.invalidate_editor_image_layouts();
    }

    pub(super) fn render_input_form(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        let theme = self.theme;
        let Some(form) = self.input_form.as_mut() else {
            return;
        };
        crate::widgets::input_form::render_input_form(form, full, frame.buffer_mut(), theme);
    }
}
