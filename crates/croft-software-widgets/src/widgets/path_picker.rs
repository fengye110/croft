//! The File menu's path picker: one centered modal used by "Open File…"
//! (pick a file from any directory) and "Open Folder…" (pick a folder to
//! re-root the workspace).
//!
//! The widget is pure: it owns the editable text, the suggestion list, the
//! current folder's listing and the selection, and never touches the
//! filesystem itself. The app layer runs [`list_folder`] and
//! [`complete_path`] on background jobs and feeds their answers in, which
//! keeps every behaviour here unit-testable without I/O.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use unicode_width::UnicodeWidthStr;

use crate::widgets::picker_colours;
use crate::widgets::picker_query;
use crate::widgets::picker_rows;

/// Cap on the suggestion rows a completion returns. Large folders stay
/// scrollable instead of flooding the popup.
pub const MAX_SUGGESTIONS: usize = 64;

/// Which dialog a [`PathPicker`] is: opening a file or choosing a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathPickerMode {
    OpenFile,
    OpenFolder,
}

impl PathPickerMode {
    /// The dialog's name, shown in the title and read by screen readers.
    pub fn title(self) -> &'static str {
        match self {
            Self::OpenFile => "Open File",
            Self::OpenFolder => "Open Folder",
        }
    }

    /// The primary footer button's label.
    pub fn primary_label(self) -> &'static str {
        match self {
            Self::OpenFile => "Open File",
            Self::OpenFolder => "Select Folder",
        }
    }

    /// What a click in the current folder does here, for the section hint.
    fn item_noun(self) -> &'static str {
        match self {
            Self::OpenFile => "file or folder",
            Self::OpenFolder => "folder",
        }
    }
}

/// One navigable filesystem entry: a suggestion or a row of the current
/// folder listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// The text a completion writes into the input for `entry`: the path with a
/// leading `$HOME` shown as `~`, and a trailing `/` for directories.
pub fn completion_text(entry: &PathEntry) -> String {
    let mut text = crate::widgets::zoxide_jump::display_path(&entry.path);
    if entry.is_dir && !text.ends_with('/') {
        text.push('/');
    }
    text
}

/// The state of an open path picker.
pub struct PathPicker {
    pub mode: PathPickerMode,
    /// The folder the "Current folder" listing shows; relative paths are
    /// resolved against it.
    pub cwd: PathBuf,
    /// The editable path at the top of the dialog.
    pub query: String,
    /// Caret position within `query`, counted in characters.
    pub cursor: usize,
    /// Completion candidates for the typed path.
    pub suggestions: Vec<PathEntry>,
    /// Entries of `cwd` (directories first, then files in file mode;
    /// directories only in folder mode).
    pub entries: Vec<PathEntry>,
    /// Selected row in the unified row model: suggestions first (only while
    /// the input is non-empty), then current-folder entries.
    pub selected: usize,
    /// First visible display row of the scrolling list.
    pub scroll: usize,
    /// Outer rectangle of the last drawn dialog.
    pub last_rect: Rect,
    /// The list area of the last drawn dialog, for mouse row mapping.
    pub last_rows: Rect,
    /// The input row of the last drawn dialog.
    pub input_rect: Rect,
    /// Hit target of the `×` clear button; zero-sized while the input is
    /// empty (so clicking where it would be does nothing).
    pub clear_rect: Rect,
    /// Footer button hit targets.
    pub cancel_rect: Rect,
    pub primary_rect: Rect,
    /// Error or status notice kept inside the dialog.
    pub notice: Option<String>,
    /// A background folder listing is in flight.
    pub listing_folder: bool,
    /// A background path completion is in flight.
    pub listing_suggestions: bool,
    /// The input text just came from Tab / Shift+Tab completing a suggestion.
    /// Enter on such a directory path opens it for browsing instead of
    /// confirming the picker; any manual edit clears this.
    pub tab_completed: bool,
    /// For each visible display row from the last render: its selectable row
    /// index, or `None` for headers, separators and notes.
    last_display_map: Vec<Option<usize>>,
}

/// One visual row of the scrolling list.
enum DisplayRow {
    Header(String),
    Separator,
    Note(String),
    Item { row_idx: usize },
}

impl Default for PathPicker {
    fn default() -> Self {
        Self::new(PathPickerMode::OpenFile, PathBuf::from("/"))
    }
}

impl PathPicker {
    pub fn new(mode: PathPickerMode, cwd: PathBuf) -> Self {
        Self {
            mode,
            cwd,
            query: String::new(),
            cursor: 0,
            suggestions: Vec::new(),
            entries: Vec::new(),
            selected: 0,
            scroll: 0,
            last_rect: Rect::default(),
            last_rows: Rect::default(),
            input_rect: Rect::default(),
            clear_rect: Rect::default(),
            cancel_rect: Rect::default(),
            primary_rect: Rect::default(),
            notice: None,
            listing_folder: false,
            listing_suggestions: false,
            tab_completed: false,
            last_display_map: Vec::new(),
        }
    }

