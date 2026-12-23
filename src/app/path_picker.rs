//! The File menu's path picker: "Open File…" and "Open Folder…" share one
//! modal. This module owns the app side — opening and closing the popup,
//! routing keys, mouse and paste, running the folder listing and path
//! completion on background jobs, and carrying out the chosen file or
//! folder.

use super::*;
use crate::widgets::path_picker::{
    PathEntry, PathPickerMode, complete_path, completion_text, list_folder,
};
use crate::widgets::picker_rows::{PickerMouse, answer_mouse};

/// A folder-listing request for the background lister.
pub(super) struct PathPickerListing {
    pub(super) cwd: PathBuf,
    pub(super) mode: PathPickerMode,
}

/// The lister's answer, carrying the request it belongs to so a stale answer
/// can never replace a newer folder's rows.
pub(super) struct PathListAnswer {
    pub(super) cwd: PathBuf,
    pub(super) mode: PathPickerMode,
    pub(super) entries: Vec<PathEntry>,
    pub(super) error: Option<String>,
}

/// Lists the current folder, for the newest request (#949 pattern).
pub(super) type PathPickerLister = crate::jobs::Latest<PathPickerListing, PathListAnswer>;

/// A path-completion request for the background completer.
pub(super) struct PathPickerCompletion {
    pub(super) query: String,
    pub(super) base: PathBuf,
    pub(super) home: Option<PathBuf>,
    pub(super) mode: PathPickerMode,
}

/// The completer's answer, carrying the request it answers.
pub(super) struct PathCompletionAnswer {
    pub(super) query: String,
    pub(super) base: PathBuf,
    pub(super) mode: PathPickerMode,
    pub(super) suggestions: Vec<PathEntry>,
}

/// Completes a typed path, for the newest request (#949 pattern).
pub(super) type PathPickerCompleter =
    crate::jobs::Latest<PathPickerCompletion, PathCompletionAnswer>;