    /// Whether the suggestions section is shown: only once the input has
    /// something to complete.
    pub fn suggestions_shown(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// How many selectable rows the unified model holds now.
    pub fn row_count(&self) -> usize {
        let suggestions = if self.suggestions_shown() {
            self.suggestions.len()
        } else {
            0
        };
        suggestions + self.entries.len()
    }

    /// The selectable row at unified index `idx`: a suggestion while one is
    /// available, else an entry of the current folder.
    pub fn row_entry(&self, idx: usize) -> Option<&PathEntry> {
        if self.suggestions_shown() {
            if let Some(entry) = self.suggestions.get(idx) {
                return Some(entry);
            }
            self.entries.get(idx.checked_sub(self.suggestions.len())?)
        } else {
            self.entries.get(idx)
        }
    }

    /// The row Enter activates by default, if any.
    pub fn selected_entry(&self) -> Option<&PathEntry> {
        self.row_entry(self.selected)
    }

    /// The row selected by default: the first suggestion when there are
    /// suggestions, otherwise the first current-folder entry that is not the
    /// synthetic `..` parent row. When `..` is the only row it stays selected.
    pub fn default_row(&self) -> usize {
        if self.suggestions_shown() && !self.suggestions.is_empty() {
            return 0;
        }
        if self.entries.first().is_some_and(|e| e.name == "..") && self.entries.len() > 1 {
            1
        } else {
            0
        }
    }

    /// Whether `idx` points at a suggestion (as opposed to a current-folder
    /// row).
    pub fn is_suggestion_index(&self, idx: usize) -> bool {
        self.suggestions_shown() && idx < self.suggestions.len()
    }

    /// Replace the current folder's listing. A default selection moves to
    /// the first real entry when the listing starts with `..`; any other
    /// selection stays in range.
    pub fn set_entries(&mut self, entries: Vec<PathEntry>) {
        let was_default = self.selected == self.default_row();
        self.entries = entries;
        let count = self.row_count();
        if count == 0 {
            self.selected = 0;
            self.scroll = 0;
        } else if was_default {
            self.selected = self.default_row().min(count - 1);
            self.scroll = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    /// Replace the completion candidates: the first suggestion is highlighted;
    /// with no matches the default falls back to the first real folder row
    /// (skipping `..`).
    pub fn set_suggestions(&mut self, suggestions: Vec<PathEntry>) {
        self.suggestions = suggestions;
        self.selected = self.default_row();
        self.scroll = 0;
    }

    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub fn push_char(&mut self, c: char) {
        picker_query::insert(&mut self.query, &mut self.cursor, c);
        self.after_edit();
    }

    /// Insert pasted text at the caret as one edit. Returns whether the text
    /// changed, so an empty paste does not re-run completion.
    pub fn push_str(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let byte = picker_query::byte_offset(&self.query, self.cursor);
        self.query.insert_str(byte, text);
        self.cursor += text.chars().count();
        self.after_edit();
        true
    }

    /// Remove the character before the caret. Returns whether the text
    /// changed (false at the start).
    pub fn pop_char(&mut self) -> bool {
        if picker_query::backspace(&mut self.query, &mut self.cursor) {
            self.after_edit();
            true
        } else {
            false
        }
    }

    /// Remove the character after the caret. Returns whether the text
    /// changed (false at the end).
    pub fn delete_char(&mut self) -> bool {
        if picker_query::delete(&mut self.query, self.cursor) {
            self.after_edit();
            true
        } else {
            false
        }
    }

    /// Replace the text after a path completion, leaving the caret at its end.
    pub fn set_query(&mut self, text: String) {
        self.query = text;
        self.cursor = picker_query::char_count(&self.query);
        self.suggestions.clear();
        self.selected = self.default_row();
        self.scroll = 0;
        self.notice = None;
        self.tab_completed = false;
    }

    /// Reset the input and its suggestions; the current folder stays shown.
    pub fn clear_query(&mut self) {
        self.query.clear();
        self.cursor = 0;
        self.suggestions.clear();
        self.selected = self.default_row();
        self.scroll = 0;
        self.notice = None;
        self.listing_suggestions = false;
        self.tab_completed = false;
    }

    fn after_edit(&mut self) {
        self.selected = self.default_row();
        self.scroll = 0;
        self.notice = None;
        self.tab_completed = false;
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

    /// Tab / Shift+Tab: fill the highlighted suggestion's completion path into
    /// the input, or advance / retreat to the next / previous suggestion
    /// (wrapping at both ends) once the current suggestion's path is already
    /// in the input. The suggestion list itself stays in place, so repeated
    /// Tab presses keep walking the same candidates. Does nothing when there
    /// are no suggestions.
    pub fn cycle_suggestion(&mut self, forward: bool) {
        let n = self.suggestions.len();
        if n == 0 || !self.suggestions_shown() {
            return;
        }
        let on_completed_current = self.selected < n
            && self
                .suggestions
                .get(self.selected)
                .is_some_and(|entry| completion_text(entry) == self.query);
        if self.selected >= n {
            self.selected = if forward { 0 } else { n - 1 };
        } else if on_completed_current {
            self.selected = if forward {
                (self.selected + 1) % n
            } else {
                (self.selected + n - 1) % n
            };
        }
        if let Some(entry) = self.suggestions.get(self.selected) {
            self.query = completion_text(entry);
            self.cursor = picker_query::char_count(&self.query);
            self.notice = None;
            self.tab_completed = true;
        }
    }

    pub fn select_next(&mut self) {
        let count = self.row_count();
        if count > 0 && self.selected + 1 < count {
            self.selected += 1;
        }
    }

    pub fn select_prev(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Move one row down, wrapping from the last row to the first (Alt+N).
    pub fn select_next_wrapped(&mut self) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let cur = self.selected.min(count - 1);
        self.selected = if cur + 1 < count { cur + 1 } else { 0 };
    }

    /// Move one row up, wrapping from the first row to the last (Alt+P).
    pub fn select_prev_wrapped(&mut self) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let cur = self.selected.min(count - 1);
        self.selected = if cur > 0 { cur - 1 } else { count - 1 };
    }

    /// The display rows as paging rows: headers stay distinct so a page turn
    /// can keep one with its section's first selectable row.
    fn page_rows(&self, display: &[DisplayRow]) -> Vec<picker_rows::PageRow> {
        display
            .iter()
            .map(|row| match row {
                DisplayRow::Header(_) => picker_rows::PageRow::Header,
                DisplayRow::Separator | DisplayRow::Note(_) => picker_rows::PageRow::Other,
                DisplayRow::Item { row_idx } => picker_rows::PageRow::Selectable(*row_idx),
            })
            .collect()
    }

    /// Move the viewport down one visible page (Ctrl+F), selecting the new
    /// page's first selectable row (with its section header when there is
    /// one) and leaving the selection alone when the end is already visible.
    /// PageDown keeps its own fixed 10-row step in the key handler.
    pub fn page_down(&mut self) {
        let display = self.display_rows();
        let visible = picker_rows::page_rows(self.last_rows.height);
        let max_scroll = display.len().saturating_sub(visible);
        if self.scroll >= max_scroll {
            return;
        }
        let target = (self.scroll + visible).min(max_scroll);
        if let Some((top, row)) = picker_rows::page_start_row(&self.page_rows(&display), target) {
            // At the final window, keeping a section header above the first
            // row would start the page at `max_scroll - 1` and the next
            // Ctrl+F would land there again. A one-row viewport can also
            // pull the header back to the current top. Start at `target`
            // in both cases so Ctrl+F always advances.
            let top = if top <= self.scroll || (target == max_scroll && top < target) {
                target
            } else {
                top
            };
            self.scroll = top;
            self.selected = row;
        }
    }

    /// Move the viewport up one visible page (Ctrl+B), selecting the new
    /// page's first selectable row (with its section header when there is
    /// one) and leaving the selection alone at the top of the list. PageUp
    /// keeps its own fixed 10-row step in the key handler.
    pub fn page_up(&mut self) {
        if self.scroll == 0 {
            return;
        }
        let display = self.display_rows();
        let visible = picker_rows::page_rows(self.last_rows.height);
        let target = self.scroll.saturating_sub(visible);
        if let Some((top, row)) = picker_rows::page_start_row(&self.page_rows(&display), target) {
            self.scroll = top;
            self.selected = row;
        }
    }

    /// The unified row index drawn at screen row `y`, from the last render's
    /// display map. Headers, separators, notes and rows outside the list
    /// return `None`.
    pub fn row_index_at(&self, y: u16) -> Option<usize> {
        let rows = self.last_rows;
        if rows.height == 0 || y < rows.y || y - rows.y >= rows.height {
            return None;
        }
        let offset = (y - rows.y) as usize;
        self.last_display_map.get(offset).copied().flatten()
    }

    /// The scrolling list's rows, headers included. Selectable entries carry
    /// their unified row index.
    fn display_rows(&self) -> Vec<DisplayRow> {
        let mut rows = Vec::new();
        let show_suggestions = self.suggestions_shown();
        if show_suggestions {
            let n = self.suggestions.len();
            let noun = if n == 1 { "match" } else { "matches" };
            rows.push(DisplayRow::Header(format!(
                "Suggestions  {n} {noun} \u{b7} \u{2191}\u{2193} Ctrl+J/K \u{b7} Ctrl+F/B page \u{b7} Tab cycle \u{b7} Enter complete"
            )));
            if n == 0 {
                rows.push(DisplayRow::Note(String::from(
                    if self.listing_suggestions {
                        "Listing\u{2026}"
                    } else {
                        "No matching paths"
                    },
                )));
            } else {
                for idx in 0..n {
                    rows.push(DisplayRow::Item { row_idx: idx });
                }
            }
            rows.push(DisplayRow::Separator);
        }
        rows.push(DisplayRow::Header(format!(
            "Current folder  {}  \u{b7} click a {} to open it",
            crate::widgets::zoxide_jump::display_path(&self.cwd),
            self.mode.item_noun()
        )));
        if self.entries.is_empty() {
            rows.push(DisplayRow::Note(String::from(if self.listing_folder {
                "Listing\u{2026}"
            } else if self.mode == PathPickerMode::OpenFolder {
                "No folders here"
            } else {
                "Empty folder"
            })));
        } else {
            let base = if show_suggestions {
                self.suggestions.len()
            } else {
                0
            };
            for (offset, _) in self.entries.iter().enumerate() {
                rows.push(DisplayRow::Item {
                    row_idx: base + offset,
                });
            }
        }
        rows
    }

    /// Keep the selected row in view by adjusting `scroll` over `display`.
    fn sync_scroll_for_display(&mut self, display: &[DisplayRow], visible: usize) {
        if display.is_empty() || visible == 0 {
            self.scroll = 0;
            return;
        }
        let selected_pos = display.iter().position(
            |row| matches!(row, DisplayRow::Item { row_idx } if *row_idx == self.selected),
        );
        let max_scroll = display.len().saturating_sub(visible);
        if let Some(pos) = selected_pos {
            if pos >= self.scroll + visible {
                self.scroll = pos + 1 - visible;
            }
            if pos < self.scroll {
                self.scroll = pos;
            }
            // At the top of a section, bring its header back into view rather
            // than leaving the first selected row pinned to the fold. At the
            // final window, keeping the header would hide the last row.
            if self.scroll > 0
                && self.scroll < max_scroll
                && pos == self.scroll
                && matches!(
                    display.get(self.scroll - 1),
                    Some(DisplayRow::Header(_) | DisplayRow::Separator)
                )
            {
                self.scroll -= 1;
            }
        }
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }
}

/// Draw the path picker centered over `screen`. The widget fills the rect it
/// computes and records every hit target for the app's mouse handler.
pub fn render_path_picker(
    picker: &mut PathPicker,
    screen: Rect,
    buf: &mut Buffer,
    theme: crate::theme::Theme,
) {
    picker.last_rows = Rect::default();
    picker.input_rect = Rect::default();
    picker.clear_rect = Rect::default();
    picker.cancel_rect = Rect::default();
    picker.primary_rect = Rect::default();

    let max_w = 100u16.min(screen.width);
    let width = (screen.width.saturating_mul(7) / 10).clamp(52.min(max_w), max_w);
    let max_h = 30u16.min(screen.height);
    let height = (screen.height.saturating_mul(7) / 10).clamp(14.min(max_h), max_h);
    if width == 0 || height == 0 {
        picker.last_rect = Rect::default();
        picker.last_display_map.clear();
        return;
    }
    let rect = Rect {
        x: screen.x + (screen.width.saturating_sub(width)) / 2,
        y: screen.y + (screen.height.saturating_sub(height)) / 2,
        width,
        height,
    };
    picker.last_rect = rect;

    Widget::render(Clear, rect, buf);
    let title_text = format!(
        " {} \u{2014} type a path with auto-complete, or click a {} ",
        crate::i18n::tr(picker.mode.title()),
        picker.mode.item_noun()
    );
    let title = Span::styled(
        title_text,
        Style::default()
            .fg(theme.ui(Color::Rgb(0xff, 0xff, 0xff)))
            .add_modifier(Modifier::BOLD),
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.ui(picker_colours::BORDER)))
        .title(title.clone())
        .style(Style::default().bg(theme.ui(picker_colours::BODY)));
    let inner = Rect {
        x: rect.x + 1,
        y: rect.y + 1,
        width: rect.width.saturating_sub(2),
        height: rect.height.saturating_sub(2),
    };
    Widget::render(block, rect, buf);
    if theme.framed_overlays() {
        crate::widgets::surface::paint_overlay_frame(buf, rect, theme);
        let max_w = (title.width() as u16).min(rect.width.saturating_sub(2));
        buf.set_span(rect.x + 1, rect.y, &title, max_w);
    }
    if inner.width == 0 || inner.height == 0 {
        picker.last_display_map.clear();
        return;
    }

    let tones = crate::theme::tones(theme);
    let sel_bg = if let Some(t) = tones {
        t.band()
    } else if theme.gradient() {
        let (r, g, b) = crate::gradient::POPUP_SEL_BG;
        Color::Rgb(r, g, b)
    } else {
        theme.ui(picker_colours::SELECTION)
    };
    let text_style = Style::default().fg(match tones {
        Some(t) => t.text(),
        None => theme.ui(picker_colours::TEXT),
    });
    let dim_style = Style::default().fg(match tones {
        Some(t) => t.muted(),
        None => theme.ui(picker_colours::DIM),
    });
    let header_style = dim_style.add_modifier(Modifier::BOLD);
    let rule_style = Style::default().fg(match tones {
        Some(t) => t.hairline(),
        None => theme.ui(Color::Rgb(0x3b, 0x42, 0x52)),
    });
    let notice_style = Style::default().fg(theme.ui(Color::Rgb(0xe5, 0xc0, 0x7b)));

    // The input row: prompt, editable text with a painted block caret, and a
    // clear button on the right while there is text to clear. A path wider
    // than the field scrolls horizontally so the caret always stays in view,
    // with a leading `…` when earlier characters are scrolled out.
    picker.input_rect = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: 1,
    };
    let clear_w = if picker.query.is_empty() {
        0
    } else {
        3u16.min(inner.width)
    };
    let field_w = inner.width.saturating_sub(clear_w);
    if field_w > 0 {
        let cursor = picker.cursor.min(picker_query::char_count(&picker.query));
        let text_w = field_w.saturating_sub(2) as usize;
        let (skip, lead) =
            crate::widgets::input_prompt::field_scroll(&picker.query, cursor, text_w);
        let before: String = picker
            .query
            .chars()
            .skip(skip)
            .take(cursor.saturating_sub(skip))
            .collect();
        let at: String = picker.query.chars().skip(cursor).take(1).collect();
        let after: String = picker.query.chars().skip(cursor + 1).collect();
        let caret = if at.is_empty() { String::from(" ") } else { at };
        let query_style = text_style.add_modifier(Modifier::BOLD);
        let caret_style = match tones {
            Some(t) => Style::default()
                .fg(t.raised())
                .bg(t.strong())
                .add_modifier(Modifier::SLOW_BLINK),
            None => Style::default()
                .fg(theme.ui(picker_colours::BODY))
                .bg(theme.ui(picker_colours::TEXT))
                .add_modifier(Modifier::SLOW_BLINK),
        };
        let mut spans = vec![Span::styled(
            "> ",
            Style::default().fg(theme.ui(picker_colours::PROMPT)),
        )];
        if lead {
            spans.push(Span::styled("\u{2026}", dim_style));
        }
        spans.push(Span::styled(before, query_style));
        spans.push(Span::styled(caret, caret_style));
        spans.push(Span::styled(after, query_style));
        Widget::render(
            Paragraph::new(Line::from(spans)),
            Rect {
                x: inner.x,
                y: inner.y,
                width: field_w,
                height: 1,
            },
            buf,
        );
    }
    if clear_w == 3 {
        let clear_x = inner.x + inner.width - 3;
        picker.clear_rect = Rect {
            x: clear_x,
            y: inner.y,
            width: 3,
            height: 1,
        };
        buf.set_stringn(clear_x, inner.y, " \u{d7} ", 3, dim_style);
    }

    // Footer rows are reserved from the bottom: the buttons, and on taller
    // dialogs a rule above them.
    let footer_rows = if inner.height >= 2 {
        1 + u16::from(inner.height >= 5)
    } else {
        0
    };
    let notice_rows = if picker.notice.is_some() && inner.height >= 1 + footer_rows + 1 {
        1
    } else {
        0
    };
    let list_top = inner.y + 1 + notice_rows;
    let list_height = inner.height.saturating_sub(1 + notice_rows + footer_rows);
    let list_rect = Rect {
        x: inner.x,
        y: list_top,
        width: inner.width,
        height: list_height,
    };
    if notice_rows == 1
        && let Some(notice) = picker.notice.as_deref()
    {
        buf.set_stringn(
            inner.x,
            inner.y + 1,
            format!("  {notice}"),
            inner.width as usize,
            notice_style,
        );
    }
    if inner.height >= 2 {
        let footer_y = inner.y + inner.height - 1;
        if footer_rows == 2 {
            let sep_y = footer_y - 1;
            let rule = "\u{2500}".repeat(inner.width as usize);
            buf.set_stringn(inner.x, sep_y, &rule, inner.width as usize, rule_style);
        }
        let primary = format!("[ {} ]", crate::i18n::tr(picker.mode.primary_label()));
        let cancel = format!("[ {} ]", crate::i18n::tr("Cancel"));
        let primary_w = UnicodeWidthStr::width(primary.as_str()) as u16;
        let cancel_w = UnicodeWidthStr::width(cancel.as_str()) as u16;
        let primary_style = match tones {
            Some(t) => Style::default()
                .fg(t.strong())
                .bg(t.band())
                .add_modifier(Modifier::BOLD),
            None => Style::default()
                .fg(theme.ui(Color::White))
                .bg(sel_bg)
                .add_modifier(Modifier::BOLD),
        };
        let mut buttons_left = inner.x + inner.width;
        if primary_w <= inner.width {
            let primary_x = inner.x + inner.width - primary_w;
            picker.primary_rect = Rect {
                x: primary_x,
                y: footer_y,
                width: primary_w,
                height: 1,
            };
            buf.set_stringn(
                primary_x,
                footer_y,
                &primary,
                primary_w as usize,
                primary_style,
            );
            buttons_left = primary_x;
        }
        if cancel_w + 2 <= buttons_left.saturating_sub(inner.x) {
            let cancel_x = buttons_left - cancel_w;
            let cancel_x = cancel_x.saturating_sub(2);
            picker.cancel_rect = Rect {
                x: cancel_x,
                y: footer_y,
                width: cancel_w,
                height: 1,
            };
            buf.set_stringn(
                cancel_x,
                footer_y,
                &cancel,
                cancel_w as usize,
                dim_style.add_modifier(Modifier::BOLD),
            );
            buttons_left = cancel_x.saturating_sub(2);
        }
        if buttons_left > inner.x {
            // The current folder is already named in the "Current folder"
            // header above; keep the footer to the key hints so the whole
            // line fits beside the buttons on a normal terminal.
            let hint = " \u{2191}\u{2193} Ctrl+J/K choose \u{b7} Ctrl+F/B page \u{b7} Tab \u{b7} Enter \u{b7} Esc ";
            buf.set_stringn(
                inner.x,
                footer_y,
                hint,
                (buttons_left - inner.x) as usize,
                dim_style,
            );
        }
    }

    picker.last_rows = list_rect;
    picker.last_display_map.clear();
    let visible = list_rect.height as usize;
    if visible == 0 || list_rect.width == 0 {
        return;
    }
    let display = picker.display_rows();
    picker.sync_scroll_for_display(&display, visible);
    let end = (picker.scroll + visible).min(display.len());
    picker.last_display_map = vec![None; visible];
    let selected_style = match tones {
        // A `surfaces` row carries only its ink; the band and accent bar are
        // painted over it after the row's text.
        Some(t) => Style::default().fg(t.strong()).add_modifier(Modifier::BOLD),
        None => Style::default()
            .fg(theme.ui(Color::White))
            .bg(sel_bg)
            .add_modifier(Modifier::BOLD),
    };
    let selected_dim_style = match tones {
        Some(t) => Style::default().fg(t.muted()),
        None => Style::default()
            .fg(theme.ui(picker_colours::TEXT))
            .bg(sel_bg),
    };
    let has_more = end < display.len();
    let visible_rows = end.saturating_sub(picker.scroll);
    for (offset, row) in display[picker.scroll..end].iter().enumerate() {
        let y = list_rect.y + offset as u16;
        let row_area = Rect {
            x: list_rect.x,
            y,
            width: list_rect.width,
            height: 1,
        };
        // The bottom visible row's last cell belongs to the "more below"
        // arrow, so keep the row's own text/trail out of that column.
        let cue_w = u16::from(has_more && offset + 1 == visible_rows);
        let content_w = row_area.width.saturating_sub(cue_w);
        match row {
            DisplayRow::Header(text) => {
                buf.set_stringn(
                    row_area.x,
                    y,
                    format!("  {text}"),
                    content_w as usize,
                    header_style,
                );
            }
            DisplayRow::Separator => {
                let rule = format!(
                    "  {}",
                    "\u{2500}".repeat(content_w.saturating_sub(4) as usize)
                );
                buf.set_stringn(row_area.x, y, &rule, content_w as usize, rule_style);
            }
            DisplayRow::Note(text) => {
                buf.set_stringn(
                    row_area.x,
                    y,
                    format!("  {text}"),
                    content_w as usize,
                    dim_style,
                );
            }
            DisplayRow::Item { row_idx } => {
                picker.last_display_map[offset] = Some(*row_idx);
                let selected = *row_idx == picker.selected;
                if selected && tones.is_none() {
                    buf.set_style(row_area, Style::default().bg(sel_bg));
                }
                let Some(entry) = picker.row_entry(*row_idx) else {
                    continue;
                };
                let glyph = if entry.is_dir {
                    crate::icons::FOLDER_CLOSED.glyph
                } else {
                    crate::icons::DEFAULT_FILE.glyph
                };
                let marker = if selected { ">" } else { " " };
                let left = format!("{marker} {glyph} {}", entry.name);
                let trail = crate::widgets::zoxide_jump::display_path(&entry.path);
                let left_w = UnicodeWidthStr::width(left.as_str()) as u16;
                let trail_w = UnicodeWidthStr::width(trail.as_str()) as u16;
                let gap = 2u16;
                let right_style = if selected {
                    selected_dim_style
                } else {
                    dim_style
                };
                let left_style = if selected { selected_style } else { text_style };
                // Keep the icon and name whole whenever the row can hold
                // them; the path trail only draws in the remaining cells
                // after a two-cell gap (clipped to that room).
                let avail = content_w;
                let left_width = left_w.min(avail);
                let trail_room = avail.saturating_sub(left_width).saturating_sub(gap);
                buf.set_stringn(row_area.x, y, &left, left_width as usize, left_style);
                if trail_w > 0 && trail_room > 0 {
                    let trail_width = trail_w.min(trail_room);
                    let trail_x = row_area.x + avail - trail_width;
                    buf.set_stringn(trail_x, y, &trail, trail_width as usize, right_style);
                }
                if selected && let Some(t) = tones {
                    crate::widgets::surface::paint_selected_row(buf, row_area, t, t.raised, true);
                }
            }
        }
    }
    if has_more {
        // A small cue on the last row when more rows sit below the fold.
        let last_y = list_rect.y + list_rect.height - 1;
        let x = list_rect.x + list_rect.width.saturating_sub(1);
        buf.set_stringn(x, last_y, "\u{2193}", 1, dim_style);
    }
}

/// Read `cwd` and return its entries sorted for display. In `OpenFolder`
/// mode files are left out; hidden entries stay, like the Explorer tree.
/// `unwanted` lets a newer request stop a big or slow listing early.
pub fn list_folder(
    cwd: &Path,
    mode: PathPickerMode,
    unwanted: &AtomicBool,
) -> Result<Vec<PathEntry>, String> {
    let read = std::fs::read_dir(cwd)
        .map_err(|e| format!("Could not read {}: {e}", display_path_lossy(cwd)))?;
    let mut entries = Vec::new();
    for entry in read.flatten() {
        if unwanted.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let is_dir = kind.is_dir() || (kind.is_symlink() && path.is_dir());
        if mode == PathPickerMode::OpenFolder && !is_dir {
            continue;
        }
        entries.push(PathEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
            is_dir,
        });
    }
    sort_entries(&mut entries);
    Ok(entries)
}