/// Build the path picker's folder lister. No thread starts until the first
/// listing is asked for.
pub(super) fn path_picker_lister() -> PathPickerLister {
    crate::jobs::Latest::new("path-picker-list", |req: PathPickerListing, unwanted| {
        let (entries, error) = match list_folder(&req.cwd, req.mode, unwanted) {
            Ok(entries) => (entries, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        PathListAnswer {
            cwd: req.cwd,
            mode: req.mode,
            entries,
            error,
        }
    })
}

/// Build the path picker's completer. No thread starts until the first query
/// is typed.
pub(super) fn path_picker_completer() -> PathPickerCompleter {
    crate::jobs::Latest::new(
        "path-picker-complete",
        |req: PathPickerCompletion, unwanted| {
            let suggestions = complete_path(
                &req.query,
                &req.base,
                req.home.as_deref(),
                req.mode,
                unwanted,
            );
            PathCompletionAnswer {
                query: req.query,
                base: req.base,
                mode: req.mode,
                suggestions,
            }
        },
    )
}

/// Put a synthetic `..` row at the top of a folder listing when `cwd` has a
/// parent, so the picker can always walk back up with Enter or a click.
fn path_picker_entries_with_parent(
    cwd: &std::path::Path,
    mut entries: Vec<PathEntry>,
) -> Vec<PathEntry> {
    if let Some(parent) = cwd.parent() {
        entries.insert(
            0,
            PathEntry {
                name: String::from(".."),
                path: parent.to_path_buf(),
                is_dir: true,
            },
        );
    }
    entries
}

impl App {
    /// Open the path picker for `mode` at the workspace root.
    pub(super) fn open_path_picker(&mut self, mode: PathPickerMode) {
        let root = self.workspace_root().to_path_buf();
        self.close_path_picker();
        let mut picker = crate::widgets::path_picker::PathPicker::new(mode, root);
        picker.listing_folder = true;
        self.path_picker = Some(picker);
        self.overlays.popup_clear.request();
        self.start_path_listing();
        self.status = match mode {
            PathPickerMode::OpenFile => {
                String::from("Open File: type a path or pick a file \u{2014} Esc cancels")
            }
            PathPickerMode::OpenFolder => {
                String::from("Open Folder: type a path or pick a folder \u{2014} Esc cancels")
            }
        };
    }

    /// Close the path picker and let go of any folder listing or completion
    /// still in flight.
    pub(super) fn close_path_picker(&mut self) {
        self.path_picker_lister.forget();
        self.path_picker_completer.forget();
        if self.path_picker.take().is_some() {
            self.overlays.popup_clear.request();
            self.overlays.activity.mark_dirty();
            self.overlays.welcome.mark_dirty();
            self.overlays.hero.mark_dirty();
            self.invalidate_editor_image_layouts();
            self.status.clear();
        }
    }

    /// Ask the background lister for the open picker's current folder.
    fn start_path_listing(&mut self) {
        let Some(picker) = self.path_picker.as_mut() else {
            return;
        };
        picker.listing_folder = true;
        let request = PathPickerListing {
            cwd: picker.cwd.clone(),
            mode: picker.mode,
        };
        if let Err(e) = self.path_picker_lister.ask(request) {
            picker.listing_folder = false;
            picker.set_notice(Some(format!("Could not list the folder: {e}")));
        }
    }

    /// Re-run completion for the open picker's input, off the UI thread.
    pub(super) fn refresh_path_picker_suggestions(&mut self) {
        let Some(picker) = self.path_picker.as_mut() else {
            return;
        };
        if picker.query.trim().is_empty() {
            picker.listing_suggestions = false;
            picker.suggestions.clear();
            picker.selected = picker.default_row();
            picker.scroll = 0;
            self.path_picker_completer.forget();
            return;
        }
        picker.listing_suggestions = true;
        picker.suggestions.clear();
        picker.selected = picker.default_row();
        picker.scroll = 0;
        let request = PathPickerCompletion {
            query: picker.query.clone(),
            base: picker.cwd.clone(),
            home: std::env::var_os("HOME").map(PathBuf::from),
            mode: picker.mode,
        };
        if let Err(e) = self.path_picker_completer.ask(request) {
            picker.listing_suggestions = false;
            picker.set_notice(Some(format!("Could not complete the path: {e}")));
        }
    }

    /// Collect the folder listing and path completion answers that landed
    /// since the last pass. Stale answers are dropped. Whether anything on
    /// screen changed.
    pub(super) fn poll_path_picker(&mut self) -> bool {
        let mut changed = false;
        match self.path_picker_lister.poll() {
            crate::jobs::Poll::Pending => {}
            crate::jobs::Poll::Done(answer) => {
                if let Some(picker) = self.path_picker.as_mut()
                    && picker.cwd == answer.cwd
                    && picker.mode == answer.mode
                {
                    picker.listing_folder = false;
                    let entries = path_picker_entries_with_parent(&answer.cwd, answer.entries);
                    picker.set_entries(entries);
                    if let Some(error) = answer.error {
                        picker.set_notice(Some(error));
                    }
                    changed = true;
                }
            }
            crate::jobs::Poll::Died => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.listing_folder = false;
                    picker.set_notice(Some(String::from("Could not list the folder")));
                    changed = true;
                }
            }
        }
        match self.path_picker_completer.poll() {
            crate::jobs::Poll::Pending => {}
            crate::jobs::Poll::Done(answer) => {
                if let Some(picker) = self.path_picker.as_mut()
                    && picker.cwd == answer.base
                    && picker.mode == answer.mode
                    && picker.query == answer.query
                {
                    picker.listing_suggestions = false;
                    picker.set_suggestions(answer.suggestions);
                    changed = true;
                }
            }
            crate::jobs::Poll::Died => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.listing_suggestions = false;
                    picker.set_notice(Some(String::from("Could not complete the path")));
                    changed = true;
                }
            }
        }
        changed
    }

    /// Keys while the path picker is open: everything goes to the picker.
    pub(super) fn handle_path_picker_key(&mut self, key: KeyEvent) {
        if self.path_picker.is_none() {
            return;
        }
        if key.modifiers == KeyModifiers::CONTROL {
            match key.code {
                KeyCode::Char('j') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.select_next();
                    }
                    return;
                }
                KeyCode::Char('k') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.select_prev();
                    }
                    return;
                }
                KeyCode::Char('f') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.page_down();
                    }
                    return;
                }
                KeyCode::Char('b') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.page_up();
                    }
                    return;
                }
                _ => {}
            }
        }
        if key.modifiers == KeyModifiers::ALT {
            match key.code {
                KeyCode::Char('n' | 'N') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.select_next_wrapped();
                    }
                    return;
                }
                KeyCode::Char('p' | 'P') => {
                    if let Some(picker) = self.path_picker.as_mut() {
                        picker.select_prev_wrapped();
                    }
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => self.close_path_picker(),
            KeyCode::Enter
                if key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::SUPER | KeyModifiers::META,
                ) =>
            {
                self.confirm_path_picker_primary();
            }
            KeyCode::Enter => self.activate_path_picker_default(),
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.cycle_path_picker_suggestion(false);
            }
            KeyCode::Tab => self.cycle_path_picker_suggestion(true),
            KeyCode::BackTab => self.cycle_path_picker_suggestion(false),
            KeyCode::Up => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.select_prev();
                }
            }
            KeyCode::Down => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.select_next();
                }
            }
            KeyCode::PageUp => {
                if let Some(picker) = self.path_picker.as_mut() {
                    for _ in 0..10 {
                        picker.select_prev();
                    }
                }
            }
            KeyCode::PageDown => {
                if let Some(picker) = self.path_picker.as_mut() {
                    for _ in 0..10 {
                        picker.select_next();
                    }
                }
            }
            KeyCode::Home => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.move_cursor_home();
                }
            }
            KeyCode::End => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.move_cursor_end();
                }
            }
            KeyCode::Left => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.move_cursor_left();
                }
            }
            KeyCode::Right => {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.move_cursor_right();
                }
            }
            KeyCode::Backspace => {
                let empty = self
                    .path_picker
                    .as_ref()
                    .is_some_and(|picker| picker.query.is_empty());
                if empty {
                    self.path_picker_parent();
                } else {
                    let changed = self
                        .path_picker
                        .as_mut()
                        .is_some_and(|picker| picker.pop_char());
                    if changed {
                        self.refresh_path_picker_suggestions();
                    }
                }
            }
            KeyCode::Delete => {
                let changed = self
                    .path_picker
                    .as_mut()
                    .is_some_and(|picker| picker.delete_char());
                if changed {
                    self.refresh_path_picker_suggestions();
                }
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::SUPER | KeyModifiers::META,
                ) =>
            {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.push_char(c);
                }
                self.refresh_path_picker_suggestions();
            }
            _ => {}
        }
    }

    /// Mouse events while the path picker is open: footer buttons, the clear
    /// button, row clicks, the wheel and click-outside-to-close.
    pub(super) fn handle_path_picker_mouse(&mut self, m: MouseEvent) {
        let Some(picker) = self.path_picker.as_ref() else {
            return;
        };
        if matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) {
            let (x, y) = (m.column, m.row);
            if picker.cancel_rect.width > 0 && rect_contains(picker.cancel_rect, x, y) {
                self.close_path_picker();
                return;
            }
            if picker.primary_rect.width > 0 && rect_contains(picker.primary_rect, x, y) {
                self.confirm_path_picker_primary();
                return;
            }
            if picker.clear_rect.width > 0 && rect_contains(picker.clear_rect, x, y) {
                self.clear_path_picker_query();
                return;
            }
            if rect_contains(picker.input_rect, x, y) {
                return;
            }
        }
        let accepted = match answer_mouse(self.path_picker.as_mut().expect("checked above"), m) {
            PickerMouse::Close => {
                self.close_path_picker();
                return;
            }
            PickerMouse::Accept => true,
            PickerMouse::Stay => false,
        };
        if accepted
            && let Some((is_suggestion, entry)) = self.path_picker.as_ref().and_then(|picker| {
                let entry = picker.selected_entry()?.clone();
                Some((picker.is_suggestion_index(picker.selected), entry))
            })
        {
            if is_suggestion {
                self.complete_path_picker_with(entry);
            } else {
                self.activate_path_picker_entry(entry);
            }
        }
    }

    /// Draw the path picker over the whole frame.
    pub(super) fn render_path_picker(&mut self, frame: &mut ratatui::Frame) {
        let full = frame.area();
        let theme = self.theme;
        let Some(picker) = self.path_picker.as_mut() else {
            return;
        };
        crate::widgets::path_picker::render_path_picker(picker, full, frame.buffer_mut(), theme);
    }

    fn set_path_picker_notice(&mut self, message: String) {
        if let Some(picker) = self.path_picker.as_mut() {
            picker.set_notice(Some(message));
        }
    }

    fn expand_path_picker_query(&self, query: &str) -> Option<PathBuf> {
        let picker = self.path_picker.as_ref()?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        crate::widgets::zoxide_jump::expand_path_query(query, &picker.cwd, home.as_deref())
    }

    /// Clear the input (`×` or programmatic), keeping the current folder.
    fn clear_path_picker_query(&mut self) {
        {
            let Some(picker) = self.path_picker.as_mut() else {
                return;
            };
            picker.clear_query();
        }
        self.path_picker_completer.forget();
    }

    /// Tab / Shift+Tab: move through the suggestion list and put the newly
    /// selected suggestion's path into the input, keeping the picker open
    /// and the current folder unchanged.
    fn cycle_path_picker_suggestion(&mut self, forward: bool) {
        if let Some(picker) = self.path_picker.as_mut() {
            picker.cycle_suggestion(forward);
        }
    }

    /// Fill `entry`'s path into the input (directories get a trailing `/`)
    /// and refresh the suggestions. Enter on an incomplete suggestion and
    /// clicks on a suggestion use this: they complete the typed path without
    /// switching the current folder or opening the entry.
    fn complete_path_picker_with(&mut self, entry: PathEntry) {
        let text = completion_text(&entry);
        if let Some(picker) = self.path_picker.as_mut() {
            picker.set_query(text);
        }
        self.refresh_path_picker_suggestions();
    }

    /// Backspace on an empty input: browse the parent folder.
    fn path_picker_parent(&mut self) {
        let Some(cwd) = self.path_picker.as_ref().map(|picker| picker.cwd.clone()) else {
            return;
        };
        if let Some(parent) = cwd.parent() {
            self.enter_path_picker_folder(parent.to_path_buf());
        }
    }

    /// Enter without Ctrl: confirm a typed directory path ending in `/`
    /// (bare `/` included), open a file suggestion whose full path is already
    /// in the input, otherwise complete the highlighted suggestion's path
    /// into the input; a current-folder row or the typed path is activated
    /// when no suggestion is selected. A directory path just filled by Tab is
    /// opened for browsing instead of being confirmed, so Tab then Enter
    /// never closes the picker or re-roots the workspace by surprise.
    fn activate_path_picker_default(&mut self) {
        let Some(picker) = self.path_picker.as_ref() else {
            return;
        };
        let query = picker.query.trim().to_string();
        let tab_completed = picker.tab_completed;
        if query.is_empty() {
            if let Some(entry) = picker.selected_entry().cloned() {
                self.activate_path_picker_entry(entry);
            }
            return;
        }
        // A path ending in `/` (including the filesystem root `/`) is a
        // complete directory: Enter confirms it instead of completing a
        // suggestion child, except when Tab just filled it in — then Enter
        // browses into the directory (the suggestion helper still reads
        // "Enter complete").
        if query.ends_with('/') {
            if tab_completed {
                if let Some(picker) = self.path_picker.as_mut() {
                    picker.tab_completed = false;
                }
                match self.expand_path_picker_query(&query) {
                    Some(expanded) if expanded.is_dir() => {
                        self.enter_path_picker_folder(expanded);
                    }
                    Some(expanded) => {
                        let shown = crate::widgets::zoxide_jump::display_path(&expanded);
                        self.set_path_picker_notice(format!("Not a folder: {shown}"));
                    }
                    None => {
                        self.set_path_picker_notice(format!("Could not resolve path: {query}"));
                    }
                }
                return;
            }
            self.confirm_path_picker_primary();
            return;
        }
        let suggestion_selected =
            !picker.suggestions.is_empty() && picker.is_suggestion_index(picker.selected);
        if suggestion_selected {
            let entry = picker.suggestions[picker.selected].clone();
            if !entry.is_dir
                && self
                    .expand_path_picker_query(&query)
                    .is_some_and(|expanded| expanded == entry.path)
            {
                self.open_path_picker_file(entry.path);
            } else {
                self.complete_path_picker_with(entry);
            }
            return;
        }
        if picker.suggestions.is_empty() {
            if picker.listing_suggestions {
                // A completion is still in flight: take the typed path itself
                // when it already exists, and never an older highlighted row.
                if let Some(expanded) = self.expand_path_picker_query(&query)
                    && expanded.exists()
                {
                    self.activate_expanded_path(expanded);
                } else {
                    self.set_path_picker_notice(String::from("Still listing\u{2026}"));
                }
                return;
            }
            self.activate_path_picker_typed();
            return;
        }
        // Suggestions are listed and the highlight walked down into the
        // current-folder rows: take that row.
        if let Some(entry) = picker.selected_entry().cloned() {
            self.activate_path_picker_entry(entry);
            return;
        }
        self.activate_path_picker_typed();
    }

    /// Ctrl+Enter and the footer's primary button.
    fn confirm_path_picker_primary(&mut self) {
        let Some(picker) = self.path_picker.as_ref() else {
            return;
        };
        let mode = picker.mode;
        let query = picker.query.trim().to_string();
        match mode {
            PathPickerMode::OpenFile => {
                if !query.is_empty() {
                    if let Some(expanded) = self.expand_path_picker_query(&query) {
                        if expanded.is_dir() {
                            self.enter_path_picker_folder(expanded);
                            return;
                        }
                        if expanded.exists() {
                            self.open_path_picker_file(expanded);
                            return;
                        }
                    }
                    self.set_path_picker_notice(format!("No such file or folder: {query}"));
                    return;
                }
                if let Some(entry) = self
                    .path_picker
                    .as_ref()
                    .and_then(|p| p.selected_entry().cloned())
                {
                    self.activate_path_picker_entry(entry);
                }
            }
            PathPickerMode::OpenFolder => {
                if query.is_empty() {
                    if let Some(cwd) = self.path_picker.as_ref().map(|picker| picker.cwd.clone()) {
                        self.choose_path_picker_folder(cwd);
                    }
                    return;
                }
                let Some(expanded) = self.expand_path_picker_query(&query) else {
                    self.set_path_picker_notice(format!("Could not resolve path: {query}"));
                    return;
                };
                if !expanded.exists() {
                    self.set_path_picker_notice(format!("No such folder: {query}"));
                    return;
                }
                if !expanded.is_dir() {
                    let shown = crate::widgets::zoxide_jump::display_path(&expanded);
                    self.set_path_picker_notice(format!("Not a folder: {shown}"));
                    return;
                }
                self.choose_path_picker_folder(expanded);
            }
        }
    }

    /// Resolve the typed path and act on it as a plain Enter would.
    fn activate_path_picker_typed(&mut self) {
        let Some(picker) = self.path_picker.as_ref() else {
            return;
        };
        let query = picker.query.trim().to_string();
        let Some(expanded) = self.expand_path_picker_query(&query) else {
            self.set_path_picker_notice(format!("Could not resolve path: {query}"));
            return;
        };
        self.activate_expanded_path(expanded);
    }

    /// Act on an already-expanded typed path.
    fn activate_expanded_path(&mut self, expanded: PathBuf) {
        let Some(picker) = self.path_picker.as_ref() else {
            return;
        };
        let mode = picker.mode;
        let shown = crate::widgets::zoxide_jump::display_path(&expanded);
        match mode {
            PathPickerMode::OpenFile => {
                if expanded.is_dir() {
                    self.enter_path_picker_folder(expanded);
                } else if expanded.exists() {
                    self.open_path_picker_file(expanded);
                } else {
                    self.set_path_picker_notice(format!("No such file or folder: {shown}"));
                }
            }
            PathPickerMode::OpenFolder => {
                if expanded.is_dir() {
                    self.enter_path_picker_folder(expanded);
                } else {
                    self.set_path_picker_notice(format!("Not a folder: {shown}"));
                }
            }
        }
    }

    /// Activate one suggestion or current-folder entry: directories browse
    /// into themselves, files open in the editor.
    fn activate_path_picker_entry(&mut self, entry: PathEntry) {
        if entry.is_dir {
            self.enter_path_picker_folder(entry.path);
        } else if self
            .path_picker
            .as_ref()
            .is_some_and(|picker| picker.mode == PathPickerMode::OpenFile)
        {
            self.open_path_picker_file(entry.path);
        }
    }

    /// Browse into `folder`, clearing the input and re-listing its entries.
    fn enter_path_picker_folder(&mut self, folder: PathBuf) {
        if !folder.is_dir() {
            let shown = crate::widgets::zoxide_jump::display_path(&folder);
            self.set_path_picker_notice(format!("Not a folder: {shown}"));
            return;
        }
        let folder = folder.canonicalize().unwrap_or(folder);
        {
            let Some(picker) = self.path_picker.as_mut() else {
                return;
            };
            if picker.cwd == folder {
                // Re-listing the folder already shown is fine, but drop any
                // stale input so the list is usable again.
                picker.clear_query();
            } else {
                // Drop the old folder's rows before the background listing
                // answers, so the list reads "Listing…" instead of showing
                // stale clickable entries from the previous folder.
                picker.cwd = folder;
                picker.entries.clear();
                picker.selected = 0;
                picker.scroll = 0;
                picker.clear_query();
            }
            picker.listing_folder = true;
        }
        self.path_picker_completer.forget();
        self.start_path_listing();
    }

    /// Open `path` in a pinned tab and focus the editor. A failure keeps the
    /// picker open with its notice.
    fn open_path_picker_file(&mut self, path: PathBuf) {
        if path.is_dir() {
            self.enter_path_picker_folder(path);
            return;
        }
        if !path.exists() {
            let shown = crate::widgets::zoxide_jump::display_path(&path);
            self.set_path_picker_notice(format!("No such file: {shown}"));
            return;
        }
        match self.editor.open_pinned(&path) {
            Ok(()) => {
                self.close_path_picker();
                self.sync_open_file_poll_mtime();
                self.focus_pane(Pane::Editor);
                self.status = format!("Opened {}", self.status_path(&path));
            }
            Err(e) => {
                let shown = crate::widgets::zoxide_jump::display_path(&path);
                self.set_path_picker_notice(format!("Couldn't open {shown}: {e}"));
            }
        }
    }

    /// Choose `folder`: canonicalize it, no-op when it is the primary root,
    /// else close the picker first and re-root the workspace onto it.
    fn choose_path_picker_folder(&mut self, folder: PathBuf) {
        if !folder.is_dir() {
            let shown = crate::widgets::zoxide_jump::display_path(&folder);
            self.set_path_picker_notice(format!("Not a folder: {shown}"));
            return;
        }
        let folder = folder.canonicalize().unwrap_or(folder);
        let current = self.workspace_root().to_path_buf();
        let current = current.canonicalize().unwrap_or(current);
        if folder == current {
            self.close_path_picker();
            self.status = format!(
                "Already in {}",
                crate::widgets::zoxide_jump::display_path(&folder)
            );
            return;
        }
        self.close_path_picker();
        self.change_workspace_root(folder);
    }
}