/// Sort entries directories-first, then case-insensitively by name.
pub fn sort_entries(entries: &mut [PathEntry]) {
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
}

/// Complete a typed path against the filesystem: exact/prefix matches first,
/// then case-insensitive prefix, substring and fuzzy subsequence matches.
/// Relative paths resolve against `base`; `~` against `home`. A path that
/// already names an existing entry puts that entry first, so completing a
/// full path selects that entry at the top.
pub fn complete_path(
    query: &str,
    base: &Path,
    home: Option<&Path>,
    mode: PathPickerMode,
    unwanted: &AtomicBool,
) -> Vec<PathEntry> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let Some(expanded) = crate::widgets::zoxide_jump::expand_path_query(q, base, home) else {
        return Vec::new();
    };
    let browse_children = q.ends_with('/') || q == "~" || q == "." || q == "..";
    let (parent, prefix) = if browse_children {
        (expanded.as_path(), String::new())
    } else if let (Some(parent), Some(name)) = (expanded.parent(), expanded.file_name()) {
        (parent, name.to_string_lossy().into_owned())
    } else {
        (expanded.as_path(), String::new())
    };

    let mut exact = Vec::new();
    if !browse_children && expanded.exists() {
        let is_dir = expanded.is_dir();
        if mode == PathPickerMode::OpenFile || is_dir {
            let name = expanded
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path_lossy(&expanded));
            exact.push(PathEntry {
                name,
                path: expanded.clone(),
                is_dir,
            });
        }
    }
    let excluded: Vec<PathBuf> = exact.iter().map(|e| e.path.clone()).collect();
    let prefix_lower = prefix.to_lowercase();
    let mut matched: Vec<(u8, String, PathEntry)> = Vec::new();
    if let Ok(read) = std::fs::read_dir(parent) {
        for entry in read.flatten() {
            if unwanted.load(Ordering::Relaxed) {
                return Vec::new();
            }
            let path = entry.path();
            if excluded.iter().any(|p| same_entry(p, &path)) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let is_dir = kind.is_dir() || (kind.is_symlink() && path.is_dir());
            if mode == PathPickerMode::OpenFolder && !is_dir {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let Some(rank) = match_rank(&name, &lower, &prefix, &prefix_lower) else {
                continue;
            };
            matched.push((rank, lower, PathEntry { name, path, is_dir }));
        }
    }
    matched.sort_by(|(ra, la, a), (rb, lb, b)| {
        ra.cmp(rb)
            .then_with(|| b.is_dir.cmp(&a.is_dir))
            .then_with(|| la.cmp(lb))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut out = exact;
    for (_, _, entry) in matched {
        if out.len() >= MAX_SUGGESTIONS {
            break;
        }
        out.push(entry);
    }
    out
}

/// Whether `a` and `b` name the same entry. A plain `==` cannot see a
/// case-insensitive filesystem (macOS APFS) where `/tmp/FOO` and `/tmp/foo`
/// are one file; only when the folded names match do we pay the
/// canonicalize lookup to prove it.
fn same_entry(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let same_name = match (a.file_name(), b.file_name()) {
        (Some(na), Some(nb)) => {
            na.to_string_lossy().to_lowercase() == nb.to_string_lossy().to_lowercase()
        }
        _ => false,
    };
    same_name
        && matches!(
            (a.canonicalize(), b.canonicalize()),
            (Ok(ca), Ok(cb)) if ca == cb
        )
}

/// Rank how a name matches a typed prefix: exact (case-sensitive, then
/// case-insensitive), prefix (case-sensitive, then folded), substring and
/// finally a fuzzy subsequence.
fn match_rank(name: &str, lower: &str, prefix: &str, prefix_lower: &str) -> Option<u8> {
    if prefix.is_empty() {
        return Some(0);
    }
    if name == prefix {
        return Some(0);
    }
    if lower == prefix_lower {
        return Some(1);
    }
    if name.starts_with(prefix) {
        return Some(2);
    }
    if lower.starts_with(prefix_lower) {
        return Some(3);
    }
    if lower.contains(prefix_lower) {
        return Some(4);
    }
    is_subsequence(prefix_lower, lower).then_some(5)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = haystack.chars();
    needle.chars().all(|c| chars.any(|h| h == c))
}

/// `path` with a leading `$HOME` shown as `~`, like the rest of the UI.
fn display_path_lossy(path: &Path) -> String {
    crate::widgets::zoxide_jump::display_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> PathEntry {
        PathEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/x/{name}")),
            is_dir,
        }
    }

    #[test]
    fn sort_entries_puts_directories_first_then_case_insensitive_names() {
        let mut entries = vec![
            entry("zeta.txt", false),
            entry("Alpha", false),
            entry("beta", true),
            entry("alpha", true),
            entry("Zeta", false),
        ];
        sort_entries(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta", "Alpha", "Zeta", "zeta.txt"]);
    }

    #[test]
    fn list_folder_lists_both_kinds_in_file_mode_and_only_folders_in_folder_mode() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Beta")).unwrap();
        std::fs::create_dir(tmp.path().join("alpha")).unwrap();
        std::fs::create_dir(tmp.path().join(".hidden")).unwrap();
        std::fs::write(tmp.path().join("zeta.txt"), "x").unwrap();
        std::fs::write(tmp.path().join("Alpha.txt"), "x").unwrap();
        let unwanted = AtomicBool::new(false);

        let files = list_folder(tmp.path(), PathPickerMode::OpenFile, &unwanted).unwrap();
        let names: Vec<&str> = files.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [".hidden", "alpha", "Beta", "Alpha.txt", "zeta.txt"],
            "hidden entries stay; folders sort first and names fold case"
        );
        assert!(files[0].is_dir && !files[3].is_dir);

        let dirs = list_folder(tmp.path(), PathPickerMode::OpenFolder, &unwanted).unwrap();
        let names: Vec<&str> = dirs.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, [".hidden", "alpha", "Beta"]);
        assert!(dirs.iter().all(|e| e.is_dir));
    }

    #[test]
    fn list_folder_reports_missing_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let unwanted = AtomicBool::new(false);
        let missing = tmp.path().join("no-such-folder");
        let err = list_folder(&missing, PathPickerMode::OpenFile, &unwanted).unwrap_err();
        assert!(err.contains("Could not read"), "{err}");
    }

    #[test]
    fn complete_path_ranks_exact_prefix_substring_and_fuzzy_matches() {
        let tmp = tempfile::tempdir().unwrap();
        for dir in ["y", "yaoj", "yellow", ".sisyphus", ".electron-gyp", "xyz"] {
            std::fs::create_dir(tmp.path().join(dir)).unwrap();
        }
        std::fs::write(tmp.path().join("yfile.txt"), "x").unwrap();
        let unwanted = AtomicBool::new(false);
        let q = format!("{}/y", tmp.path().display());
        let hits = complete_path(&q, tmp.path(), None, PathPickerMode::OpenFile, &unwanted);
        let names: Vec<&str> = hits.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names[0], "y", "exact directory first");
        assert_eq!(names[1], "yaoj", "prefix match before substring matches");
        assert_eq!(
            names[2], "yellow",
            "prefix folders sort before prefix files"
        );
        assert_eq!(
            names[3], "yfile.txt",
            "prefix match before substring matches"
        );
        assert!(names.contains(&".sisyphus"));
        assert!(names.contains(&".electron-gyp"));
        assert!(
            names.iter().position(|n| *n == "yfile.txt")
                < names.iter().position(|n| *n == ".sisyphus"),
            "prefix matches rank before substring matches: {names:?}"
        );

        let fuzzy = complete_path(
            &format!("{}/sy", tmp.path().display()),
            tmp.path(),
            None,
            PathPickerMode::OpenFile,
            &unwanted,
        );
        assert!(
            fuzzy.iter().any(|e| e.name == ".sisyphus"),
            "subsequence match listed: {fuzzy:?}"
        );

        // Folder mode drops files from the suggestions.
        let folders = complete_path(
            &format!("{}/y", tmp.path().display()),
            tmp.path(),
            None,
            PathPickerMode::OpenFolder,
            &unwanted,
        );
        assert!(folders.iter().all(|e| e.is_dir));
        assert!(!folders.iter().any(|e| e.name == "yfile.txt"));
    }

    #[test]
    fn complete_path_expands_tilde_relative_and_parent_paths_against_base() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let base = home.join("work");
        std::fs::create_dir_all(base.join("inner")).unwrap();
        std::fs::create_dir_all(home.join("proj")).unwrap();
        let unwanted = AtomicBool::new(false);

        let tilde = complete_path(
            "~/pr",
            &base,
            Some(&home),
            PathPickerMode::OpenFile,
            &unwanted,
        );
        assert_eq!(tilde.first().map(|e| e.name.as_str()), Some("proj"));
        assert_eq!(tilde[0].path, home.join("proj"));

        let rel = complete_path(
            "in",
            &base,
            Some(&home),
            PathPickerMode::OpenFile,
            &unwanted,
        );
        assert_eq!(rel.first().map(|e| e.name.as_str()), Some("inner"));
        assert_eq!(rel[0].path, base.join("inner"));

        let parent = complete_path(
            "../pr",
            &base,
            Some(&home),
            PathPickerMode::OpenFile,
            &unwanted,
        );
        assert_eq!(parent.first().map(|e| e.name.as_str()), Some("proj"));

        // A trailing slash lists every child of that directory.
        let browse = complete_path(
            "./",
            &base,
            Some(&home),
            PathPickerMode::OpenFolder,
            &unwanted,
        );
        assert_eq!(browse.len(), 1);
        assert_eq!(browse[0].name, "inner");

        // `~` alone lists the home folder.
        let home_children = complete_path(
            "~",
            &base,
            Some(&home),
            PathPickerMode::OpenFolder,
            &unwanted,
        );
        let names: Vec<&str> = home_children.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["proj", "work"]);
    }

    #[test]
    fn row_model_switches_between_suggestions_and_folder_entries() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/x"));
        p.set_entries(vec![entry("dir", true), entry("file.txt", false)]);
        assert_eq!(p.row_count(), 2);
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some("dir"));

        p.query = String::from("f");
        p.set_suggestions(vec![entry("foo", true), entry("file.txt", false)]);
        assert_eq!(p.row_count(), 4);
        assert!(p.is_suggestion_index(0) && p.is_suggestion_index(1));
        assert!(!p.is_suggestion_index(2));
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some("foo"));
        p.select_next();
        p.select_next();
        assert_eq!(
            p.selected_entry().map(|e| e.name.as_str()),
            Some("dir"),
            "selection walks from suggestions into the folder rows"
        );

        // Alt+P / Alt+N wrap across the unified suggestions + folder rows.
        p.select_next(); // last folder row
        p.select_next_wrapped();
        assert_eq!(p.selected, 0, "Alt+N wraps to the first suggestion");
        p.select_prev_wrapped();
        assert_eq!(
            p.selected,
            p.row_count() - 1,
            "Alt+P wraps back to the last folder row"
        );

        let mut empty = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/x"));
        assert_eq!(empty.row_count(), 0);
        empty.select_next_wrapped();
        empty.select_prev_wrapped();
        assert_eq!(empty.selected, 0);
        p.select_prev();
        p.select_prev();
        p.select_prev();
        p.select_prev();
        assert_eq!(p.selected, 0, "selection stops at the first row");

        // Emptying the input drops the suggestion rows while keeping the
        // folder rows in range.
        p.query.clear();
        p.set_suggestions(Vec::new());
        p.selected = 5;
        p.set_entries(vec![entry("dir", true)]);
        assert_eq!(p.row_count(), 1);
        assert_eq!(p.selected, 0, "selection clamps into the new model");

        // A row count of zero is safe.
        p.set_entries(Vec::new());
        assert_eq!(p.row_count(), 0);
        assert_eq!(p.selected, 0);
        assert!(p.selected_entry().is_none());
    }

    #[test]
    fn default_selection_skips_parent_row_and_tab_cycles_suggestions() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/x/y"));
        p.set_entries(vec![
            entry("..", true),
            entry("dir", true),
            entry("file.txt", false),
        ]);
        assert_eq!(p.selected, 1, "default selection skips ..");
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some("dir"));

        // A query with no matches falls back to the same first real entry.
        p.query = String::from("zzz");
        p.set_suggestions(Vec::new());
        assert_eq!(p.selected, 1);
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some("dir"));

        // Suggestions take the default at row 0. The first Tab fills the
        // highlighted suggestion's path into the input without skipping it;
        // further Tabs walk the list (wrapping) and fill each newly selected
        // path, keeping the list in place.
        p.set_suggestions(vec![
            entry("alpha", true),
            entry("alpine", true),
            entry("other.txt", false),
        ]);
        assert_eq!(p.selected, 0);
        p.cycle_suggestion(true);
        assert_eq!(p.selected, 0, "the first Tab keeps the highlighted row");
        assert_eq!(p.query, "/x/alpha/");
        assert_eq!(p.cursor, p.query.chars().count());
        assert!(p.tab_completed, "Tab records that it filled the input");
        assert_eq!(p.suggestions.len(), 3, "Tab keeps the suggestion list");
        p.cycle_suggestion(true);
        assert_eq!(p.selected, 1);
        assert_eq!(p.query, "/x/alpine/");
        p.cycle_suggestion(true);
        assert_eq!(p.selected, 2);
        assert_eq!(p.query, "/x/other.txt");
        p.cycle_suggestion(true);
        assert_eq!(p.selected, 0, "Tab wraps to the first suggestion");
        assert_eq!(p.query, "/x/alpha/");
        p.cycle_suggestion(false);
        assert_eq!(p.selected, 2, "Shift+Tab wraps to the last suggestion");
        assert_eq!(p.query, "/x/other.txt");
        p.cycle_suggestion(false);
        assert_eq!(p.selected, 1, "Shift+Tab walks backwards");
        assert_eq!(p.query, "/x/alpine/");

        // A single candidate behaves the same: first Tab fills it, the next
        // leaves it selected and filled.
        p.set_suggestions(vec![entry("only", true)]);
        p.query = String::from("on");
        p.selected = 0;
        p.cycle_suggestion(true);
        assert_eq!((p.selected, p.query.as_str()), (0, "/x/only/"));
        p.cycle_suggestion(true);
        assert_eq!((p.selected, p.query.as_str()), (0, "/x/only/"));

        // A manual edit clears the Tab-completion marker.
        p.push_char('x');
        assert!(!p.tab_completed);
        p.pop_char();
        assert!(!p.tab_completed);

        // With no suggestions Tab does nothing.
        p.query = String::from("zzz");
        p.set_suggestions(Vec::new());
        let before = (p.selected, p.query.clone());
        p.cycle_suggestion(true);
        assert_eq!((p.selected, p.query.clone()), before);

        // Clearing the query returns to the first real folder entry, not ..
        p.clear_query();
        assert_eq!(p.selected, 1);
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some("dir"));

        // When `..` is the only row it remains selected.
        p.set_entries(vec![entry("..", true)]);
        p.query = String::from("zzz");
        p.set_suggestions(Vec::new());
        assert_eq!(p.selected, 0);
        assert_eq!(p.selected_entry().map(|e| e.name.as_str()), Some(".."));
    }

    #[test]
    fn input_editing_supports_caret_paste_and_clear() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/"));
        p.push_str("/root/");
        p.push_char('y');
        assert_eq!((p.query.as_str(), p.cursor), ("/root/y", 7));
        p.move_cursor_left();
        p.move_cursor_left();
        p.push_char('X');
        assert_eq!((p.query.as_str(), p.cursor), ("/rootX/y", 6));
        assert!(p.pop_char());
        assert_eq!((p.query.as_str(), p.cursor), ("/root/y", 5));
        assert!(p.delete_char());
        assert_eq!((p.query.as_str(), p.cursor), ("/rooty", 5));
        assert!(!p.push_str(""), "an empty paste changes nothing");
        p.cursor = 0;
        assert!(
            !p.pop_char(),
            "Backspace at the caret start changes nothing"
        );
        assert_eq!(p.query, "/rooty");
        p.move_cursor_right();
        assert_eq!(p.cursor, 1);
        p.move_cursor_home();
        assert_eq!(p.cursor, 0);
        p.move_cursor_end();
        assert_eq!(p.cursor, 6);
        assert!(!p.delete_char(), "Delete at the end changes nothing");

        p.set_suggestions(vec![entry("x", true)]);
        p.query = String::from("abc");
        p.selected = 2;
        p.set_notice(Some(String::from("oops")));
        p.clear_query();
        assert!(p.query.is_empty() && p.cursor == 0);
        assert!(p.suggestions.is_empty());
        assert_eq!(p.selected, 0);
        assert!(p.notice.is_none());
        assert!(!p.listing_suggestions);
    }

    #[test]
    fn render_maps_mouse_rows_and_hit_targets() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(vec![entry("beta", true), entry("alpha.txt", false)]);
        let screen = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(screen);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        assert!(p.last_rect.width > 0 && p.last_rect.height > 0);
        assert!(p.primary_rect.width > 0, "primary button is drawn");
        assert!(p.cancel_rect.width > 0, "cancel button is drawn");
        assert_eq!(
            p.clear_rect,
            Rect::default(),
            "empty input has no clear hit target"
        );

        // The first current-folder row is mapped to unified row 0, the second
        // to row 1; a header above them maps to nothing.
        assert!(p.last_rows.height >= 4);
        let first_row_y = (p.last_rows.y..p.last_rows.bottom())
            .find(|&y| p.row_index_at(y).is_some())
            .expect("a selectable row is drawn");
        assert_eq!(p.row_index_at(first_row_y), Some(0));
        assert_eq!(p.row_index_at(first_row_y + 1), Some(1));
        assert_eq!(p.row_index_at(first_row_y + 2), None);
        assert_eq!(
            p.row_index_at(p.last_rect.y),
            None,
            "the border maps to no row"
        );

        // With a typed query and suggestions, suggestion rows come first in
        // the unified model and the clear button gains a hit target.
        p.query = String::from("a");
        p.set_suggestions(vec![entry("alpha", true), entry("alpine", true)]);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        assert!(p.clear_rect.width > 0);
        assert!(p.last_rect.contains(ratatui::layout::Position::new(
            p.clear_rect.x,
            p.clear_rect.y
        )));
        let mut seen = Vec::new();
        for y in p.last_rows.y..p.last_rows.bottom() {
            if let Some(idx) = p.row_index_at(y) {
                seen.push(idx);
            }
        }
        assert_eq!(seen, [0, 1, 2, 3], "suggestions then current-folder rows");
    }

    #[test]
    fn scrolling_follows_the_selected_row() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        let entries: Vec<PathEntry> = (0..20)
            .map(|i| entry(&format!("item-{i:02}"), true))
            .collect();
        p.set_entries(entries);
        let screen = Rect::new(0, 0, 100, 16);
        let mut buf = Buffer::empty(screen);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        assert_eq!(p.selected, 0);
        for _ in 0..15 {
            p.select_next();
        }
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        assert!(p.scroll > 0, "the view follows a selection below the fold");
        let visible: Vec<usize> = (p.last_rows.y..p.last_rows.bottom())
            .filter_map(|y| p.row_index_at(y))
            .collect();
        assert!(
            visible.contains(&p.selected),
            "the selected row is on screen: selected={} visible={visible:?}",
            p.selected
        );
        p.selected = 0;
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        assert_eq!(
            p.scroll, 0,
            "returning to the first row scrolls back to the top"
        );
    }

    #[test]
    fn page_movement_keeps_section_headers_and_selects_the_first_row() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(
            (0..30)
                .map(|i| entry(&format!("item-{i:02}"), true))
                .collect(),
        );
        p.last_rows = Rect::new(0, 0, 60, 6);
        assert_eq!((p.selected, p.scroll), (0, 0));

        p.page_up();
        assert_eq!((p.selected, p.scroll), (0, 0), "at the top stays put");

        p.page_down();
        assert_eq!(
            (p.selected, p.scroll),
            (5, 6),
            "the Current folder header starts the new page and row 5 follows it"
        );
        p.page_up();
        assert_eq!(
            (p.selected, p.scroll),
            (0, 0),
            "paging up lands on the first selectable folder row under its header"
        );

        for _ in 0..20 {
            p.page_down();
        }
        assert_eq!(
            (p.selected, p.scroll),
            (24, 25),
            "the last page starts with the final window of folder rows"
        );
        p.page_down();
        assert_eq!((p.selected, p.scroll), (24, 25));
    }

    /// When the final window starts at the first folder row under the
    /// Current folder header, Ctrl+F reaches that window instead of sticking
    /// on the header one row above it.
    #[test]
    fn page_down_at_the_last_window_does_not_stick_on_the_folder_header() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(
            (0..6)
                .map(|i| entry(&format!("item-{i:02}"), true))
                .collect(),
        );
        // display = Current folder header + 6 entries = 7; visible 6 →
        // max_scroll 1, with display[0] the header and display[1] row 0.
        p.last_rows = Rect::new(0, 0, 60, 6);
        assert_eq!((p.selected, p.scroll), (0, 0));
        p.page_down();
        assert_eq!(
            (p.selected, p.scroll),
            (0, 1),
            "the final window starts at max_scroll despite the header above"
        );
        let display = p.display_rows();
        p.sync_scroll_for_display(&display, 6);
        assert_eq!(
            (p.selected, p.scroll),
            (0, 1),
            "rendering keeps the final window so the last entry stays visible"
        );
        p.page_down();
        assert_eq!((p.selected, p.scroll), (0, 1), "at the bottom stays put");
    }

    /// Page steps skip a separator and keep the section header with the
    /// first row of the section it names.
    #[test]
    fn page_movement_with_suggestions_skips_separators() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(
            (0..30)
                .map(|i| entry(&format!("item-{i:02}"), true))
                .collect(),
        );
        p.set_query(String::from("s"));
        p.set_suggestions(
            (0..5)
                .map(|i| entry(&format!("sugg-{i:02}"), true))
                .collect(),
        );
        p.last_rows = Rect::new(0, 0, 60, 6);

        p.page_down();
        assert_eq!(
            (p.selected, p.scroll),
            (5, 7),
            "the wrapper's header over the separator starts the new page"
        );
        p.page_down();
        assert_eq!((p.selected, p.scroll), (10, 13));
        p.page_up();
        assert_eq!((p.selected, p.scroll), (5, 7));
        p.page_up();
        assert_eq!((p.selected, p.scroll), (0, 0));
    }

    #[test]
    fn tiny_frames_do_not_panic_and_clear_hit_targets() {
        for (w, h) in [(0, 0), (1, 1), (10, 3), (20, 5), (52, 12)] {
            let mut p = PathPicker::new(PathPickerMode::OpenFolder, PathBuf::from("/tmp"));
            p.set_notice(Some(String::from(
                "A very long notice that must clip safely",
            )));
            p.set_entries(vec![entry("a", true), entry("b", true)]);
            let screen = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(screen);
            render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
            let _ = p.row_index_at(0);
        }
    }

    fn row_string(buf: &Buffer, rect: Rect, y: u16) -> String {
        (rect.x..rect.right())
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect()
    }

    fn selected_row_y(p: &PathPicker) -> u16 {
        (p.last_rows.y..p.last_rows.bottom())
            .find(|&y| p.row_index_at(y) == Some(p.selected))
            .expect("the selected row is mapped")
    }

    #[test]
    fn backspace_to_empty_skips_parent_row() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/x/y"));
        p.set_entries(vec![
            entry("..", true),
            entry("dir", true),
            entry("file.txt", false),
        ]);
        p.push_char('d');
        p.set_suggestions(vec![entry("dir", true)]);
        assert_eq!(p.selected, 0);
        assert!(p.pop_char());
        assert!(p.query.is_empty());
        assert_eq!(p.selected, p.default_row());
        assert_eq!(
            p.selected_entry().map(|e| e.name.as_str()),
            Some("dir"),
            "an emptied query still skips the .. row"
        );
    }

    #[test]
    fn long_path_input_scrolls_to_keep_caret_visible() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        let long = format!("/tmp/{}/file.txt", "a-very-long-directory-name/".repeat(8));
        p.push_str(&long);
        let screen = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(screen);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let input = p.input_rect;
        let clear_x = if p.clear_rect.width > 0 {
            p.clear_rect.x
        } else {
            input.right()
        };
        let row = row_string(&buf, input, input.y);
        assert!(row.contains('\u{2026}'), "hidden start is marked: {row:?}");
        assert!(
            row.contains("file.txt"),
            "caret-side text is visible: {row:?}"
        );
        assert!(
            (input.x..clear_x).any(|x| buf[(x, input.y)].modifier.contains(Modifier::SLOW_BLINK)),
            "the block caret stays inside the field: {row:?}"
        );

        p.move_cursor_home();
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let row = row_string(&buf, input, input.y);
        assert!(!row.contains('\u{2026}'), "Home shows the start: {row:?}");
        assert!(
            row.contains("> /tmp/a-very-long"),
            "start text visible: {row:?}"
        );
        assert!(
            (input.x..clear_x).any(|x| buf[(x, input.y)].modifier.contains(Modifier::SLOW_BLINK)),
            "the caret stays visible at the start: {row:?}"
        );
    }

    #[test]
    fn long_trail_does_not_starve_the_name_and_wide_chars_align() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        let name = "short-name";
        p.set_entries(vec![PathEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/{}", "a".repeat(56))),
            is_dir: false,
        }]);
        // 89 columns: dialog 62 wide, inner row 60 cells — the old layout gave
        // a 57-cell trail only one cell for the name.
        let screen = Rect::new(0, 0, 89, 24);
        let mut buf = Buffer::empty(screen);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let rows = p.last_rows;
        let y = selected_row_y(&p);
        let row = row_string(&buf, rows, y);
        assert!(row.contains(name), "the name survives the trail: {row:?}");

        let wide_name = "优化文档.md";
        let wide_trail = "/tmp/中文目录/优化文档.md";
        p.set_entries(vec![PathEntry {
            name: wide_name.to_string(),
            path: PathBuf::from(wide_trail),
            is_dir: false,
        }]);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let rows = p.last_rows;
        let y = selected_row_y(&p);
        let row = row_string(&buf, rows, y);
        let glyph_w = unicode_width::UnicodeWidthChar::width(crate::icons::DEFAULT_FILE.glyph)
            .unwrap_or(0) as u16;
        let name_x = rows.x + 3 + glyph_w;
        assert_eq!(
            buf[(name_x, y)].symbol(),
            "优",
            "the CJK name is shown at its cell offset: {row:?}"
        );
        assert_eq!(buf[(name_x + 2, y)].symbol(), "化");
        let trail_start = rows.right() - UnicodeWidthStr::width(wide_trail) as u16;
        assert!(trail_start > rows.x, "trail starts past the name");
        assert_eq!(
            buf[(trail_start, y)].symbol(),
            "/",
            "the trail is right-aligned by display cells, not chars: {row:?}"
        );
        assert_eq!(
            buf[(trail_start + 5, y)].symbol(),
            "中",
            "wide characters occupy two cells"
        );
    }

    #[test]
    fn light_and_surfaces_themes_keep_selected_row_contrast() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(vec![entry("alpha", true), entry("beta", true)]);
        let screen = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(screen);

        let light = crate::theme::Theme::from_id("light");
        render_path_picker(&mut p, screen, &mut buf, light);
        let rows = p.last_rows;
        let y = selected_row_y(&p);
        assert_ne!(
            light.ui(Color::White),
            Color::White,
            "light themes map literal white to a dark ink"
        );
        assert_eq!(
            buf[(rows.x, y)].fg,
            light.ui(Color::White),
            "selected-row text goes through theme.ui(Color::White)"
        );
        let primary = p.primary_rect;
        assert_eq!(
            buf[(primary.x, primary.y)].fg,
            light.ui(Color::White),
            "the primary button ink is themed too"
        );

        let loch = crate::theme::Theme::from_id("loch");
        let t = crate::theme::tones(loch).expect("Croft Loch has tones");
        render_path_picker(&mut p, screen, &mut buf, loch);
        let rows = p.last_rows;
        let y = selected_row_y(&p);
        assert_eq!(
            buf[(rows.x, y)].symbol(),
            crate::widgets::surface::ROW_BAR,
            "a surfaces theme paints the selection bar"
        );
        assert_eq!(buf[(rows.x, y)].fg, t.accent());
        assert_eq!(
            buf[(rows.x + 1, y)].bg,
            t.band(),
            "the selection band runs across the row"
        );
        let primary = p.primary_rect;
        assert_eq!(buf[(primary.x, primary.y)].fg, t.strong());
        assert_eq!(buf[(primary.x, primary.y)].bg, t.band());
    }

    #[test]
    fn complete_path_unwanted_returns_empty_and_skips_same_entry_aliases() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("alpha")).unwrap();
        std::fs::write(tmp.path().join("foo"), "x").unwrap();

        let unwanted = AtomicBool::new(true);
        let q = format!("{}/al", tmp.path().display());
        let hits = complete_path(&q, tmp.path(), None, PathPickerMode::OpenFile, &unwanted);
        assert!(
            hits.is_empty(),
            "a cancelled completion returns no rows: {hits:?}"
        );

        #[cfg(unix)]
        {
            let unwanted = AtomicBool::new(false);
            std::os::unix::fs::symlink(tmp.path().join("foo"), tmp.path().join("FOO")).unwrap();
            let q = format!("{}/FOO", tmp.path().display());
            let hits = complete_path(&q, tmp.path(), None, PathPickerMode::OpenFile, &unwanted);
            let folded = hits
                .iter()
                .filter(|e| e.name.eq_ignore_ascii_case("foo"))
                .count();
            assert_eq!(
                folded, 1,
                "an exact entry and its folded alias are one suggestion: {hits:?}"
            );
        }
    }

    #[test]
    fn scroll_cue_reserves_the_last_column_from_a_trail() {
        let mut p = PathPicker::new(PathPickerMode::OpenFile, PathBuf::from("/tmp"));
        p.set_entries(
            (0..20)
                .map(|i| PathEntry {
                    name: format!("item-{i:02}"),
                    path: PathBuf::from(format!("/trail/trail/trail/trail/file-{i:02}")),
                    is_dir: false,
                })
                .collect(),
        );
        let screen = Rect::new(0, 0, 100, 16);
        let mut buf = Buffer::empty(screen);
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let rows = p.last_rows;
        let bottom_y = rows.bottom() - 1;
        let bottom_idx = p
            .row_index_at(bottom_y)
            .expect("the last visible row is selectable");
        p.selected = bottom_idx;
        render_path_picker(&mut p, screen, &mut buf, crate::theme::Theme::BLACK);
        let rows = p.last_rows;
        let bottom_y = rows.bottom() - 1;
        let arrow_x = rows.right() - 1;
        assert_eq!(
            buf[(arrow_x, bottom_y)].symbol(),
            "\u{2193}",
            "rows below the fold draw the scroll cue"
        );
        let row = row_string(&buf, rows, bottom_y);
        assert!(row.contains("file-07"), "{row:?}");
        assert_eq!(
            buf[(arrow_x - 1, bottom_y)].symbol(),
            "7",
            "the trail ends before the reserved cue column: {row:?}"
        );
    }
}
