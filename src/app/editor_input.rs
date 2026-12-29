//! Editor keys, vim mode, macros, multi-cursor and line commands, typing toggles,
//! copy, cut and paste routing and the clipboard, and reading dropped file paths out
//! of a paste.

use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum VimOp {
    #[default]
    None,
    G,
    Y,
}

/// The scrolling and viewport commands shared by the command palette,
/// `keybindings.json` and Vim's scrolling motions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageCommand {
    PageUp,
    PageDown,
    HalfPageUp,
    HalfPageDown,
    ScrollLineUp,
    ScrollLineDown,
    RevealCenter,
    RevealTop,
    RevealBottom,
}

impl EditorVimChord {
    pub(super) fn reset(&mut self) {
        self.op = VimOp::None;
        self.count = 0;
    }
}

impl App {
    /// VS Code "Change All Occurrences" (Cmd/Ctrl+F2): select every textual
    /// match of the word under the cursor in the current file as multi-cursor
    /// carets so the next keystrokes edit them all at once.
    pub(super) fn start_change_all_occurrences(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let n = self.editor.select_all_occurrences_of_word_at_cursor();
        if n == 0 {
            self.status = String::from("No symbol under cursor");
        } else {
            self.status = format!("Selected {n} occurrences (type to replace, Esc to cancel)");
        }
    }

    /// VS Code "Select All Occurrences of Find Match" (`Cmd+Shift+L`,
    /// #1558): a selection on every match of the selection, or of the word
    /// at the caret.
    pub(super) fn select_all_occurrences(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let n = self.editor.select_all_occurrences();
        self.status = if n == 0 {
            String::from("Nothing to select: select text on one line, or put the caret on a word")
        } else {
            format!("Selected {n} occurrences (type to replace, Esc to cancel)")
        };
    }

    /// VS Code "Add Cursors to Line Ends" (`Shift+Alt+I`, #1558): a caret at
    /// the end of each selected line.
    pub(super) fn add_cursors_to_line_ends(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let n = self.editor.add_cursors_to_line_ends();
        self.status = if n == 0 {
            String::from("Select the lines to put cursors at the ends of")
        } else {
            format!("{n} cursors at line ends")
        };
    }

    /// VS Code "Expand Line Selection" (`Cmd+L` / `Ctrl+L`, #1570): select
    /// the caret's whole line, and one more line on each further press.
    pub(super) fn expand_line_selection(&mut self) {
        if self.editor_is_text() {
            self.editor.expand_line_selection();
        }
    }

    /// VS Code "Add Selection to Next Find Match" (`Cmd+D`): select the word
    /// under the cursor, then grow the multi-cursor one occurrence per press.
    pub(super) fn start_select_next_occurrence(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let n = self.editor.select_next_occurrence();
        if n == 0 {
            self.status = String::from("No symbol under cursor");
        } else if n > 1 {
            self.status = format!("Selected {n} occurrences (type to replace, Esc to cancel)");
        }
    }

    /// VS Code "Delete Line" (`Cmd+Shift+K`): delete the cursor's line, or
    /// every line a selection touches, yanking the removed text to the
    /// clipboard. Replaces the old `Cmd+d d` convenience, whose leader now
    /// belongs to Add Selection to Next Match.
    pub(super) fn delete_current_line(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let yanked = self.editor.delete_caret_lines();
        let n = yanked.lines().count();
        let lines = if n == 1 { "line" } else { "lines" };
        self.status = if yanked.is_empty() {
            format!("Deleted {n} {lines}")
        } else {
            let landing = self.copy_where_pasted(&yanked);
            format!("Deleted {n} {lines}{}", landing.note())
        };
    }

    /// Kill from the caret to the end of its line, yanking the text to the
    /// clipboard (emacs `kill-line`). `Ctrl+K` in the editor on macOS and in
    /// vim mode; elsewhere `Ctrl+K` leads the `Cmd+K` chords (#843), and the
    /// palette's "Kill to End of Line" is the way here.
    pub(super) fn kill_to_end_of_line(&mut self) {
        if self.editor.has_non_text_view() {
            return;
        }
        let killed = self.editor.kill_to_eol();
        if !killed.is_empty() {
            let n = killed.chars().count();
            self.status = format!("Killed {n} chars{}", self.copy_where_pasted(&killed).note());
        }
    }

    /// Hand a paste to the pop-up that takes the keys, the way typing its
    /// characters would reach it: into the field of a pop-up that has one,
    /// at once and without the line breaks, and dropped by one that has
    /// none. True when a pop-up was open, so the paste never reaches the
    /// file, the shell or the panel the pop-up hides (#2665). The pop-ups
    /// are asked in the order `handle_key_inner` answers them, except that
    /// the input box and the four search pickers keep the order they had
    /// here. A paste is never replayed as keys: in a confirm, a typed `d`
    /// or `y` answers it.
    fn paste_into_popup(&mut self, s: &str) -> bool {
        let text: String = s.chars().filter(|c| !c.is_control()).collect();
        if self.pending_terminal_warning || self.message_card.is_some() {
            return true;
        }
        if let Some(ui) = self.approval_ui.as_mut() {
            // The reason for refusing an edit, once `r` has opened it.
            ui.paste_reason(&text);
            return true;
        }
        if let Some(dialog) = self.connect_dialog.as_mut() {
            // A password, passphrase or code; ignored while none is asked.
            dialog.push_input_str(&text);
            return true;
        }
        if let Some(modal) = self.shortcuts_modal.as_mut() {
            if modal.editing {
                modal.type_filter_text(&text);
            }
            return true;
        }
        if self.input_prompt.is_none()
            && self.list_picker.is_none()
            && self.input_form.is_none()
            && let Some(ed) = self.settings_editor.as_mut()
        {
            ed.type_query_text(&text);
            return true;
        }
        if self.input_form.is_some() {
            self.insert_input_form_text(s);
            return true;
        }
        if let Some(prompt) = self.input_prompt.as_mut() {
            // Line breaks become spaces: dropping them glued the last word
            // of one line to the first of the next.
            let flat: String = s
                .chars()
                .map(|c| {
                    if matches!(c, '\n' | '\r' | '\t') {
                        ' '
                    } else {
                        c
                    }
                })
                .filter(|c| !c.is_control())
                .collect();
            prompt.push_str(&flat);
        }
        if self.input_prompt.is_some() {
            self.refresh_add_watch_completions();
            return true;
        }
        if let Some(palette) = self.command_palette.as_mut() {
            text.chars().for_each(|c| palette.push_char(c));
            return true;
        }
        if let Some(picker) = self.go_to_symbol.as_mut() {
            text.chars().for_each(|c| picker.push_char(c));
            return true;
        }
        if let Some(picker) = self.workspace_symbols.as_mut() {
            text.chars().for_each(|c| picker.push_char(c));
            self.workspace_symbols_requery();
            return true;
        }
        if let Some(finder) = self.file_finder.as_mut() {
            finder.push_str(&text);
            self.follow_quick_open_prefix();
            return true;
        }
        if self.process_picker.is_some() {
            return true;
        }
        if let Some(jump) = self.zoxide_jump.as_mut() {
            text.chars().for_each(|c| jump.push_char(c));
            self.refresh_zoxide_results();
            return true;
        }
        if self.path_picker.is_some() {
            let changed = self
                .path_picker
                .as_mut()
                .is_some_and(|picker| picker.push_str(&text));
            if changed {
                self.refresh_path_picker_suggestions();
            }
            return true;
        }
        if let Some(history) = self.command_history_popup.as_mut() {
            text.chars().for_each(|c| history.push_char(c));
            self.refresh_command_history_results();
            return true;
        }
        if let Some(picker) = self.branch_picker.as_mut() {
            text.chars().for_each(|c| picker.push_char(c));
            return true;
        }
        if self.commit_filter.is_some() {
            let opts = self.commit_graph_options.clone();
            if let Some(picker) = self.commit_filter.as_mut() {
                text.chars().for_each(|c| picker.push_char(c));
                if !text.is_empty() {
                    picker.reset_after_query_change(&opts);
                }
            }
            return true;
        }
        if self.commit_branch_popup.is_some() {
            return true;
        }
        if self.commit_find.is_some() {
            let changed = self
                .commit_find
                .as_mut()
                .is_some_and(|popup| popup.push_str(&text));
            if changed {
                self.commit_find_query_changed();
            }
            return true;
        }
        if let Some(picker) = self.list_picker.as_mut() {
            text.chars().for_each(|c| picker.push_char(c));
            return true;
        }
        // The confirms answered before the single-line prompt.
        if self.pending_lossy_save.is_some()
            || self.pending_unsaved.is_some()
            || self.pending_replace_all.is_some()
            || self.pending_unsaved_scm.is_some()
            || self.pending_stash_drop.is_some()
            || self.pending_discard_all
            || self.pending_run_block.is_some()
            || self.pending_rerun_command.is_some()
        {
            return true;
        }
        if self.pending_terminal_paste.is_some() {
            // It holds the first paste, which this one neither replaces
            // nor slips past into the shell.
            self.status = String::from("Resolve the pending paste before pasting again");
            return true;
        }
        if self.pending_broadcast_enable {
            return true;
        }
        // New File, Rename and the other single-line prompts take it at the
        // caret, as the find bar does.
        if let Some(prompt) = self.prompt.as_mut() {
            prompt.insert(&text);
            return true;
        }
        // The confirms answered after it, then a right-click menu, which
        // takes every key while it is open and has no field (Codex).
        self.pending_local_open.is_some()
            || self.pending_discard.is_some()
            || self.pending_diff_open_create.is_some()
            || self.context_menu.is_some()
    }

    /// Clear transient modal editing state (pending remaps, Insert/Replace
    /// recording, Visual Block carets, incsearch preview, `:s///c` prompt).
    pub(super) fn vim_clear_transient_state(&mut self, clear_selection: bool) {
        self.vim_remap.clear_pending();
        self.vim_remap_editor = None;
        self.vim_pane_window = false;
        self.vim.cancel_pending_window();
        self.vim_insert_session = None;
        self.vim_incsearch_origin = None;
        self.diff_vim_incsearch_origin = None;
        self.vim_substitute_confirm = None;
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.vim_block_anchor = None;
        self.vim_block_head = None;
        self.vim_block_editor = None;
        self.vim_block_insert = false;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.editor.collapse_carets();
        if clear_selection {
            self.editor.clear_selection();
            // Diff 视图切换 Vim 开关时同步清掉 diff 选区，避免 Vim Visual 选区
            // 在关闭 Vim 后把右栏静默切入内联编辑态，或反之残留编辑选区高亮。
            if let Some(diff) = self.editor.diff.as_mut() {
                diff.clear_selection();
            }
        }
    }

    /// Flip native modal (vim) editing on or off. Driven by the global Cmd+E
    /// shortcut, so it can fire from any pane. Turning it off also dismisses
    /// any lingering `/` `?` search-match highlights, since the modal layer is
    /// the only place that clears them.
    pub(super) fn toggle_vim_mode(&mut self) {
        // The Vim modal layer is a bundled, toggleable extension: when disabled
        // in the Extensions panel, Cmd+E is inert (and any active session is
        // force-ended so a disable can't strand the editor in modal mode).
        self.vim_clear_transient_state(true);
        if !self.is_extension_enabled("vim") {
            if self.vim.enabled {
                self.vim.toggle();
                self.end_vim_undo_groups();
            }
            self.status = String::from("Vim extension is disabled");
            return;
        }
        self.vim.toggle();
        // A change left open in Insert mode ends with the mode (#934).
        self.end_vim_undo_groups();
        if self.vim.enabled {
            self.vim_clamp_normal_col();
            self.status = String::from("vim mode on");
        } else {
            self.editor.active_search_match = None;
            self.editor
                .set_search_highlight(None, crate::search::SearchOpts::default());
            self.status = String::from("vim mode off");
        }
        // Saved as the mode the next launch starts in (#1286). Under test
        // only into a config dir the test chose, never the developer's.
        self.vim_mode_pref = self.vim.enabled;
        if !cfg!(test) || self.config_dir != crate::paths::config_dir() {
            self.report_unsaved_setting(crate::prefs::save_vim_mode_in(
                &self.config_dir,
                self.vim.enabled,
            ));
        }
    }

    /// Follow the `vim_mode` pref (#1286) at launch and on a settings
    /// reload: Vim mode on when it is set and the `vim` extension is
    /// enabled. Only a change of the pref moves the live mode, so a reload
    /// for another setting leaves the mode, and Insert or Normal, as it is.
    pub(super) fn follow_vim_mode_pref(&mut self, want: bool) {
        if want == self.vim_mode_pref {
            return;
        }
        self.vim_mode_pref = want;
        let on = want && self.is_extension_enabled("vim");
        if on != self.vim.enabled {
            self.vim_clear_transient_state(true);
            self.vim.toggle();
            self.end_vim_undo_groups();
            if on {
                self.vim_clamp_normal_col();
            } else {
                self.editor.active_search_match = None;
                self.editor
                    .set_search_highlight(None, crate::search::SearchOpts::default());
            }
        }
    }

    /// Flip `multi_cursor_persist`: whether every caret survives ordinary
    /// movement and Enter instead of collapsing to one. Saved as the mode
    /// the next launch starts in, like Vim mode; under test it only writes a
    /// config dir the test chose.
    pub(super) fn toggle_multi_cursor_persist(&mut self) {
        self.multi_cursor_persist = !self.multi_cursor_persist;
        self.status = format!(
            "Multi-Cursor Persistence: {}",
            if self.multi_cursor_persist {
                "on"
            } else {
                "off"
            }
        );
        if !cfg!(test) || self.config_dir != crate::paths::config_dir() {
            self.report_unsaved_setting(crate::prefs::save_multi_cursor_persist_in(
                &self.config_dir,
                self.multi_cursor_persist,
            ));
        }
    }

    /// Increment (`delta` 1) or decrement (`delta` -1) the number under the
    /// cursor, reporting in the status bar when there is nothing to bump so
    /// the keystroke never looks broken.
    pub(super) fn bump_number_under_cursor(&mut self, delta: i64) {
        if !self.editor_is_text() {
            return;
        }
        if !self.editor.bump_number(delta) {
            self.status = String::from("No number at or after the cursor on this line");
        }
    }

    pub(super) fn handle_editor_key(&mut self, key: KeyEvent) {
        let key = editor_erase_key(key, self.kitty_keyboard_supported);
        // Alt+J / Alt+K 在所有编辑器标签页（包括 COMMITS 视图和文本查找栏
        // 打开时）统一切换标签，放在最前面只判断一次：不能被查找栏当查询
        // 字符，也不能由 COMMITS 分支各自重复处理。菜单/弹层打开时顶层路由
        // 已先消费这两个键。
        if is_next_tab_key(key) {
            self.switch_editor_tab(true);
            return;
        }
        if is_prev_tab_key(key) {
            self.switch_editor_tab(false);
            return;
        }
        // COMMITS 编辑器标签页：保留关闭标签页的通用键，其余按键全部交给
        // COMMITS 自己的键盘处理（方向键、j/k、F/S/R、Ctrl+F 等），不能落到
        // 文本编辑器快捷键或 Vim 状态机。Vim 模式下 `Ctrl+w` 是窗口前缀
        // （用于分栏/窗格导航），此时用 `Alt+w` 关闭标签；Vim 关闭或不在
        // 窗口前缀状态时 `Ctrl+w` / `Cmd+w` 同样关标签。此分支排在查找栏
        // 之前：进入 COMMITS 时会清理文本查找栏，这里再兜底避免任何残留状态
        // 吞掉图的按键。
        if self.editor.commit_graph_view {
            if is_close_tab_key(key) {
                self.request_close_tab(self.editor.active_index());
                return;
            }
            // 分屏/标签切换漏网的 Vim 临态不能带进 COMMITS：否则块插入
            // 多光标等状态会留在旧文本标签上，且图按键不会走下方文本键的
            // 归一化。Vim 启用时在任何图按键前先归一化。
            if self.vim.enabled {
                self.vim_normalize_for_current_view();
            }
            self.handle_commit_graph_key(key);
            return;
        }
        // Inline find bar (Cmd+F / Ctrl+F) eats every key while open.
        if self.editor_find.is_some() {
            self.handle_editor_find_key(key);
            return;
        }
        // A diff tab is read-only: leave Insert/Replace/Visual-Block left
        // over from another tab instead of letting its keystrokes reach the
        // hidden buffer.
        if self.vim.enabled {
            self.vim_normalize_for_current_view();
        }
        // Capture the literal Insert/Replace keystrokes of the active change
        // so `.` can replay the whole edit later, skipping keys while the
        // completion popup is up (if a key dismisses the popup and falls
        // through to the buffer, we record it right below).
        let had_completion_popup = self.completion.popup.is_some();
        if !had_completion_popup {
            self.record_vim_insert_key(key);
        }
        // The Vim command/search lines and Insert/Replace-mode editing chords
        // own their keys ahead of every host shortcut below (Ctrl+W would
        // otherwise close the tab, Ctrl+O open a line, ...).
        if self.vim.enabled {
            let cmdline = matches!(
                self.vim.mode(),
                crate::vim::VimMode::Command | crate::vim::VimMode::Search
            );
            let editing_ctrl = self.vim.owns_editing_ctrl_key(key)
                && self
                    .vim_handle_keys
                    .get(&crate::keymap::Chord::from_event(key))
                    != Some(&false);
            let early = (cmdline
                && !key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::SUPER))
                || editing_ctrl;
            if early && self.vim_feed_editor_key(key) {
                return;
            }
        }
        // The diff view routes every key through its own handler, including
        // the retired F7 / Shift+F7 (swallowed there) and its Alt+arrow
        // hunk/overwrite chords, before the text-editor gutter-change jump
        // below can claim F7.
        if self.editor.diff.is_some() && matches!(key.code, KeyCode::F(7)) {
            self.route_diff_key(key);
            return;
        }
        // F7 / Shift+F7 and Ctrl+Alt+Up/Down (Cmd+Opt on macOS), plus the
        // Ctrl-only fallback when a terminal/SSH client drops Alt from
        // Ctrl+Alt+arrows, in a buffer with merge conflicts: jump between the
        // blocks, the same chords the diff view uses for its hunks and the
        // merge editor for its Result regions (VS Code's "Go to Next/Previous
        // Conflict"). Only claimed while conflicts exist, so the keys keep
        // their normal meaning everywhere else; Ctrl+Alt+Shift+* stays with
        // column selection and Vim's half-typed input owns the keys instead
        // of hopping. While the completion popup or an inline suggestion owns
        // Ctrl+Down/Up (moving through completions / accepting the next
        // suggested line), let the ordinary editor path have the Ctrl-only
        // fallback instead of hopping conflicts. Ctrl+Alt and F7 keep their
        // existing priority.
        let ctrl_jump_yields = is_ctrl_only_change_jump_arrow(key)
            && (self.completion.popup.is_some()
                || self.editor.snippet_active()
                || self.editor.live_ghost_full().is_some());
        let jump_arrow = is_change_jump_arrow(key) && !ctrl_jump_yields;
        if (matches!(key.code, KeyCode::F(7)) || jump_arrow)
            && self.editor.diff.is_none()
            && self.editor.merge.is_none()
            && !self.editor.conflicts().is_empty()
        {
            if self.vim.enabled && self.vim.has_half_typed_command() {
                let _ = self.vim_feed_editor_key(key);
                return;
            }
            let backwards = if matches!(key.code, KeyCode::F(7)) {
                key.modifiers.contains(KeyModifiers::SHIFT)
            } else {
                key.code == KeyCode::Up
            };
            self.jump_conflict(backwards);
            return;
        }
        // F7 / Shift+F7 elsewhere: Go to Next / Previous Change over the
        // gutter's change bars (#1352), as the diff view walks its hunks.
        if matches!(key.code, KeyCode::F(7)) && self.editor.merge.is_none() {
            self.jump_editor_change(!key.modifiers.contains(KeyModifiers::SHIFT));
            return;
        }
        // Merge editor (#253): F7 hops the tracked Result regions (the
        // Result has no markers, so the arm above never claims it) and
        // Alt+Up/Down scrolls the source panes together. Every other key
        // falls through to the ordinary text path — the Result is a real
        // buffer.
        if self.editor.merge.is_some() {
            // Vim's half-typed input (`:`/`/` lines, counts, operators and
            // other pending prefixes) owns these keys: the Alt-modified
            // chords bypass the early cmdline guard above, and a pending
            // prefix never reaches it, so without this they would hop
            // conflicts and clear the selection mid-command.
            let nav_key = matches!(key.code, KeyCode::F(7))
                || jump_arrow
                || (matches!(key.code, KeyCode::Up | KeyCode::Down)
                    && key.modifiers.contains(KeyModifiers::ALT));
            if nav_key && self.vim.enabled && self.vim.has_half_typed_command() {
                let _ = self.vim_feed_editor_key(key);
                return;
            }
            if matches!(key.code, KeyCode::F(7)) {
                self.merge_jump(key.modifiers.contains(KeyModifiers::SHIFT));
                return;
            }
            // Ctrl+Alt+Up/Down (Cmd+Opt on macOS) and the Ctrl-only fallback
            // hop conflicts like F7 / Shift+F7, unless a completion popup or
            // inline suggestion owns the plain Ctrl form. Only a bare
            // Alt+Up/Down scrolls the source panes together; Shift-modified
            // combos fall through to the editor's column-selection chords.
            if jump_arrow {
                self.merge_jump(key.code == KeyCode::Up);
                return;
            }
            if key.modifiers == KeyModifiers::ALT && matches!(key.code, KeyCode::Up | KeyCode::Down)
            {
                let delta = if key.code == KeyCode::Up { -3 } else { 3 };
                if let Some(mv) = self.editor.merge.as_mut() {
                    mv.scroll_panes(delta);
                }
                return;
            }
        }
        if is_editor_find_key(key) {
            self.open_editor_find();
            return;
        }
        if is_editor_find_in_files_key(key) {
            self.search_word_under_cursor();
            return;
        }
        if is_editor_replace_key(key) {
            self.open_editor_replace();
            return;
        }
        // `.http`/`.rest` (#370): Cmd/Ctrl+Enter sends the request under
        // the caret, REST Client's own chord. Checked BEFORE the runnable
        // fence (#353), which claims the same chord: this arm is scoped to
        // request files, so the two compose — a `.http` file sends, and
        // every other file falls through to the fence path with its
        // meaning intact.
        if matches!(key.code, KeyCode::Enter)
            && key
                .modifiers
                .intersects(KeyModifiers::SUPER | KeyModifiers::CONTROL)
            && self
                .editor
                .path
                .as_deref()
                .is_some_and(crate::http_file::is_http_file)
        {
            self.send_http_request_under_caret();
            return;
        }
        // Runnable docs (#353): Cmd+Enter runs the fence under the caret.
        // Outside a runnable fence it falls through to Insert Line Below
        // (#1571).
        if is_run_fence_key(key) && self.focus == Pane::Editor && self.run_fence_at_cursor(false) {
            return;
        }
        // Markdown: Toggle Preview (Cmd/Ctrl+Shift+V, the VS Code default).
        if is_markdown_preview_key(key) {
            self.toggle_markdown_preview();
            return;
        }
        // While the rendered preview is up the buffer is not visible, so
        // navigation scrolls the preview and every other key is swallowed
        // (no invisible edits). Cmd+Shift+V above flips back to the source.
        if self.editor.markdown_preview.is_some() {
            let notebook_editing = self
                .editor
                .markdown_preview
                .as_ref()
                .is_some_and(|m| m.notebook && m.notebook_editing.is_some());
            if !notebook_editing && self.preview_link_key(key) {
                return;
            }
            // Copy Path / Copy Relative Path first: their chords are
            // Cmd+Opt+C and Cmd+Opt+Shift+C, which the looser copy-key
            // predicate below also matches. They are meaningful while a
            // preview is up (the file has a path either way), and this
            // block returns unconditionally, so they must be dispatched
            // here or they never run.
            if is_copy_path_key(key) {
                if let Some(path) = self.editor.path.clone() {
                    self.copy_path_to_clipboard(path);
                }
                return;
            }
            if is_copy_relative_path_key(key) {
                if let Some(path) = self.editor.path.clone() {
                    self.copy_relative_path_to_clipboard(path);
                }
                return;
            }
            // Close Tab (Cmd/Ctrl+W) for the same reason: the close-tab check
            // further down, above the diff / sheet / image guards, is never
            // reached from here, so a rendered Markdown, document or media
            // preview could not be closed from the keyboard (#2069).
            if is_close_tab_key(key) {
                self.request_close_tab(self.editor.active_index());
                return;
            }
            // In-place notebook cell edit mode owns Cmd+C / Esc / typing (#1048).
            if self
                .editor
                .markdown_preview
                .as_ref()
                .is_some_and(|m| m.notebook && m.notebook_editing.is_some())
                && self.handle_notebook_key(key)
            {
                return;
            }
            // Copy the rendered selection (#215): the preview swallows every
            // other key, so without this branch Cmd+C here never copies.
            if is_editor_copy_key(key) {
                self.copy_editor_selection();
                return;
            }
            if matches!(key.code, KeyCode::Esc)
                && let Some(md) = self.editor.markdown_preview.as_mut()
                && md.has_selection()
            {
                md.selection = None;
                md.dragging = false;
                return;
            }
            if self.handle_notebook_key(key) {
                return;
            }
            let page = self.editor.text_rows() as i32;
            match key.code {
                KeyCode::Up => {
                    self.editor.scroll_markdown_preview(-1);
                }
                KeyCode::Down => {
                    self.editor.scroll_markdown_preview(1);
                }
                KeyCode::PageUp => {
                    self.editor.scroll_markdown_preview(-page);
                }
                KeyCode::PageDown | KeyCode::Char(' ') => {
                    self.editor.scroll_markdown_preview(page);
                }
                KeyCode::Home => {
                    self.editor.scroll_markdown_preview(i16::MIN as i32);
                }
                // The render pass clamps to the wrapped height, so jumping
                // far past the end lands exactly on the last page.
                KeyCode::End => {
                    self.editor.scroll_markdown_preview(i16::MAX as i32);
                }
                _ => {}
            }
            return;
        }
        // When both popups are visible, bare arrows belong to completion.
        // Alt+arrows still change the overload without moving a line.
        if matches!(key.code, KeyCode::Up | KeyCode::Down)
            && (key.modifiers == KeyModifiers::ALT
                || (key.modifiers.is_empty() && self.completion.popup.is_none()))
            && let Some(popup) = self.signature_help_popup.as_mut()
            && self.editor.path.as_ref() == Some(&popup.path)
            && popup.cycle(key.code == KeyCode::Up)
        {
            return;
        }
        // Completion popup intercepts navigation / accept / dismiss keys
        // before normal editor handling. Any other key dismisses the popup
        // and falls through so the character lands in the buffer.
        if self.handle_completion_popup_key(key) {
            return;
        }
        if had_completion_popup && self.completion.popup.is_none() {
            self.record_vim_insert_key(key);
        }
        // A snippet tab-stop session survives only plain typing, Backspace,
        // Delete, paste, and Tab (which advances it). Any other key ends the
        // session (and collapses mirrored stop carets) so Tab returns to its
        // normal indent role.
        if self.editor.snippet_active() && !snippet_key_continues(key) && !is_editor_paste_key(key)
        {
            self.editor.cancel_snippet();
        }
        // Esc closes the parameter-hints popup first (VS Code parity); a second
        // Esc then falls through to clear the selection / collapse cursors.
        if self.signature_help_popup.is_some() && matches!(key.code, KeyCode::Esc) {
            self.dismiss_signature_help();
            return;
        }
        // F4: focus the active file's next navigator comment box;
        // Shift+F4 ignores the nearest one.
        if matches!(key.code, KeyCode::F(4)) {
            if key.modifiers == KeyModifiers::SHIFT {
                self.ignore_focused_comment();
                return;
            }
            if key.modifiers.is_empty() {
                self.cycle_comment_box();
                return;
            }
        }
        if is_completion_trigger_key(key) {
            self.trigger_completion();
            return;
        }
        // Rename Symbol (F2) and Change All Occurrences (Cmd/Ctrl+F2) are only
        // meaningful on a text buffer, so they sit above the read-only diff /
        // sheet / image guards below. The sheet grid is editable and F2 is its
        // own "edit this cell" key (#1618), so there F2 falls through to it.
        if is_rename_symbol_key(key) && self.editor.sheet.is_none() {
            self.start_rename_symbol();
            return;
        }
        if is_change_all_occurrences_key(key) {
            self.start_change_all_occurrences();
            return;
        }
        if is_select_next_occurrence_key(key) {
            self.start_select_next_occurrence();
            return;
        }
        if is_select_all_occurrences_key(key) {
            self.select_all_occurrences();
            return;
        }
        if is_add_cursors_to_line_ends_key(key) {
            self.add_cursors_to_line_ends();
            return;
        }
        if is_expand_line_selection_key(key) {
            self.expand_line_selection();
            return;
        }
        if is_delete_line_key(key) {
            self.delete_current_line();
            return;
        }
        // VS Code "Reveal in Finder" (Cmd+Opt+R) for the active file. Works on
        // any tab backed by a real path (text, diff, sheet, image), so it sits
        // above the text-only guards. Local-macOS only, matching the Explorer
        // chord and the tab-menu entry; withheld on remote/headless sessions.
        if !self.session.is_remote && cfg!(target_os = "macos") && is_reveal_in_finder_key(key) {
            if let Some(path) = self.editor.path.clone() {
                self.reveal_in_finder(path);
            }
            return;
        }
        // VS Code "Copy Path" (Cmd+Opt+C): copy the active file's absolute path
        // to the clipboard. Works on any tab with a real path, local or remote;
        // a blank/untitled buffer is a no-op (the keystroke is still swallowed).
        if is_copy_path_key(key) {
            if let Some(path) = self.editor.path.clone() {
                self.copy_path_to_clipboard(path);
            }
            return;
        }
        // VS Code "Copy Relative Path" (Cmd+Opt+Shift+C): copy the active file's
        // path relative to the workspace root. Same path-or-no-op rule as Copy
        // Path; the keystroke is swallowed even on a blank/untitled buffer.
        if is_copy_relative_path_key(key) {
            if let Some(path) = self.editor.path.clone() {
                self.copy_relative_path_to_clipboard(path);
            }
            return;
        }
        // VS Code "Toggle Line Comment" (Cmd+/ / Ctrl+/), "Toggle Block
        // Comment" (Shift+Alt+A), and "View: Toggle Word Wrap" (Alt+Z). All
        // act on a text buffer, so they no-op on read-only diff / sheet /
        // image tabs (the keystroke is still swallowed). Each is also
        // reachable from the Command Palette, which guarantees parity on
        // terminals that don't deliver the Alt+letter chords.
        if is_toggle_line_comment_key(key) {
            // The palette's message too: a key that does nothing because the
            // language has no comment must say so (#1181); a blank line in
            // one that has does nothing quietly.
            if self.editor_is_text()
                && !self.editor.toggle_line_comment()
                && !self.editor.has_line_comment_syntax()
            {
                self.status = String::from("Toggle Line Comment: no comment for this language");
            }
            return;
        }
        if is_toggle_block_comment_key(key) {
            if self.editor_is_text() {
                self.editor.toggle_block_comment();
            }
            return;
        }
        if is_toggle_wrap_key(key) {
            if self.editor_is_text() {
                self.editor.toggle_wrap();
            }
            return;
        }
        // Cursor Align (Alt+A / Alt+F / Ctrl+Alt+A / Ctrl+Alt+L) pads
        // every caret's selection into one column. It needs a real text
        // buffer, so a diff, sheet or image tab swallows the chord untouched,
        // as the comment and wrap chords above do.
        if let Some(cmd) = align_command_for(key) {
            if self.editor_is_text() {
                self.run_command(cmd);
            }
            return;
        }
        // Alt+X: Send Selection/Line to Terminal — send the selection, or the
        // caret's line, to the terminal pane and run it.
        if is_run_selected_text_key(key) {
            self.run_selected_text_in_terminal();
            return;
        }
        // Alt+O: C/C++: Switch Header/Source (#1360), as VS Code's clangd
        // extension binds it. Other files keep the chord.
        if is_switch_header_source_key(key)
            && self
                .editor
                .path
                .as_deref()
                .is_some_and(crate::header_source::is_c_family)
        {
            self.switch_header_source();
            return;
        }
        // VS Code "Go to Bracket" (Cmd+Shift+\): jump the cursor to the
        // matching bracket. Also reachable from the Command Palette.
        if is_goto_bracket_key(key) {
            if self.editor_is_text() {
                self.editor.jump_to_matching_bracket();
            }
            return;
        }
        // VS Code "Select to Bracket" (Cmd+Opt+\): select the region between
        // the matching brackets, including the brackets.
        if is_select_to_bracket_key(key) {
            if self.editor_is_text() {
                self.editor.select_to_matching_bracket();
            }
            return;
        }
        // VS Code "Go Back" (Ctrl+-): the keyboard twin of the
        // Ctrl+Shift+click chord, so navigation history is reachable
        // without depending on the host terminal's mouse delivery (#31).
        if is_navigate_forward_key(key) {
            self.nav_forward();
            return;
        }
        if is_navigate_back_key(key) {
            self.nav_back();
            return;
        }
        if !cfg!(target_os = "macos") && editor_ctrl(key, 't') {
            self.open_workspace_symbols("");
            return;
        }
        if is_transpose_key(key) {
            if self.editor_is_text() {
                self.editor.transpose_chars();
            }
            return;
        }
        // VS Code "Convert Indentation to Spaces" (Cmd+Opt+Shift+S).
        if is_indentation_to_spaces_key(key) {
            if self.editor_is_text() {
                self.editor.indentation_to_spaces();
                self.status = String::from("Converted indentation to spaces");
            }
            return;
        }
        // VS Code "Convert Indentation to Tabs" (Cmd+Opt+Shift+T).
        if is_indentation_to_tabs_key(key) {
            if self.editor_is_text() {
                self.editor.indentation_to_tabs();
                self.status = String::from("Converted indentation to tabs");
            }
            return;
        }
        // VS Code's `files.trimFinalNewlines`, as a command (Cmd+Opt+Shift+N).
        if is_trim_final_newlines_key(key) {
            if self.editor_is_text() && self.editor.trim_final_newlines() {
                self.status = String::from("Trimmed final newlines");
            }
            return;
        }
        // Bookmarks: toggle on the cursor's line, then walk them with
        // Cmd+Opt+. / Cmd+Opt+, (VS Code's Bookmarks extension, nvim marks).
        if is_toggle_bookmark_key(key) {
            self.toggle_bookmark();
            return;
        }
        if is_next_bookmark_key(key) {
            self.goto_bookmark(true);
            return;
        }
        if is_prev_bookmark_key(key) {
            self.goto_bookmark(false);
            return;
        }
        if is_clear_bookmarks_key(key) {
            self.clear_bookmarks();
            return;
        }
        // Formerly palette-only editor commands, now each on a chord so none
        // ships without an accelerator (croft tenet: everything has a shortcut).
        if is_join_lines_key(key) {
            if self.editor_is_text() {
                self.editor.join_lines();
            }
            return;
        }
        if is_transform_upper_key(key) {
            if self.editor_is_text() {
                self.editor
                    .transform_selection_case(crate::widgets::editor::CaseTransform::Upper);
            }
            return;
        }
        if is_transform_lower_key(key) {
            if self.editor_is_text() {
                self.editor
                    .transform_selection_case(crate::widgets::editor::CaseTransform::Lower);
            }
            return;
        }
        if is_sort_lines_asc_key(key) {
            if self.editor_is_text() {
                self.editor.sort_lines(true);
            }
            return;
        }
        if is_sort_lines_desc_key(key) {
            if self.editor_is_text() {
                self.editor.sort_lines(false);
            }
            return;
        }
        if is_trim_trailing_whitespace_key(key) {
            if self.editor_is_text() && self.editor.trim_trailing_whitespace() {
                self.status = String::from("Trimmed trailing whitespace");
            }
            return;
        }
        if is_increment_number_key(key) {
            self.bump_number_under_cursor(1);
            return;
        }
        if is_decrement_number_key(key) {
            self.bump_number_under_cursor(-1);
            return;
        }
        if is_emmet_expand_key(key) {
            self.expand_emmet_abbreviation();
            return;
        }
        // VS Code "Format Document" (Cmd+Opt+Shift+F): reformat the whole buffer
        // through the language server. No-op on read-only diff / sheet / image.
        if is_format_document_key(key) {
            if self.editor_is_text() {
                self.start_format_document();
            }
            return;
        }
        if key.modifiers == KeyModifiers::ALT | KeyModifiers::SHIFT
            && let KeyCode::Char(c @ ('o' | 'O' | 's' | 'S')) = key.code
        {
            if self.editor_is_text() {
                self.start_source_action(if c.eq_ignore_ascii_case(&'o') {
                    ActionMenu::OrganizeImports
                } else {
                    ActionMenu::Source
                });
            }
            return;
        }
        // VS Code "Quick Fix" (Cmd+. / Ctrl+.): code actions at the cursor.
        if is_quick_fix_key(key) {
            if self.editor_is_text() {
                self.start_code_action();
            }
            return;
        }
        // Rebase todo (#620): single-key actions on commit lines.
        if self.rebase_todo_key(key) {
            return;
        }
        // Inline suggestion (#607): Tab accepts, Esc dismisses, Ctrl+Right
        // and Ctrl+Down take a word or a line of it (#1625).
        if self.inline_suggestion_key(key) {
            return;
        }
        // Search Editor (#615): Enter or F12 on a result row opens the match;
        // anywhere else both keep their usual meaning.
        if (key.code == KeyCode::Enter && key.modifiers.is_empty() || is_go_to_definition_key(key))
            && self.open_search_editor_result()
        {
            return;
        }
        // Go to Definition (F12) / References (Shift+F12) / Type Definition
        // (Ctrl+F12) / Implementations (Cmd+F12) / Declaration (Ctrl+Shift+F12),
        // the VS Code F12-family bindings, also need a real text buffer. All are
        // no-ops on read-only diff / sheet / image tabs; the keystroke is still
        // swallowed so it never leaks into the buffer.
        if is_peek_definition_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.peek_definition_at_cursor();
            }
            return;
        }
        if is_go_to_definition_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.request_definition_at_cursor();
            }
            return;
        }
        if is_go_to_declaration_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.request_declaration_at_cursor();
            }
            return;
        }
        if is_go_to_type_definition_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.request_type_definition_at_cursor();
            }
            return;
        }
        if is_go_to_implementation_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.request_implementation_at_cursor();
            }
            return;
        }
        if is_peek_references_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.peek_references_at_cursor();
            }
            return;
        }
        if is_go_to_references_key(key) {
            if self.editor.diff.is_none()
                && self.editor.sheet.is_none()
                && self.editor.image.is_none()
            {
                self.request_references_at_cursor();
            }
            return;
        }
        // Column (box) selection from the keyboard (#1560): VS Code's
        // Cmd+Shift+Opt (Ctrl+Shift+Alt) arrows and PageUp/PageDown, and
        // plain Shift+arrows while Column Selection Mode is on. Ahead of the
        // multi-cursor collapse below, since the box is carets it keeps
        // growing, and of Add Cursor, which used to take the Up/Down chords
        // and leave one caret.
        if let Some((rows, cols)) = self.column_select_key(key) {
            self.editor.column_select(rows, cols);
            return;
        }
        // Add Cursor Above / Below (Cmd+Opt+Up / Down, Ctrl+Alt+Up / Down):
        // ahead of the multi-cursor collapse below so repeating the chord adds
        // another caret instead of collapsing the existing extra carets first.
        if self.editor.has_multi_cursor()
            && !key.modifiers.contains(KeyModifiers::SHIFT)
            && key.modifiers.contains(KeyModifiers::ALT)
            && (key.modifiers.contains(KeyModifiers::SUPER)
                || key.modifiers.contains(KeyModifiers::CONTROL))
            && matches!(key.code, KeyCode::Up | KeyCode::Down)
        {
            match key.code {
                KeyCode::Up => self.editor.add_cursor_above(),
                KeyCode::Down => self.editor.add_cursor_below(),
                _ => unreachable!(),
            }
            return;
        }
        // While multi-cursor mode is live, printable typing / backspace /
        // delete fan out to every caret and Esc collapses back to one cursor.
        // Any other key collapses the carets and falls through to normal
        // single-cursor handling (e.g. an arrow moves just the primary).
        // With `multi_cursor_persist` on, movement and Enter act on every
        // caret instead; Esc and a mouse click still collapse.
        //
        // Vim's modal modes own every key (Visual Block keeps carets as its
        // highlight selection), and Vim Insert owns Esc so it closes Insert
        // and then collapses the block carets in `ExitInsert`.
        let vim_modal = self.vim.enabled
            && matches!(
                self.vim.mode(),
                crate::vim::VimMode::Normal
                    | crate::vim::VimMode::Visual
                    | crate::vim::VimMode::VisualLine
                    | crate::vim::VimMode::VisualBlock
            );
        let vim_insert_esc = self.vim.enabled
            && self.vim.mode() == crate::vim::VimMode::Insert
            && key.code == KeyCode::Esc;
        if self.editor.has_multi_cursor() && !vim_modal && !vim_insert_esc {
            // Handle vertical line commands before any fall-through can
            // discard carets. Movement and Enter also keep them by default.
            if self.handle_vertical_line_key(key) {
                return;
            }
            // Vim Normal and Visual modes own their keys (Enter included), so
            // the preference never reaches into them.
            if self.multi_cursor_persist
                && !(self.vim.enabled && self.vim.mode() != crate::vim::VimMode::Insert)
            {
                if let Some((motion, extend)) = multi_caret_motion(key) {
                    self.editor.multi_move(motion, extend);
                    return;
                }
                if key.code == KeyCode::Enter && key.modifiers.is_empty() {
                    self.editor.multi_newline();
                    return;
                }
            }
            if is_editor_paste_key(key) {
                let text = self.clipboard_text();
                self.paste_clipboard_into_editor(text.as_deref());
                return;
            }
            match key.code {
                KeyCode::Tab if key.modifiers.is_empty() && self.editor.snippet_active() => {
                    self.editor.snippet_next();
                    return;
                }
                KeyCode::Esc => {
                    self.editor.collapse_carets();
                    self.status = String::from("Cursors collapsed");
                    return;
                }
                KeyCode::Tab if key.modifiers.is_empty() => {
                    self.editor.multi_tab();
                    return;
                }
                KeyCode::BackTab | KeyCode::Tab if KeyModifiers::SHIFT.contains(key.modifiers) => {
                    self.editor.dedent_lines();
                    return;
                }
                KeyCode::Backspace | KeyCode::Delete if is_word_modifier(key.modifiers) => {
                    self.editor.multi_delete_word(key.code == KeyCode::Delete);
                    return;
                }
                KeyCode::Backspace => {
                    self.editor.multi_backspace();
                    return;
                }
                KeyCode::Delete => {
                    self.editor.multi_delete_forward();
                    return;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT)
                        && !key.modifiers.contains(KeyModifiers::SUPER) =>
                {
                    self.editor.multi_insert_char(c);
                    return;
                }
                _ => self.editor.collapse_carets(),
            }
        }
        // Close-tab (Cmd/Ctrl+W) applies to every tab type, so it sits above
        // the read-only diff / sheet / image guards below. Those guards each
        // short-circuit to a view-specific handler that has no close branch,
        // so without this hoist Cmd+W is silently swallowed on a diff, sheet,
        // or image tab and the tab can never be closed from the keyboard.
        if is_close_tab_key(key) {
            self.request_close_tab(self.editor.active_index());
            return;
        }
        if self.editor.diff.is_some() {
            self.route_diff_key(key);
            return;
        }
        if self.editor.sheet.is_some() {
            self.handle_sheet_key(key);
            return;
        }
        if self.editor.hex.is_some() {
            self.handle_hex_key(key);
            return;
        }
        if self.editor.archive.is_some() {
            self.handle_archive_key(key);
            return;
        }
        if self.editor.pr_review.is_some() {
            self.handle_pr_review_key(key);
            return;
        }
        if self.editor.fleet.is_some() {
            self.handle_fleet_key(key);
            return;
        }
        if self.editor.sarif.is_some() {
            self.handle_sarif_key(key);
            self.refresh_sarif_preview();
            return;
        }
        if self.editor.log.is_some() && self.handle_log_key(key) {
            return;
        }
        // Image preview tabs are read-only. PDF tabs page with every
        // navigation key (arrows, PageUp/PageDown, Space, Home/End) and with
        // the wheel; everything else is swallowed.
        if self.editor.image.is_some() {
            match key.code {
                KeyCode::Right | KeyCode::PageDown | KeyCode::Down | KeyCode::Char(' ') => {
                    self.step_pdf_page(1);
                }
                KeyCode::Left | KeyCode::PageUp | KeyCode::Up => {
                    self.step_pdf_page(-1);
                }
                KeyCode::Home => self.jump_pdf_page(1),
                KeyCode::End => self.jump_pdf_page(u32::MAX),
                _ => {}
            }
            return;
        }
        // Alt+D: Show Definition, the hover popup for the caret's symbol.
        // Handled ahead of Vim so it also works in modal Normal/Visual mode,
        // where Ctrl+K Ctrl+I is owned by Vim's Ctrl+K / Ctrl+I chords.
        if is_show_definition_key(key) {
            if self.editor_is_text() {
                self.show_hover_at_caret();
            }
            return;
        }
        // When modal editing is on it fully owns the editor pane and the
        // always-on `editor_vim_chord` convenience layer is bypassed. A
        // PassThrough means the key is not claimed by vim (Insert-mode typing,
        // or any Cmd/Ctrl shortcut in Normal mode) and falls through to the
        // editor's normal handling below.
        if self.vim.enabled {
            if self.vim_feed_editor_key(key) {
                return;
            }
        } else if self.handle_editor_vim_chord(key) {
            return;
        }
        // macOS keeps the readline keys alongside Cmd+A and Cmd+P.
        // Elsewhere Ctrl+A reaches Select All below. Only the editor
        // takes Ctrl+E as an alias for Quick Open.
        if cfg!(target_os = "macos") && editor_ctrl(key, 'a') {
            self.editor.clear_selection();
            self.editor.home_line();
            return;
        }
        if editor_ctrl(key, 'e') {
            if cfg!(target_os = "macos") {
                self.editor.clear_selection();
                self.editor.end_line();
            } else {
                self.open_file_finder();
            }
            return;
        }
        if is_editor_kill_to_eol_key(key) {
            self.kill_to_end_of_line();
            return;
        }
        if is_editor_kill_to_bol_key(key) {
            let killed = self.editor.kill_to_bol();
            if !killed.is_empty() {
                let n = killed.chars().count();
                self.status = format!("Killed {n} chars{}", self.copy_where_pasted(&killed).note());
            }
            return;
        }
        // Insert Line Below (#1571): VS Code's `Cmd+Enter` (`Ctrl+Enter` off
        // macOS), with `Cmd+O` kept as an alias. A Markdown fence under the
        // caret ran above, so here it only opens a line.
        if is_editor_open_line_below_key(key) || is_run_fence_key(key) {
            self.editor.open_line_below();
            self.status = String::from("Opened line below");
            return;
        }
        if is_editor_open_line_above_key(key) {
            self.editor.open_line_above();
            self.status = String::from("Opened line above");
            return;
        }
        // Clipboard gestures take precedence over text input. They never
        // conflict with normal typing (Ctrl/Cmd + C/X/A) so the order is
        // safe even when the user is in the middle of editing.
        if is_editor_copy_key(key) {
            self.copy_editor_selection();
            return;
        }
        if is_editor_cut_key(key) {
            self.cut_editor_selection();
            return;
        }
        if is_editor_paste_key(key) {
            let text = self.clipboard_text();
            self.paste_clipboard_into_editor(text.as_deref());
            return;
        }
        if is_editor_select_all_key(key) {
            self.editor.select_all();
            self.status = format!(
                "Selected {} chars",
                self.editor.selection_text().chars().count()
            );
            return;
        }
        if is_editor_undo_key(key) {
            self.undo_active_editor();
            return;
        }
        if is_editor_redo_key(key) {
            self.redo_active_editor();
            return;
        }
        if let Some(idx) = jump_to_tab_index(key) {
            self.select_editor_tab(idx);
            return;
        }
        if matches!(key.code, KeyCode::Esc) && self.editor.selection.is_some() {
            self.editor.clear_selection();
            return;
        }
        if matches!(key.code, KeyCode::Esc) && key.modifiers.is_empty() && self.http_run.is_some() {
            self.cancel_http_request();
            return;
        }

        // Shift+<motion> extends selection in the motion's direction.
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let is_motion = matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown
        );
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        // The command modifier: Cmd (SUPER) on macOS, Ctrl on Linux / Termux.
        let cmd = key.modifiers.contains(KeyModifiers::SUPER)
            || key.modifiers.contains(KeyModifiers::CONTROL);
        let word = is_word_modifier(key.modifiers);
        if self.handle_vertical_line_key(key) {
            return;
        }
        // Expand / Shrink Selection (#254): Shift+Alt+Right/Left, VS Code's
        // smart-select chords. This deliberately claims what used to be
        // word-wise selection extension — the same collision VS Code
        // resolves the same way. With `column_select_mode` `shift_alt` the
        // chord is Cmd/Ctrl+Shift+Alt+Right/Left instead.
        let expand_chord = match self.column_select_mode {
            crate::prefs::ColumnSelectMode::VsCode => shift && alt && !cmd,
            crate::prefs::ColumnSelectMode::ShiftAlt => shift && alt && cmd,
        };
        if expand_chord && matches!(key.code, KeyCode::Left | KeyCode::Right) {
            if key.code == KeyCode::Right {
                self.expand_selection();
            } else {
                self.shrink_selection();
            }
            return;
        }
        if is_motion && shift {
            if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
                let cmd = if key.code == KeyCode::PageUp {
                    PageCommand::PageUp
                } else {
                    PageCommand::PageDown
                };
                self.run_page_command(cmd, true);
                return;
            }
            if self.editor.selection.is_none() {
                self.editor.start_selection_at_cursor();
            }
            match key.code {
                KeyCode::Up => self.editor.arrow_up(),
                KeyCode::Down => self.editor.arrow_down(),
                KeyCode::Left if word => self.editor.move_word_left(),
                KeyCode::Right if word => self.editor.move_word_right(),
                KeyCode::Left => self.editor.move_left(),
                KeyCode::Right => self.editor.move_right(),
                KeyCode::Home if cmd => self.editor.cursor_top(),
                KeyCode::End if cmd => self.editor.cursor_bottom(),
                KeyCode::Home => self.editor.home_key(),
                KeyCode::End => self.editor.end_key(),
                _ => {}
            }
            self.editor.extend_selection_to_cursor();
            self.editor.ensure_cursor_col_visible();
            return;
        }
        if is_motion {
            // Plain motion clears any prior selection (VS Code / Sublime
            // convention: arrows without Shift collapse the selection).
            self.editor.clear_selection();
        }

        match key.code {
            KeyCode::Up => self.editor.arrow_up(),
            KeyCode::Down => self.editor.arrow_down(),
            KeyCode::Left if word => self.editor.move_word_left(),
            KeyCode::Right if word => self.editor.move_word_right(),
            KeyCode::Left => self.editor.move_left(),
            KeyCode::Right => self.editor.move_right(),
            KeyCode::PageUp => self.run_page_command(PageCommand::PageUp, false),
            KeyCode::PageDown => self.run_page_command(PageCommand::PageDown, false),
            KeyCode::Home if cmd => self.editor.cursor_top(),
            KeyCode::End if cmd => self.editor.cursor_bottom(),
            KeyCode::Home => self.editor.home_key(),
            KeyCode::End => self.editor.end_key(),
            KeyCode::Backspace => {
                if word {
                    self.editor.delete_word_left();
                } else {
                    self.editor.backspace();
                }
                self.note_incomplete_completion_edit();
            }
            KeyCode::Delete if word => self.editor.delete_word_right(),
            KeyCode::Delete => self.editor.delete_forward(),
            // Insert flips between insert and overwrite (Replace) typing.
            KeyCode::Insert if !shift && !cmd && !alt && !word => self.toggle_overwrite_mode(),
            KeyCode::Enter => self.editor.insert_newline(),
            // Tab advances a live snippet, else expands a snippet whose prefix
            // was just typed, else indents (whole block for a multi-line
            // selection, otherwise to the next tab stop).
            KeyCode::Tab => self.handle_editor_tab(),
            // Shift+Tab arrives as BackTab. Outdent the current line, or every
            // line a selection touches, mirroring VS Code's Shift+Tab.
            KeyCode::BackTab => self.editor.dedent_lines(),
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                    && !key.modifiers.contains(KeyModifiers::SUPER) =>
            {
                self.type_char_in_editor(c);
                // With an incomplete list pending but none of it on screen,
                // typing on still re-asks (#1529).
                self.note_incomplete_completion_edit();
                // The server's trigger characters, and with quick
                // suggestions a word begun, open the list (#929).
                self.note_completion_typed(c);
                // Parameter hints: `(` / `,` open or advance a call. Closing
                // (typing `)`, moving away, deleting) is handled by the tick's
                // re-query, which also covers nested calls.
                if is_signature_help_trigger(c) {
                    self.trigger_signature_help();
                }
            }
            _ => {}
        }
        // Home, End, typing, Backspace, Delete and Enter move the caret
        // sideways too; only ←/→ pulled the view along, so End on a wide
        // line or typing past the edge left the caret off-screen (#1215).
        self.editor.ensure_cursor_col_visible();
    }

    /// Run one of the scrolling / viewport commands (the palette's
    /// `page_up` family and Vim's `Ctrl+d`/`Ctrl+f`/`zz` motions). Routing
    /// every entry point through this method keeps the hard-coded keys, the
    /// command palette, `keybindings.json` and Vim mappings in lock-step.
    pub(super) fn run_page_command(&mut self, cmd: PageCommand, select: bool) {
        use crate::widgets::editor::CaretMotion;
        let key = KeyEvent::new(
            match cmd {
                PageCommand::PageUp
                | PageCommand::HalfPageUp
                | PageCommand::ScrollLineUp
                | PageCommand::RevealTop => KeyCode::PageUp,
                _ => KeyCode::PageDown,
            },
            if select {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            },
        );
        if self.focus != Pane::Editor {
            self.dispatch_panel_page(key);
            return;
        }
        // Non-text editor tabs keep their own navigation: dispatch to the
        // same handler their PageUp/PageDown key uses.
        if self.editor.commit_graph_view {
            self.handle_commit_graph_key(key);
            return;
        }
        if self.editor.markdown_preview.is_some() {
            let page = self.editor.text_rows().max(1) as i32;
            let delta = match cmd {
                PageCommand::PageUp
                | PageCommand::HalfPageUp
                | PageCommand::ScrollLineUp
                | PageCommand::RevealTop => -page,
                _ => page,
            };
            self.editor.scroll_markdown_preview(delta);
            return;
        }
        if self.editor.diff.is_some() {
            self.route_diff_key(key);
            return;
        }
        if self.editor.sheet.is_some() {
            self.handle_sheet_key(key);
            return;
        }
        if self.editor.hex.is_some() {
            self.handle_hex_key(key);
            return;
        }
        if self.editor.archive.is_some() {
            self.handle_archive_key(key);
            return;
        }
        if self.editor.pr_review.is_some() {
            self.handle_pr_review_key(key);
            return;
        }
        if self.editor.fleet.is_some() {
            self.handle_fleet_key(key);
            return;
        }
        if self.editor.sarif.is_some() {
            self.handle_sarif_key(key);
            self.refresh_sarif_preview();
            return;
        }
        if self.editor.log.is_some() && self.handle_log_key(key) {
            return;
        }
        if self.editor.image.is_some() {
            let delta = if key.code == KeyCode::PageUp { -1 } else { 1 };
            self.step_pdf_page(delta);
            return;
        }
        if !self.editor_is_text() {
            return;
        }
        let vim_modal = self.vim.enabled
            && matches!(
                self.vim.mode(),
                crate::vim::VimMode::Normal
                    | crate::vim::VimMode::Visual
                    | crate::vim::VimMode::VisualLine
                    | crate::vim::VimMode::VisualBlock
            );
        let extend = select && !self.vim.enabled;
        if self.multi_cursor_persist
            && self.editor.has_multi_cursor()
            && !vim_modal
            && matches!(cmd, PageCommand::PageUp | PageCommand::PageDown)
        {
            let motion = if cmd == PageCommand::PageUp {
                CaretMotion::PageUp
            } else {
                CaretMotion::PageDown
            };
            self.editor.multi_move(motion, extend);
            self.vim_after_view_command();
            return;
        }
        if extend && self.editor.selection.is_none() {
            self.editor.start_selection_at_cursor();
        }
        match cmd {
            PageCommand::PageUp => self.editor.page_up_one_screen(),
            PageCommand::PageDown => self.editor.page_down_one_screen(),
            PageCommand::HalfPageUp => self.editor.half_page_up(),
            PageCommand::HalfPageDown => self.editor.half_page_down(),
            PageCommand::ScrollLineUp => self.editor.scroll_up(1),
            PageCommand::ScrollLineDown => self.editor.scroll_down(1),
            PageCommand::RevealCenter => self.editor.reveal_cursor_center(),
            PageCommand::RevealTop => self.editor.reveal_cursor_top(),
            PageCommand::RevealBottom => self.editor.reveal_cursor_bottom(),
        }
        if extend {
            self.editor.extend_selection_to_cursor();
        }
        self.editor.ensure_cursor_col_visible();
        self.vim_after_view_command();
    }

    /// Split the panel-focused page keys to the same handlers the dedicated
    /// keys use, without re-entering the key router (and its user keymap).
    fn dispatch_panel_page(&mut self, key: KeyEvent) {
        match self.focus {
            Pane::Tree => match self.sidebar_view {
                SidebarView::Explorer => self.handle_tree_key(key),
                SidebarView::Search => self.handle_search_key(key),
                SidebarView::SourceControl => self.handle_source_control_key(key),
                SidebarView::Remote => self.handle_remote_key(key),
                SidebarView::RunDebug => self.handle_run_debug_key(key),
                SidebarView::Extensions => self.handle_extensions_key(key),
                SidebarView::Testing => self.handle_testing_key(key),
                SidebarView::CodeQL => self.handle_codeql_key(key),
            },
            Pane::Terminal => match self.bottom_panel_tab {
                BottomPanelTab::Problems => self.handle_problems_key(key),
                BottomPanelTab::Output => self.handle_output_key(key),
                BottomPanelTab::DebugConsole => self.handle_debug_console_key(key),
                BottomPanelTab::Ports => self.handle_ports_key(key),
                BottomPanelTab::Captures => self.handle_captures_key(key),
                BottomPanelTab::Terminal => self.handle_terminal_key(key),
            },
            _ => {}
        }
    }

    /// Restore Vim's Normal/Visual invariants after a viewport or caret move
    /// done through a shared command (`page_down`, `half_page_down`, ...).
    fn vim_after_view_command(&mut self) {
        if !self.vim.enabled {
            return;
        }
        match self.vim.mode() {
            crate::vim::VimMode::Visual
            | crate::vim::VimMode::VisualLine
            | crate::vim::VimMode::VisualBlock => {
                self.vim_clamp_normal_col();
                self.vim_sync_visual_selection();
            }
            crate::vim::VimMode::Normal => self.vim_clamp_normal_col(),
            _ => {}
        }
    }

    /// `Vim: Enter Normal Mode` (`vim_enter_normal_mode`): leave Insert /
    /// Visual / Command / Search from the command palette or a keybinding.
    pub(super) fn vim_enter_normal_mode_command(&mut self) {
        if !self.vim.enabled {
            self.status = String::from("Vim mode is off");
            return;
        }
        self.vim_clear_transient_state(true);
        self.vim.force_normal();
        self.end_vim_undo_groups();
        self.vim_clamp_normal_col();
        self.status.clear();
    }

    /// `Vim: Clear Search Highlight` (`vim_clear_search_highlight`): `:noh`.
    pub(super) fn vim_clear_search_highlight_command(&mut self) {
        self.editor.active_search_match = None;
        self.editor
            .set_search_highlight(None, crate::search::SearchOpts::default());
        self.status = String::from("Search highlight cleared");
    }

    /// Vim-style chord layer for the editor: `cmd+gg` jumps to top, `cmd+G`
    /// jumps to bottom, `cmd+yy` yanks a line. Counts go between the chord
    /// start and the completion key (`cmd+g 12 g` jumps to line 12), and
    /// Enter completes a `cmd+g` holding one, so VS Code's Go to Line
    /// (`ctrl+g 12 Enter`) lands there too (#902). There is no `cmd+dd`:
    /// `cmd+d` is Add Selection to Next Match, and Delete Line moved to
    /// `cmd+shift+k`.
    /// Returns true when the key was consumed; false means the caller
    /// should continue with normal editor handling.
    pub(super) fn handle_editor_vim_chord(&mut self, key: KeyEvent) -> bool {
        if is_vim_goto_bottom(key) {
            let count = self.editor_vim_chord.count;
            self.editor_vim_chord.reset();
            if count > 0 {
                self.editor.goto_line(count);
                self.status = format!("Line {count}");
            } else {
                self.editor.goto_bottom();
                self.status = String::from("Bottom of file");
            }
            return true;
        }

        let count_pending = self.editor_vim_chord.count > 0;
        let op_pending = self.editor_vim_chord.op != VimOp::None;

        if (op_pending || count_pending)
            && let Some(d) = chord_digit_value(key)
        {
            self.editor_vim_chord.count = self
                .editor_vim_chord
                .count
                .saturating_mul(10)
                .saturating_add(d);
            let op = match self.editor_vim_chord.op {
                VimOp::G => 'g',
                VimOp::Y => 'y',
                VimOp::None => ' ',
            };
            self.status = chord_status_text(op, self.editor_vim_chord.count);
            return true;
        }

        if !op_pending {
            if is_vim_chord_g(key) {
                self.editor_vim_chord.op = VimOp::G;
                self.status = chord_status_text('g', self.editor_vim_chord.count);
                return true;
            }
            if is_vim_chord_y(key) {
                self.editor_vim_chord.op = VimOp::Y;
                self.status = chord_status_text('y', self.editor_vim_chord.count);
                return true;
            }
            if !count_pending {
                if let Some(d) = cmd_only_digit_value(key) {
                    self.editor_vim_chord.count = d;
                    self.status = chord_status_text(' ', self.editor_vim_chord.count);
                    return true;
                }
                return false;
            }
            return self.cancel_editor_vim_chord(key);
        }

        let completes = match self.editor_vim_chord.op {
            VimOp::G => {
                is_plain_letter(key, 'g')
                    || is_vim_chord_g(key)
                    || (count_pending && key.code == KeyCode::Enter && key.modifiers.is_empty())
            }
            VimOp::Y => is_plain_letter(key, 'y') || is_vim_chord_y(key),
            VimOp::None => false,
        };

        if completes {
            let count = self.editor_vim_chord.count;
            match self.editor_vim_chord.op {
                VimOp::G => {
                    if count > 0 {
                        self.editor.goto_line(count);
                        self.status = format!("Line {count}");
                    } else {
                        self.editor.goto_top();
                        self.status = String::from("Top of file");
                    }
                }
                VimOp::Y => {
                    let n = count.max(1);
                    let yanked = self.editor.yank_lines(n);
                    let lines = if n == 1 { "line" } else { "lines" };
                    self.status = if yanked.is_empty() {
                        format!("Yanked {n} {lines}")
                    } else {
                        let landing = self.copy_where_pasted(&yanked);
                        format!("Yanked {n} {lines}{}", landing.note())
                    };
                }
                VimOp::None => {}
            }
            self.editor_vim_chord.reset();
            return true;
        }

        self.cancel_editor_vim_chord(key)
    }

    /// Drop the pending chord on a key that completes none, returning whether
    /// that key is consumed. It keeps its normal meaning only when nothing but
    /// the leader was typed: after a count the digits were swallowed, so the
    /// last key alone would edit the buffer with a fragment of what was typed
    /// (`cmd+g 25 Tab` indenting the line). Esc only ever cancels (#902).
    pub(super) fn cancel_editor_vim_chord(&mut self, key: KeyEvent) -> bool {
        let consumed = self.editor_vim_chord.count > 0 || key.code == KeyCode::Esc;
        self.editor_vim_chord.reset();
        self.status = String::from("Chord cancelled");
        consumed
    }

    /// End the vim change's undo group (#934): on the active editor, which
    /// also starts the next edit's own step, and on whichever other tab or
    /// editor group the change was entered on.
    pub(super) fn end_vim_undo_groups(&mut self) {
        self.editor.end_undo_group();
        for group in self.editor_layout.all_groups_mut(&mut self.editor) {
            group.end_open_undo_groups();
        }
    }

    /// Close any open vim undo group while keeping the active editor's carried
    /// vertical column when no group was open (for vertical Vim motions).
    fn end_vim_undo_groups_keeping_goal(&mut self) {
        self.editor.end_undo_group_keeping_goal();
        for group in self.editor_layout.all_groups_mut(&mut self.editor) {
            group.end_open_undo_groups();
        }
    }

    /// Apply one resolved vim intent to the editor. The vim state machine has
    /// already advanced its own mode; this only mutates the buffer/cursor.
    pub(super) fn apply_vim_action(&mut self, action: crate::vim::VimAction) {
        use crate::vim::{Motion, Op, VimAction};
        if self.editor.read_only && vim_action_is_edit(&action) {
            self.vim_refuse_read_only_edit();
            return;
        }
        // A `"{reg}` wrapper does not change which inner action drives the
        // undo group or the `.` recording.
        let inner = vim_inner_action(&action);
        // A change runs from the command that enters Insert to the next vim
        // command, the `Esc` that leaves it: the operator's delete, the line
        // `o` opens and the typed text undo as one step, as in Vim (#934).
        // A `Ctrl+o` one-shot command runs inside the open Insert group.
        if matches!(inner, VimAction::OneShot(_) | VimAction::RepeatInsert { .. }) {
            // Keep the enclosing Insert undo group open so `Ctrl+o` one-shots
            // and `{count}i`/`{count}o` repetitions undo as one step.
        } else if matches!(inner, VimAction::Move(Motion::Up | Motion::Down, _)) {
            self.end_vim_undo_groups_keeping_goal();
        } else {
            self.end_vim_undo_groups();
        }
        if matches!(
            inner,
            VimAction::Insert(_)
                | VimAction::InsertCounted(..)
                | VimAction::EnterReplace
                | VimAction::ResumeInsert
                | VimAction::Operate { op: Op::Change, .. }
                | VimAction::VisualOperate(Op::Change)
                | VimAction::VisualInsert { .. }
                | VimAction::Search {
                    op: Some(Op::Change),
                    ..
                }
                | VimAction::SearchWord {
                    op: Some(Op::Change),
                    ..
                }
        ) {
            self.editor.begin_undo_group();
        }
        let before_seq = self.editor.edit_seq;
        let recorded = action.clone();
        let started_session = self.note_vim_action_start(&recorded);
        self.apply_vim_action_body(action);
        self.note_vim_action_end(&recorded);
        // If a change operator failed to match (e.g. `ci(` with no parens or
        // `cfz` with no `z`), we never entered Insert mode: discard the
        // session and close its undo group so `.` recording is not wedged.
        if started_session
            && !matches!(
                self.vim.mode(),
                crate::vim::VimMode::Insert | crate::vim::VimMode::Replace
            )
        {
            self.vim_insert_session = None;
            self.end_vim_undo_groups();
        }
        if self.editor.edit_seq != before_seq {
            self.note_vim_change_committed(&recorded);
        }
    }

    /// 只读视图拒绝一次修改动作：回到 Normal、清掉残留的 Visual/Replace
    /// 临态，并在状态栏说明原因。
    fn vim_refuse_read_only_edit(&mut self) {
        self.vim.force_normal();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.vim_block_anchor = None;
        self.vim_block_head = None;
        self.vim_block_insert = false;
        self.vim_block_editor = None;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.editor.clear_selection();
        self.editor.collapse_carets();
        self.end_vim_undo_groups();
        self.status = String::from("Assembly view is read-only");
    }

    /// The action side of [`Self::apply_vim_action`], without the undo-group
    /// prelude or `.` recording; `.` replay drives this directly inside one
    /// undo group.
    fn apply_vim_action_body(&mut self, action: crate::vim::VimAction) {
        use crate::vim::{Target, VimAction};
        match action {
            VimAction::Register { reg, action } => {
                let previous = self.vim_current_register.replace(reg);
                self.apply_vim_action_body(*action);
                self.vim_current_register = previous;
            }
            VimAction::Move(motion, count) => {
                self.vim_apply_motion(motion, count);
                self.vim_sync_visual_selection();
            }
            VimAction::Operate { op, target, count } => match target {
                Target::Lines => self.vim_operate_lines(op, self.editor.cursor_row, count),
                Target::Object(obj) => self.vim_operate_textobject(op, obj, count),
                Target::Motion(m) => self.vim_operate_motion(op, m, count),
            },
            VimAction::CaseOperate {
                kind,
                target,
                count,
            } => self.vim_operate_case(kind, target, count),
            VimAction::CommentOperate { target, count } => {
                self.vim_operate_comment(target, count);
            }
            VimAction::IndentOperate {
                dedent,
                target,
                count,
            } => self.vim_operate_indent(dedent, target, count),
            VimAction::VisualIndent { dedent, count } => self.vim_visual_indent(dedent, count),
            VimAction::VisualCase(kind) => self.vim_visual_case(kind),
            VimAction::VisualComment => self.vim_visual_comment(),
            VimAction::VisualTextObject { obj, count } => self.vim_visual_textobject(obj, count),
            VimAction::VisualSwapEnds => self.vim_visual_swap_ends(),
            VimAction::VisualPaste(at) => self.vim_visual_paste(at),
            VimAction::VisualInsert { at_end } => self.vim_visual_insert(at_end),
            VimAction::VisualReplaceChar(ch) => self.vim_visual_replace_char(ch),
            VimAction::DeleteChar(count) => self.vim_delete_chars(count),
            VimAction::ReplaceChar(ch, count) => self.vim_replace_char(ch, count),
            VimAction::ToggleCase(count) => self.vim_toggle_case(count),
            VimAction::JoinLines { count, with_space } => self.vim_join_lines(count, with_space),
            VimAction::Insert(at) => self.vim_enter_insert(at),
            VimAction::InsertCounted(at, count) => self.vim_enter_insert_counted(at, count),
            VimAction::InsertLiteral(c) => self.vim_insert_literal(c),
            VimAction::InsertBackspace => self.editor.backspace(),
            VimAction::InsertDeleteWordLeft => self.editor.delete_word_left(),
            VimAction::InsertDeleteToLineStart => self.editor.delete_to_line_start(),
            VimAction::InsertRegister(reg) => self.vim_insert_register(reg),
            VimAction::OneShot(actions) => self.vim_one_shot(actions),
            VimAction::SetMark(mark) => self.vim_set_mark(mark),
            VimAction::JumpMark { mark, linewise } => self.vim_jump_mark(mark, linewise),
            VimAction::EnterReplace => self.vim_enter_replace(),
            VimAction::ExitReplace => {
                self.vim_last_insert_pos = Some((self.editor.cursor_row, self.editor.cursor_col));
                self.vim_last_change_pos = self.vim_last_insert_pos;
                self.vim_exit_replace();
            }
            VimAction::RepeatInsert {
                keys,
                times,
                newline,
                above,
            } => self.vim_repeat_insert(&keys, times, newline, above),
            VimAction::Paste(at, count) => self.vim_paste(at, count),
            VimAction::PasteCursorAfter(at, count) => self.vim_paste_inner(at, count, true),
            VimAction::ReselectVisual {
                anchor,
                cursor,
                line,
                block,
            } => self.vim_reselect_visual(anchor, cursor, line, block),
            VimAction::ResumeInsert => self.vim_resume_insert(),
            VimAction::ShowHover => self.show_hover_at_caret(),
            VimAction::CompleteCmdline => self.vim_complete_cmdline(),
            VimAction::Repeat(count) => self.vim_repeat_last_change(count),
            VimAction::Undo => self.vim_undo_count(1),
            VimAction::Redo => self.vim_redo_count(1),
            VimAction::UndoCount(n) => self.vim_undo_count(n),
            VimAction::RedoCount(n) => self.vim_redo_count(n),
            VimAction::BumpNumber(delta) => {
                if self.editor.bump_number(delta) {
                    self.status = format!("{delta:+}");
                } else {
                    self.status = String::from("No number under cursor");
                }
            }
            VimAction::EnterVisual { line } => {
                self.editor.break_undo_coalescing();
                if self.vim_block_anchor.is_some() {
                    self.editor.collapse_carets();
                    self.vim_block_anchor = None;
                    self.vim_block_head = None;
                    self.vim_block_editor = None;
                }
                self.vim_visual_line = line;
                self.vim_visual_block =
                    !line && self.vim.mode() == crate::vim::VimMode::VisualBlock;
                // Keep the existing anchor when switching between charwise,
                // linewise, and block Visual modes (`v` <-> `V` <-> `Ctrl+v`).
                if self.vim.visual_anchor().is_none() {
                    self.vim
                        .set_visual_anchor(self.editor.cursor_row, self.editor.cursor_col);
                }
                self.vim_sync_visual_selection();
                self.status = String::from(if self.vim_visual_block {
                    "-- VISUAL BLOCK --"
                } else if line {
                    "-- VISUAL LINE --"
                } else {
                    "-- VISUAL --"
                });
            }
            VimAction::ExitVisual => {
                self.editor.clear_selection();
                self.editor.collapse_carets();
                self.vim_visual_line = false;
                self.vim_visual_block = false;
                self.vim_block_anchor = None;
                self.vim_block_head = None;
                self.vim_block_editor = None;
                self.status.clear();
            }
            VimAction::VisualOperate(op) => self.vim_visual_operate(op),
            VimAction::ExitInsert => {
                if self.vim_block_insert {
                    self.vim_block_insert = false;
                    self.vim_block_editor = None;
                    self.editor.collapse_carets();
                    self.editor.clear_selection();
                }
                self.vim_last_insert_pos = Some((self.editor.cursor_row, self.editor.cursor_col));
                self.vim_last_change_pos = self.vim_last_insert_pos;
                if self.editor.cursor_col > 0 {
                    self.editor.cursor_col = self
                        .editor
                        .prev_grapheme_col_at(self.editor.cursor_row, self.editor.cursor_col);
                }
                self.vim_clamp_normal_col();
                self.status.clear();
            }
            VimAction::RunEx(cmd) => self.vim_run_ex(&cmd),
            VimAction::Search {
                dir,
                pattern,
                count,
                op,
            } => self.vim_search(dir, &pattern, count, op),
            VimAction::SearchWord {
                dir,
                whole,
                count,
                op,
            } => self.vim_search_word(dir, whole, count, op),
            VimAction::Page(motion) => self.vim_page(motion),
            VimAction::ClearSearchHighlight => self.vim_clear_search_highlight_command(),
            VimAction::ShowInfo => self.vim_show_info(),
            VimAction::GoToDefinition => self.request_definition_at_cursor(),
            VimAction::GoToReferences => self.request_references_at_cursor(),
            VimAction::OpenLink => self.vim_open_link(),
            VimAction::OpenFileUnderCursor { force } => {
                self.vim_open_file_under_cursor(force);
            }
            VimAction::NextTab => self.vim_next_tab(),
            VimAction::PrevTab => self.vim_prev_tab(),
            VimAction::GotoTab(n) => self.vim_goto_tab(n),
            VimAction::NavBack => self.nav_back(),
            VimAction::NavForward => self.nav_forward(),
            VimAction::SaveAndClose => {
                if self.editor.read_only {
                    self.vim_refuse_read_only_edit();
                } else {
                    self.save();
                    self.request_close_tab(self.editor.active_index());
                }
            }
            VimAction::DiscardAndClose => {
                self.close_tab_now(self.editor.active_index());
            }
            VimAction::FocusGroupLeft => {
                self.vim_focus_group_dir(crate::app::editor_layout::Dir::Left);
            }
            VimAction::FocusGroupRight => {
                self.vim_focus_group_dir(crate::app::editor_layout::Dir::Right);
            }
            VimAction::FocusGroupUp => {
                self.vim_focus_group_dir(crate::app::editor_layout::Dir::Up);
            }
            VimAction::FocusGroupDown => {
                self.vim_focus_group_dir(crate::app::editor_layout::Dir::Down);
            }
            VimAction::FocusNextGroup => self.vim_cycle_group(true),
            VimAction::FocusPrevGroup => self.vim_cycle_group(false),
            VimAction::CloseOtherGroups => self.vim_close_other_groups(false),
            VimAction::SplitEditor => {
                self.split_editor_dir(crate::app::editor_layout::SplitDir::Vertical, true);
            }
            VimAction::VsplitEditor => self.split_editor(),
            VimAction::CloseCurrentTab => {
                self.request_close_tab(self.editor.active_index());
            }
            VimAction::AlternateFile => self.vim_alternate_file(),
            VimAction::NextDiagnostic => self.go_to_problem(true, false),
            VimAction::PrevDiagnostic => self.go_to_problem(false, false),
            VimAction::NextChange => self.jump_editor_change(true),
            VimAction::PrevChange => self.jump_editor_change(false),
            VimAction::Fold(action) => self.vim_fold(action),
            VimAction::ClearPending => {
                self.editor.clear_selection();
                self.editor.collapse_carets();
                self.vim_visual_line = false;
                self.vim_visual_block = false;
                self.vim_block_anchor = None;
                self.vim_block_head = None;
                self.vim_block_editor = None;
            }
            // `q{a-z}` starts, a bare `q` stops. The vim machine reports the
            // gesture; the recording itself lives on App so a macro recorded
            // in vim mode replays from the palette and vice versa (#255).
            // Recording control is inert during replay. `macro_replaying`
            // gates capture, not dispatch, so without this a replayed `q`
            // would reach here and leave the user silently recording after
            // the replay returned — the class of command the issue's
            // exclusion list exists for.
            VimAction::MacroRecord(_) | VimAction::MacroReplay(..) if self.macro_replaying => {}
            VimAction::MacroRecord(register) => match register {
                // A register letter STARTS; a bare `q` stops. The app owns
                // the recording state, so vim never has to track it.
                Some(r) if self.macro_recording.is_none() => self.start_macro_recording(Some(r)),
                _ => self.stop_macro_recording(),
            },
            VimAction::MacroReplay(register, count) => match register {
                Some(r) => self.replay_macro_register(r, count),
                None => self.replay_last_macro(count),
            },
        }
    }

    /// Start `.` recording for an action: Insert/Replace entry actions open a
    /// session whose keys are collected until the matching exit action.
    /// Returns true when a new Insert/Replace session was opened.
    fn note_vim_action_start(&mut self, action: &crate::vim::VimAction) -> bool {
        use crate::vim::{Op, VimAction};
        if self.vim_replaying_change {
            return false;
        }
        // Keep the original (possibly `Register`-wrapped) action in the
        // session so `.` replays the register choice too.
        let enter_action = action.clone();
        let session = match vim_inner_action(action) {
            VimAction::Insert(at) => Some(VimInsertChange {
                enter: vec![enter_action],
                keys: Vec::new(),
                replace: false,
                repeat: vim_repeat_insert_kind(*at),
                count: 1,
            }),
            VimAction::InsertCounted(at, n) => Some(VimInsertChange {
                enter: vec![enter_action],
                keys: Vec::new(),
                replace: false,
                repeat: vim_repeat_insert_kind(*at),
                count: (*n).max(1),
            }),
            VimAction::Operate {
                op: Op::Change,
                count,
                ..
            }
            | VimAction::Search {
                op: Some(Op::Change),
                count,
                ..
            }
            | VimAction::SearchWord {
                op: Some(Op::Change),
                count,
                ..
            } => Some(VimInsertChange {
                enter: vec![enter_action],
                keys: Vec::new(),
                replace: false,
                repeat: VimRepeatInsert::Once,
                count: (*count).max(1),
            }),
            VimAction::ResumeInsert => Some(VimInsertChange {
                enter: vec![VimAction::Insert(crate::vim::InsertAt::Cursor)],
                keys: Vec::new(),
                replace: false,
                repeat: VimRepeatInsert::Keys,
                count: 1,
            }),
            VimAction::EnterReplace => Some(VimInsertChange {
                enter: vec![enter_action],
                keys: Vec::new(),
                replace: true,
                repeat: VimRepeatInsert::Keys,
                count: 1,
            }),
            _ => None,
        };
        if let Some(session) = session {
            self.vim_insert_session = Some(session);
            return true;
        }
        false
    }

    /// Close an Insert/Replace session on its exit action and promote it to
    /// the last change when anything was really edited (or a line opened).
    fn note_vim_action_end(&mut self, action: &crate::vim::VimAction) {
        use crate::vim::VimAction;
        if self.vim_replaying_change {
            return;
        }
        match vim_inner_action(action) {
            VimAction::ExitInsert => {
                if let Some(session) = self.vim_insert_session.take()
                    && !session.replace
                    && vim_insert_change_promotes(&session)
                {
                    self.vim_last_change = Some(RecordedVimChange::Insert(session));
                }
            }
            VimAction::ExitReplace => {
                if let Some(session) = self.vim_insert_session.take()
                    && session.replace
                    && !session.keys.is_empty()
                {
                    self.vim_last_change = Some(RecordedVimChange::Insert(session));
                }
            }
            VimAction::InsertLiteral(c) => self.record_vim_insert_literal(*c),
            _ => {}
        }
    }

    /// A single-step change is remembered only when it truly edited the
    /// buffer (a failed `dfz` or an empty yank leaves `.` alone).
    fn note_vim_change_committed(&mut self, action: &crate::vim::VimAction) {
        use crate::vim::VimAction;
        if self.vim_replaying_change || self.vim_insert_session.is_some() {
            return;
        }
        let inner = vim_inner_action(action);
        let is_change = matches!(
            inner,
            VimAction::DeleteChar(_)
                | VimAction::ReplaceChar(..)
                | VimAction::ToggleCase(_)
                | VimAction::JoinLines { .. }
                | VimAction::Paste(..)
                | VimAction::PasteCursorAfter(..)
                | VimAction::BumpNumber(_)
                | VimAction::Operate {
                    op: crate::vim::Op::Delete,
                    ..
                }
                | VimAction::Search {
                    op: Some(crate::vim::Op::Delete),
                    ..
                }
                | VimAction::SearchWord {
                    op: Some(crate::vim::Op::Delete),
                    ..
                }
                | VimAction::CaseOperate { .. }
                | VimAction::CommentOperate { .. }
                | VimAction::IndentOperate { .. }
        );
        if is_change {
            self.vim_last_change = Some(RecordedVimChange::Action(action.clone()));
            self.vim_last_change_pos = Some((self.editor.cursor_row, self.editor.cursor_col));
        }
    }

    /// Append one Insert/Replace keystroke to the active `.` recording.
    fn record_vim_insert_key(&mut self, key: KeyEvent) {
        if self.vim_replaying_change || self.vim.is_pending_insert_register() {
            return;
        }
        let Some(session) = self.vim_insert_session.as_mut() else {
            return;
        };
        if !matches!(
            self.vim.mode(),
            crate::vim::VimMode::Insert | crate::vim::VimMode::Replace
        ) {
            return;
        }
        // The Insert-mode editing chords (`Ctrl+h`/`w`/`u`) are consumed by
        // the Vim machine, so replay them from the session as chords too.
        let editing_ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('h' | 'w' | 'u'));
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            && !editing_ctrl
        {
            return;
        }
        if key.modifiers.contains(KeyModifiers::SHIFT) && !matches!(key.code, KeyCode::Char(_)) {
            return;
        }
        if !matches!(
            key.code,
            KeyCode::Char(_)
                | KeyCode::Backspace
                | KeyCode::Delete
                | KeyCode::Enter
                | KeyCode::Tab
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Home
                | KeyCode::End
        ) {
            return;
        }
        session.keys.push(VimInsertKey {
            key,
            literal: false,
        });
    }

    /// `Ctrl+v{char}` in Insert/Replace mode: the literal character usually
    /// arrived as an ordinary key and is already recorded; mark that record as
    /// literal (or append it when it was filtered out, e.g. a control
    /// character). `.` replay must write it without Insert expansion.
    fn record_vim_insert_literal(&mut self, c: char) {
        if self.vim_replaying_change {
            return;
        }
        let Some(session) = self.vim_insert_session.as_mut() else {
            return;
        };
        let key = if c == '\n' {
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
        } else if c == '\t' {
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)
        } else {
            KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
        };
        match session.keys.last_mut() {
            Some(last) if last.key == key => last.literal = true,
            _ => session.keys.push(VimInsertKey { key, literal: true }),
        }
    }

    /// `.` — replay the last completed change at the cursor, wrapped in one
    /// undo group (and never overwriting the recorded change itself).
    fn vim_repeat_last_change(&mut self, new_count: Option<usize>) {
        use crate::vim::VimAction;
        let Some(recorded) = self.vim_last_change.clone() else {
            self.status = String::from("No change to repeat");
            return;
        };
        self.vim_replaying_change = true;
        self.end_vim_undo_groups();
        self.editor.begin_undo_group();
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        match recorded {
            RecordedVimChange::Action(action) => {
                let action = new_count
                    .and_then(|n| vim_action_with_count(&action, n))
                    .unwrap_or(action);
                self.apply_vim_action_body(action);
            }
            RecordedVimChange::Insert(session) => {
                let count = new_count.unwrap_or(session.count).max(1);
                let is_change_op = session.enter.iter().any(|a| {
                    matches!(
                        vim_inner_action(a),
                        VimAction::Operate {
                            op: crate::vim::Op::Change,
                            ..
                        } | VimAction::Search {
                            op: Some(crate::vim::Op::Change),
                            ..
                        } | VimAction::SearchWord {
                            op: Some(crate::vim::Op::Change),
                            ..
                        }
                    )
                });
                self.vim.force_normal();
                for entry in &session.enter {
                    let entry = match new_count {
                        Some(n) => vim_action_with_count(entry, n).unwrap_or_else(|| entry.clone()),
                        None => entry.clone(),
                    };
                    self.apply_vim_action_body(entry);
                }
                // If a change operator (`ci(`, `cfz`, ...) failed to match at
                // the new cursor position, it never entered Insert mode: abort
                // replay so typed keys are not injected into the buffer.
                if is_change_op
                    && !matches!(
                        self.vim.mode(),
                        crate::vim::VimMode::Insert | crate::vim::VimMode::Replace
                    )
                {
                    self.vim.force_normal();
                    self.editor.overwrite = false;
                    self.overwrite_mode = false;
                    self.editor.clear_selection();
                    self.status.clear();
                } else {
                    self.editor.overwrite = session.replace;
                    let times = if session.repeat == VimRepeatInsert::Once {
                        1
                    } else {
                        count
                    };
                    for i in 0..times {
                        if session.repeat == VimRepeatInsert::Lines && i > 0 {
                            let row = self.editor.cursor_row;
                            self.editor.cursor_col = self.vim_line_len(row);
                            self.editor.open_line_below();
                        }
                        for key in &session.keys {
                            self.vim_replay_editor_key(key.key, session.replace, key.literal);
                        }
                    }
                    if session.replace {
                        self.apply_vim_action_body(VimAction::ExitReplace);
                    } else {
                        self.apply_vim_action_body(VimAction::ExitInsert);
                    }
                    self.vim.force_normal();
                    self.editor.overwrite = false;
                    self.overwrite_mode = false;
                    self.editor.clear_selection();
                    self.status.clear();
                }
            }
        }
        self.vim_replaying_change = false;
        self.end_vim_undo_groups();
        self.vim_clamp_normal_col();
        self.editor.ensure_cursor_col_visible();
    }

    pub(super) fn vim_line_len(&self, row: usize) -> usize {
        self.editor
            .lines
            .get(row)
            .map(|l| l.chars().count())
            .unwrap_or(0)
    }

    /// Maximum column the cursor may occupy in Normal/Visual mode on `row`:
    /// the start of the last extended grapheme cluster, or `0` on an empty
    /// line (#1041).
    pub(super) fn vim_max_normal_col(&self, row: usize) -> usize {
        self.editor.last_grapheme_col(row)
    }

    /// Clamp the cursor column to the Normal/Visual-mode end of line while
    /// preserving any carried vertical goal (`curswant`) (#1041).
    pub(super) fn vim_clamp_normal_col(&mut self) {
        let max_col = self.vim_max_normal_col(self.editor.cursor_row);
        self.editor.clamp_cursor_col_keeping_goal(max_col);
    }

    pub(super) fn vim_first_non_blank(&self, row: usize) -> usize {
        self.editor
            .lines
            .get(row)
            .map(|l| l.chars().take_while(|c| c.is_whitespace()).count())
            .unwrap_or(0)
    }

    pub(super) fn vim_apply_motion(&mut self, motion: crate::vim::Motion, count: usize) {
        self.vim_apply_motion_inner(motion, count, false);
    }

    fn vim_apply_motion_inner(
        &mut self,
        motion: crate::vim::Motion,
        count: usize,
        for_operator: bool,
    ) {
        use crate::vim::Motion;
        let n = count.max(1);
        // Visual Block keeps a virtual column: a short row must not shrink
        // the block, and the head column may sit past a row's last character.
        let block_visual = self.vim_visual_block
            && self.vim.mode() == crate::vim::VimMode::VisualBlock
            && !for_operator;
        if block_visual && let Some((_, col)) = self.vim_block_head {
            self.editor.cursor_col = col;
        }
        let is_jump_motion = !for_operator
            && matches!(
                motion,
                Motion::FileStart
                    | Motion::FileEnd
                    | Motion::GotoLine(_)
                    | Motion::BufferPercent(_)
                    | Motion::MatchingBracket
                    | Motion::ParagraphForward
                    | Motion::ParagraphBackward
                    | Motion::SentenceForward
                    | Motion::SentenceBackward
                    | Motion::ViewportTop
                    | Motion::ViewportMiddle
                    | Motion::ViewportBottom
                    | Motion::SectionForward
                    | Motion::SectionBackward
                    | Motion::UnmatchedParenForward
                    | Motion::UnmatchedParenBackward
                    | Motion::UnmatchedBraceForward
                    | Motion::UnmatchedBraceBackward
            );
        let jump_origin = is_jump_motion
            .then(|| ((self.editor.cursor_row, self.editor.cursor_col), self.current_nav_loc()));
        match motion {
            Motion::Left => {
                let row = self.editor.cursor_row;
                self.editor.cursor_col =
                    self.editor
                        .prev_grapheme_col_n_at(row, self.editor.cursor_col, n);
            }
            Motion::Right => {
                // In Normal/Visual mode `l` stops on the last grapheme
                // cluster, never past it (#1041). Under an operator (`dl`,
                // `d50l`), the exclusive range must reach `len` so the last
                // grapheme can be deleted. Visual Block may move onto the
                // column just past the end of a short line.
                let row = self.editor.cursor_row;
                let len = self.vim_line_len(row);
                if block_visual {
                    self.editor.cursor_col = self.editor.cursor_col.min(len);
                }
                let limit = if for_operator || block_visual {
                    len
                } else {
                    self.vim_max_normal_col(row)
                };
                (self.editor.cursor_col, _) =
                    self.editor
                        .next_grapheme_col_n_at(row, self.editor.cursor_col, n, limit);
            }
            Motion::Up => {
                let virtual_col = self.editor.cursor_col;
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_up();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
                if block_visual {
                    self.editor.cursor_col = virtual_col;
                }
            }
            Motion::Down => {
                let virtual_col = self.editor.cursor_col;
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_down();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
                if block_visual {
                    self.editor.cursor_col = virtual_col;
                }
            }
            Motion::WordForward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_forward();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordBackward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_backward();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordEnd => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_end();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordForwardBig => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_forward_big();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordBackwardBig => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_backward_big();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordEndBig => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_end_big();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordEndBackward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_end_backward(false);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::WordEndBackwardBig => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_word_end_backward(true);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::ParagraphForward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_paragraph(true);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::ParagraphBackward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_paragraph(false);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::SentenceForward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_sentence(true);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::SentenceBackward => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.vim_sentence(false);
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::LineStart => self.editor.cursor_col = 0,
            Motion::FirstNonBlank => {
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::LineEnd => {
                // A count reaches that many lines down, stopping at the last
                // one rather than spinning on it for the rest of the count.
                for _ in 1..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_down();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
                self.editor.cursor_col = self.vim_max_normal_col(self.editor.cursor_row);
                // `$` sets a sticky end-of-line column (`curswant = MAX`) so
                // subsequent `j`/`k` motions land on each line's last
                // character (#1041).
                if !for_operator {
                    self.editor.set_vertical_goal(usize::MAX);
                }
            }
            Motion::FileStart => {
                self.editor.goto_top();
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::FileEnd => {
                self.editor.goto_bottom();
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::GotoLine(line) => {
                self.editor.goto_line(line);
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::Find(kind, ch) => {
                self.vim_last_find = Some((kind, ch));
                self.vim_find_char(kind, ch, n);
            }
            Motion::RepeatFind => {
                if let Some((kind, ch)) = self.vim_last_find {
                    self.vim_find_char(kind, ch, n);
                }
            }
            Motion::RepeatFindRev => {
                if let Some((kind, ch)) = self.vim_last_find {
                    self.vim_find_char(reverse_find(kind), ch, n);
                }
            }
            Motion::DownFirstNonBlank => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_down();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                    self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
                }
            }
            Motion::UpFirstNonBlank => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_up();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                    self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
                }
            }
            Motion::ViewportTop | Motion::ViewportMiddle | Motion::ViewportBottom => {
                let total = self.editor.lines.len();
                if total == 0 {
                    return;
                }
                let last = total - 1;
                let top = self.editor.scroll.min(last);
                let page = self.editor.page_size().max(1);
                let bottom = (top + page.saturating_sub(1)).min(last);
                let target = match motion {
                    Motion::ViewportTop => (top + n - 1).min(bottom),
                    Motion::ViewportBottom => bottom.saturating_sub(n - 1).max(top),
                    Motion::ViewportMiddle => (top + bottom) / 2,
                    _ => unreachable!(),
                };
                self.editor.cursor_row = target;
                self.editor.cursor_col = self.vim_first_non_blank(target);
            }
            Motion::LineUnderline => {
                for _ in 1..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.move_logical_down();
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::LastNonBlank => {
                let row = self.editor.cursor_row;
                if let Some(line) = self.editor.lines.get(row) {
                    let chars: Vec<char> = line.chars().collect();
                    let mut col = chars.len();
                    while col > 0 && chars[col - 1].is_whitespace() {
                        col -= 1;
                    }
                    self.editor.cursor_col =
                        col.saturating_sub(1).min(self.vim_max_normal_col(row));
                }
            }
            Motion::MatchingBracket => {
                self.editor.jump_to_matching_bracket();
            }
            Motion::BufferPercent(pct) => {
                let total = self.editor.lines.len().max(1);
                let line = ((total * pct).div_ceil(100)).clamp(1, total);
                self.editor.goto_line(line);
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            Motion::GotoColumn(col) => {
                let row = self.editor.cursor_row;
                let limit = if for_operator {
                    self.vim_line_len(row)
                } else {
                    self.vim_max_normal_col(row)
                };
                self.editor.cursor_col = col.saturating_sub(1).min(limit);
            }
            Motion::VisualDown => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    if self.editor.wrap_enabled() {
                        self.editor.move_down();
                    } else {
                        self.editor.move_logical_down();
                    }
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::VisualUp => {
                for _ in 0..n {
                    let before = (self.editor.cursor_row, self.editor.cursor_col);
                    if self.editor.wrap_enabled() {
                        self.editor.move_up();
                    } else {
                        self.editor.move_logical_up();
                    }
                    if (self.editor.cursor_row, self.editor.cursor_col) == before {
                        break;
                    }
                }
            }
            Motion::SectionForward => {
                for _ in 0..n {
                    if !self.vim_section_jump(true) {
                        break;
                    }
                }
            }
            Motion::SectionBackward => {
                for _ in 0..n {
                    if !self.vim_section_jump(false) {
                        break;
                    }
                }
            }
            Motion::UnmatchedParenForward => {
                for _ in 0..n {
                    if !self.vim_unmatched_delimiter_jump('(', ')', true) {
                        break;
                    }
                }
            }
            Motion::UnmatchedParenBackward => {
                for _ in 0..n {
                    if !self.vim_unmatched_delimiter_jump('(', ')', false) {
                        break;
                    }
                }
            }
            Motion::UnmatchedBraceForward => {
                for _ in 0..n {
                    if !self.vim_unmatched_delimiter_jump('{', '}', true) {
                        break;
                    }
                }
            }
            Motion::UnmatchedBraceBackward => {
                for _ in 0..n {
                    if !self.vim_unmatched_delimiter_jump('{', '}', false) {
                        break;
                    }
                }
            }
        }
        if !for_operator && !block_visual {
            self.vim_clamp_normal_col();
        }
        if let Some((from_pos, from_loc)) = jump_origin
            && (self.editor.cursor_row, self.editor.cursor_col) != from_pos
        {
            if let Some(loc) = from_loc {
                self.nav.record(loc);
            }
            self.vim_last_jump = Some(from_pos);
        }
        self.editor.ensure_cursor_col_visible();
    }

    /// `f`/`t`/`F`/`T`: move within the current line, returning whether the
    /// cursor actually moved. A forward `t`/backward `T` whose target is
    /// immediately adjacent skips it and finds the next occurrence, so a
    /// repeated `;` keeps moving instead of sticking.
    pub(super) fn vim_find_char(
        &mut self,
        kind: crate::vim::FindKind,
        ch: char,
        count: usize,
    ) -> bool {
        use crate::vim::FindKind;
        let row = self.editor.cursor_row;
        let Some(line) = self.editor.lines.get(row) else {
            return false;
        };
        let chars: Vec<char> = line.chars().collect();
        let start_col = self.editor.cursor_col;
        let mut col = start_col;
        for _ in 0..count.max(1) {
            match kind {
                FindKind::CharForward => match (col + 1..chars.len()).find(|&i| chars[i] == ch) {
                    Some(idx) => col = idx,
                    None => return false,
                },
                FindKind::TillForward => {
                    let mut from = col + 1;
                    let mut found = None;
                    while from < chars.len() {
                        match (from..chars.len()).find(|&i| chars[i] == ch) {
                            Some(idx) if idx == col + 1 => {
                                from = idx + 1;
                            }
                            Some(idx) => {
                                found = Some(idx - 1);
                                break;
                            }
                            None => break,
                        }
                    }
                    match found {
                        Some(idx) => col = idx,
                        None => return false,
                    }
                }
                FindKind::CharBackward => match (0..col).rev().find(|&i| chars[i] == ch) {
                    Some(idx) => col = idx,
                    None => return false,
                },
                FindKind::TillBackward => {
                    let mut from = col;
                    let mut found = None;
                    while from > 0 {
                        match (0..from).rev().find(|&i| chars[i] == ch) {
                            Some(idx) if idx + 1 == col => {
                                from = idx;
                            }
                            Some(idx) => {
                                found = Some(idx + 1);
                                break;
                            }
                            None => break,
                        }
                    }
                    match found {
                        Some(idx) => col = idx,
                        None => return false,
                    }
                }
            }
        }
        self.editor.cursor_col = col;
        col != start_col
    }

    /// Character class for vim word motions: 0 = blank (or past line end),
    /// 1 = keyword (alphanumeric/underscore), 2 = punctuation. A `w`/`b`/`e`
    /// word is a maximal run of one non-blank class.
    pub(super) fn vim_class_at(&self, row: usize, col: usize) -> u8 {
        match self.editor.lines.get(row).and_then(|l| l.chars().nth(col)) {
            None => 0,
            Some(c) if c.is_whitespace() => 0,
            Some(c) if c.is_alphanumeric() || c == '_' => 1,
            Some(_) => 2,
        }
    }

    /// WORD class: any non-whitespace run is one class (for `W`/`B`/`E`).
    pub(super) fn vim_big_class_at(&self, row: usize, col: usize) -> u8 {
        match self.editor.lines.get(row).and_then(|l| l.chars().nth(col)) {
            None => 0,
            Some(c) if c.is_whitespace() => 0,
            Some(_) => 1,
        }
    }

    pub(super) fn vim_next_pos(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        if col < self.vim_line_len(row) {
            Some((row, col + 1))
        } else if row + 1 < self.editor.lines.len() {
            Some((row + 1, 0))
        } else {
            None
        }
    }

    pub(super) fn vim_prev_pos(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        if col > 0 {
            Some((row, col - 1))
        } else if row > 0 {
            Some((row - 1, self.vim_line_len(row - 1)))
        } else {
            None
        }
    }

    fn vim_word_class(&self, row: usize, col: usize, big: bool) -> u8 {
        if big {
            self.vim_big_class_at(row, col)
        } else {
            self.vim_class_at(row, col)
        }
    }

    pub(super) fn vim_word_forward(&mut self) {
        self.vim_word_forward_with(false);
    }

    pub(super) fn vim_word_forward_big(&mut self) {
        self.vim_word_forward_with(true);
    }

    /// `w`/`W`: move to the start of the next word. Empty lines are landing
    /// spots of their own, so a blank line between paragraphs stops the
    /// motion instead of being skipped over.
    fn vim_word_forward_with(&mut self, big: bool) {
        let mut row = self.editor.cursor_row;
        let mut col = self.editor.cursor_col;
        let start_pos = (row, col);
        let start = self.vim_word_class(row, col, big);
        if start != 0 {
            loop {
                match self.vim_next_pos(row, col) {
                    Some((r, c)) => {
                        let class = self.vim_word_class(r, c, big);
                        row = r;
                        col = c;
                        if class != start {
                            break;
                        }
                    }
                    None => {
                        self.editor.cursor_row = row;
                        self.editor.cursor_col = col;
                        return;
                    }
                }
            }
        }
        loop {
            if self.vim_word_class(row, col, big) != 0 {
                break;
            }
            if self.vim_line_len(row) == 0 && (row, col) != start_pos {
                break;
            }
            match self.vim_next_pos(row, col) {
                Some((r, c)) => {
                    if self.vim_line_len(r) == 0 && c == 0 && (r, c) != start_pos {
                        row = r;
                        col = c;
                        break;
                    }
                    row = r;
                    col = c;
                }
                None => break,
            }
        }
        self.editor.cursor_row = row;
        self.editor.cursor_col = col;
    }

    pub(super) fn vim_word_backward(&mut self) {
        self.vim_word_backward_with(false);
    }

    pub(super) fn vim_word_backward_big(&mut self) {
        self.vim_word_backward_with(true);
    }

    /// `b`/`B`: move to the start of the previous word, stopping on an
    /// empty line when one lies between.
    fn vim_word_backward_with(&mut self, big: bool) {
        let mut row = self.editor.cursor_row;
        let mut col = self.editor.cursor_col;
        let Some((r, c)) = self.vim_prev_pos(row, col) else {
            return;
        };
        row = r;
        col = c;
        loop {
            if self.vim_line_len(row) == 0 {
                self.editor.cursor_row = row;
                self.editor.cursor_col = 0;
                return;
            }
            if self.vim_word_class(row, col, big) != 0 {
                break;
            }
            match self.vim_prev_pos(row, col) {
                Some((pr, pc)) => {
                    if self.vim_line_len(pr) == 0 {
                        self.editor.cursor_row = pr;
                        self.editor.cursor_col = 0;
                        return;
                    }
                    row = pr;
                    col = pc;
                }
                None => {
                    self.editor.cursor_row = 0;
                    self.editor.cursor_col = 0;
                    return;
                }
            }
        }
        let class = self.vim_word_class(row, col, big);
        while let Some((pr, pc)) = self.vim_prev_pos(row, col) {
            if self.vim_line_len(pr) == 0 && pc == 0 {
                break;
            }
            if self.vim_word_class(pr, pc, big) != class {
                break;
            }
            row = pr;
            col = pc;
        }
        self.editor.cursor_row = row;
        self.editor.cursor_col = col;
    }

    pub(super) fn vim_word_end(&mut self) {
        self.vim_word_end_with(false);
    }

    pub(super) fn vim_word_end_big(&mut self) {
        self.vim_word_end_with(true);
    }

    fn vim_word_end_with(&mut self, big: bool) {
        let mut row = self.editor.cursor_row;
        let mut col = self.editor.cursor_col;
        let Some((r, c)) = self.vim_next_pos(row, col) else {
            return;
        };
        row = r;
        col = c;
        while self.vim_word_class(row, col, big) == 0 {
            match self.vim_next_pos(row, col) {
                Some((r, c)) => {
                    row = r;
                    col = c;
                }
                None => {
                    self.editor.cursor_row = row;
                    self.editor.cursor_col = col;
                    return;
                }
            }
        }
        let class = self.vim_word_class(row, col, big);
        while let Some((nr, nc)) = self.vim_next_pos(row, col) {
            if self.vim_word_class(nr, nc, big) != class {
                break;
            }
            row = nr;
            col = nc;
        }
        self.editor.cursor_row = row;
        self.editor.cursor_col = col;
    }

    /// Like [`Self::vim_prev_pos`], but when it steps back to the end of the
    /// previous line it lands on that line's last real character rather than
    /// one past it.
    fn vim_prev_pos_real(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        let (r, c) = self.vim_prev_pos(row, col)?;
        let len = self.vim_line_len(r);
        let c = if len == 0 { 0 } else { c.min(len - 1) };
        Some((r, c))
    }

    /// `ge`/`gE`: backward to the end of the previous word. Inside a word
    /// the caret first retreats to that word's start, then steps back to the
    /// last character of the word before; on whitespace it just skips back
    /// to the previous word's end.
    pub(super) fn vim_word_end_backward(&mut self, big: bool) {
        let mut row = self.editor.cursor_row;
        let mut col = self.editor.cursor_col;
        if self.vim_word_class(row, col, big) != 0 {
            let class = self.vim_word_class(row, col, big);
            while let Some((pr, pc)) = self.vim_prev_pos_real(row, col) {
                if self.vim_word_class(pr, pc, big) != class {
                    break;
                }
                row = pr;
                col = pc;
            }
        }
        let Some((r, c)) = self.vim_prev_pos_real(row, col) else {
            return;
        };
        row = r;
        col = c;
        loop {
            if self.vim_line_len(row) == 0 {
                // Empty lines are skipped by `ge`; keep walking back.
                let Some((pr, pc)) = self.vim_prev_pos_real(row, col) else {
                    return;
                };
                row = pr;
                col = pc;
                continue;
            }
            if self.vim_word_class(row, col, big) != 0 {
                break;
            }
            match self.vim_prev_pos_real(row, col) {
                Some((pr, pc)) => {
                    row = pr;
                    col = pc;
                }
                None => {
                    self.editor.cursor_row = 0;
                    self.editor.cursor_col = 0;
                    return;
                }
            }
        }
        self.editor.cursor_row = row;
        self.editor.cursor_col = col.min(self.vim_max_normal_col(row));
    }

    /// `}` / `{`: move to the next / previous paragraph boundary.
    ///
    /// A boundary is a blank separator line, or the last character of the
    /// buffer when there is no blank line ahead (Vim's EOF landing). From
    /// inside a paragraph the next blank line is the boundary; from a blank
    /// line the rest of that blank block is skipped before crossing the
    /// following/preceding paragraph. Mirrors Vim's `}`/`{` incl. counts.
    pub(super) fn vim_paragraph(&mut self, forward: bool) {
        let total = self.editor.lines.len();
        if total == 0 {
            return;
        }
        let row = self.editor.cursor_row;
        let is_blank = |r: usize| {
            self.editor
                .lines
                .get(r)
                .is_some_and(|l| l.trim().is_empty())
        };
        if forward {
            let mut r = row + 1;
            // A caret already on a blank separator skips the rest of its
            // blank block; from inside a paragraph the very next blank line
            // is the boundary.
            if is_blank(row) {
                while r < total && is_blank(r) {
                    r += 1;
                }
            }
            while r < total && !is_blank(r) {
                r += 1;
            }
            if r < total {
                self.editor.cursor_row = r;
                self.editor.cursor_col = 0;
            } else {
                // No blank line ahead: Vim lands on the buffer's last char.
                let last = total - 1;
                self.editor.cursor_row = last;
                self.editor.cursor_col = self.vim_max_normal_col(last);
            }
        } else {
            if row == 0 {
                self.editor.cursor_row = 0;
                self.editor.cursor_col = 0;
                return;
            }
            let mut r = row - 1;
            // From a blank line, skip the rest of its blank block upward
            // before looking for the previous blank separator.
            if is_blank(row) {
                while r > 0 && is_blank(r) {
                    r -= 1;
                }
            }
            while r > 0 && !is_blank(r) {
                r -= 1;
            }
            self.editor.cursor_row = r;
            self.editor.cursor_col = 0;
        }
    }

    /// Ordered sentence boundaries used by `(` / `)` (and Vim's sentence
    /// motions): each paragraph's first non-blank, the next non-blank after a
    /// sentence-ending punctuation (`.!?` followed by optional closing
    /// quotes/brackets and whitespace), the start of each interior blank
    /// separator block, and the buffer's last character (EOF landing).
    fn vim_sentence_bounds(&self) -> Vec<(usize, usize)> {
        let lines = &self.editor.lines;
        let total = lines.len();
        if total == 0 {
            return Vec::new();
        }
        let is_blank = |r: usize| lines.get(r).is_some_and(|l| l.trim().is_empty());
        let first_non_blank = |r: usize| -> Option<usize> {
            let line = lines.get(r)?;
            let col = line.chars().take_while(|c| c.is_whitespace()).count();
            (col < line.chars().count()).then_some(col)
        };
        let mut bounds: Vec<(usize, usize)> = Vec::new();
        // Paragraph starts and interior blank separator blocks.
        let mut row = 0;
        let mut saw_text = false;
        while row < total {
            if is_blank(row) {
                let block_start = row;
                while row < total && is_blank(row) {
                    row += 1;
                }
                if saw_text && row < total {
                    bounds.push((block_start, 0));
                }
                continue;
            }
            if let Some(col) = first_non_blank(row)
                && (!saw_text || is_blank(row - 1))
            {
                bounds.push((row, col));
            }
            saw_text = true;
            row += 1;
        }
        // Flatten for sentence-end scanning across line breaks.
        let mut flat: Vec<(usize, usize, char)> = Vec::new();
        for (r, line) in lines.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                flat.push((r, c, ch));
            }
            flat.push((r, line.chars().count(), '\n'));
        }
        let is_end = |ch: char| matches!(ch, '.' | '!' | '?');
        let is_closer = |ch: char| matches!(ch, ')' | ']' | '"' | '\'');
        let mut i = 0;
        while i < flat.len() {
            if !is_end(flat[i].2) {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while j < flat.len() && is_closer(flat[j].2) {
                j += 1;
            }
            // A sentence end must be followed by whitespace (a dot inside a
            // word, e.g. `alpha.beta`, does not end a sentence).
            if !flat.get(j).is_none_or(|&(_, _, ch)| ch.is_whitespace()) {
                i += 1;
                continue;
            }
            while j < flat.len() && flat[j].2.is_whitespace() {
                j += 1;
            }
            if j < flat.len() {
                bounds.push((flat[j].0, flat[j].1));
            }
            i += 1;
        }
        // EOF boundary: the last character of the buffer (a blank trailing
        // line is a boundary at column 0).
        let last_row = total - 1;
        let last_col = lines
            .get(last_row)
            .map(|l| l.chars().count().saturating_sub(1))
            .unwrap_or(0);
        bounds.push((last_row, last_col));
        bounds.sort_unstable();
        bounds.dedup();
        bounds
    }

    /// `)` / `(`: jump to the start of the next / previous sentence.
    ///
    /// `)` takes the next boundary after the caret; `(` takes the previous
    /// boundary (so a caret inside a sentence lands on that sentence's head,
    /// and one already on a head steps back to the previous sentence, blank
    /// separator or paragraph start, as in Vim).
    pub(super) fn vim_sentence(&mut self, forward: bool) {
        let total = self.editor.lines.len();
        if total == 0 {
            return;
        }
        let cur = (self.editor.cursor_row, self.editor.cursor_col);
        let bounds = self.vim_sentence_bounds();
        let target = if forward {
            bounds.into_iter().find(|&p| p > cur)
        } else {
            bounds.into_iter().rev().find(|&p| p < cur)
        };
        if let Some((row, col)) = target {
            let row = row.min(total - 1);
            self.editor.cursor_row = row;
            self.editor.cursor_col = col.min(self.vim_max_normal_col(row));
        }
    }

    /// Where `{count}cw`/`cW` from a non-blank ends: `e`/`E` `count` times,
    /// except that on a word's last char the first one stays put, so `cw`
    /// there changes that char rather than running to the next word's end.
    pub(super) fn vim_change_word_end(&mut self, count: usize) {
        self.vim_change_word_end_with(false, count);
    }

    pub(super) fn vim_change_word_end_big(&mut self, count: usize) {
        self.vim_change_word_end_with(true, count);
    }

    fn vim_change_word_end_with(&mut self, big: bool, count: usize) {
        let (row, col) = (self.editor.cursor_row, self.editor.cursor_col);
        let at_word_end =
            self.vim_word_class(row, col + 1, big) != self.vim_word_class(row, col, big);
        for _ in usize::from(at_word_end)..count.max(1) {
            if big {
                self.vim_word_end_big();
            } else {
                self.vim_word_end();
            }
        }
    }

    pub(super) fn vim_operate_lines(&mut self, op: crate::vim::Op, start_row: usize, count: usize) {
        use crate::vim::Op;
        // A symbol tab's operator stays inside its symbol (#369): `dgg`
        // from its second line reaches its first line, not the file's.
        let (lo, hi) = self
            .editor
            .symbol_clip()
            .unwrap_or((0, self.editor.lines.len().max(1)));
        let first = start_row.clamp(lo, hi - 1);
        let end = (start_row + count.max(1)).clamp(first + 1, hi);
        self.editor.cursor_row = first;
        let n = end - first;
        match op {
            Op::Delete => {
                let text = self.editor.delete_lines(n);
                let landing = self.vim_store_register(
                    op,
                    &text,
                    crate::vim_registers::RegisterKind::Linewise,
                );
                if let Some(line) = self.editor.lines.get(self.editor.cursor_row) {
                    let _ = line;
                    self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
                }
                self.vim_clamp_normal_col();
                let note = landing.map(|l| l.note()).unwrap_or("");
                self.status = format!("Deleted {n} line(s){note}");
            }
            Op::Yank => {
                let text = self.editor.yank_lines(n);
                let landing = self.vim_store_register(
                    op,
                    &text,
                    crate::vim_registers::RegisterKind::Linewise,
                );
                let note = landing.map(|l| l.note()).unwrap_or("");
                self.status = format!("Yanked {n} line(s){note}");
            }
            Op::Change => {
                // `cc` / `{count}cc` keeps the line (and the first line's
                // indentation) in place, even on the file's last line.
                let text = self.editor.vim_change_lines(first, n);
                self.vim_store_register(op, &text, crate::vim_registers::RegisterKind::Linewise);
                self.vim.enter_insert_mode();
                self.status = String::from("-- INSERT --");
            }
        }
    }

    /// Store text captured by a Vim yank/delete in the chosen register (the
    /// unnamed register unless a `"{reg}` prefix picked one), mirroring to
    /// the host clipboard when `vim.use_system_clipboard` is on or the
    /// register is `"+`/`"*`. Returns where the copy landed for status notes.
    pub(super) fn vim_store_register(
        &mut self,
        op: crate::vim::Op,
        text: &str,
        kind: crate::vim_registers::RegisterKind,
    ) -> Option<CopyLanding> {
        if text.is_empty() {
            return None;
        }
        let entry = crate::vim_registers::RegisterEntry::new(text, kind);
        let reg = self.vim_current_register;
        let mirror = self.applied_settings.vim.use_system_clipboard;
        let sync = match op {
            crate::vim::Op::Yank => self.vim_registers.record_yank(reg, entry, mirror),
            crate::vim::Op::Delete | crate::vim::Op::Change => {
                self.vim_registers.record_delete(reg, entry, mirror)
            }
        }?;
        Some(self.copy_where_pasted(&sync.text))
    }

    pub(super) fn vim_operate_motion(
        &mut self,
        op: crate::vim::Op,
        motion: crate::vim::Motion,
        count: usize,
    ) {
        use crate::vim::{Motion, Op};
        if vim_motion_is_linewise(motion) {
            let (first, last) = self.vim_line_range_for_motion(motion, count);
            self.vim_operate_lines(op, first, last + 1 - first);
            return;
        }
        let start = (self.editor.cursor_row, self.editor.cursor_col);
        // `cw` on a word changes up to its end and keeps the blank after it
        // (Vim's `:help cw`, #934); on a blank it is `dw`'s span.
        let big_word = motion == Motion::WordForwardBig;
        let change_word = op == Op::Change
            && matches!(motion, Motion::WordForward | Motion::WordForwardBig)
            && self.vim_word_class(start.0, start.1, big_word) != 0;
        if change_word {
            if big_word {
                self.vim_change_word_end_big(count);
            } else {
                self.vim_change_word_end(count);
            }
        } else {
            // `f`/`t`/`F`/`T` and their `;`/`,` repeats cancel the operator
            // when they find nothing instead of deleting the caret's char.
            match motion {
                Motion::Find(kind, ch) => {
                    self.vim_last_find = Some((kind, ch));
                    if !self.vim_find_char(kind, ch, count) {
                        return;
                    }
                }
                Motion::RepeatFind => {
                    let Some((kind, ch)) = self.vim_last_find else {
                        return;
                    };
                    if !self.vim_find_char(kind, ch, count) {
                        return;
                    }
                }
                Motion::RepeatFindRev => {
                    let Some((kind, ch)) = self.vim_last_find else {
                        return;
                    };
                    if !self.vim_find_char(reverse_find(kind), ch, count) {
                        return;
                    }
                }
                _ => self.vim_apply_motion_inner(motion, count, true),
            }
        }
        let end = (self.editor.cursor_row, self.editor.cursor_col);
        let span = if change_word {
            if start <= end {
                let head = (end.0, self.editor.next_grapheme_col_at(end.0, end.1));
                Some(VimSpan::Chars { start, end: head })
            } else {
                Some(VimSpan::Chars {
                    start: end,
                    end: start,
                })
            }
        } else {
            self.vim_char_span_for_motion(motion, start, end)
        };
        let Some(VimSpan::Chars {
            start: lo,
            end: head,
        }) = span
        else {
            self.editor.cursor_row = start.0;
            self.editor.cursor_col = start.1;
            if op == Op::Change {
                self.editor.clear_selection();
                self.vim.enter_insert_mode();
                self.status = String::from("-- INSERT --");
            } else {
                self.vim_clamp_normal_col();
            }
            return;
        };
        if lo >= head {
            self.editor.cursor_row = start.0;
            self.editor.cursor_col = start.1;
            if op == Op::Change {
                self.editor.clear_selection();
                self.vim.enter_insert_mode();
                self.status = String::from("-- INSERT --");
            }
            return;
        }
        self.editor.selection = Some(crate::widgets::editor::EditorSelection { anchor: lo, head });
        self.vim_apply_operator_to_selection(op, lo);
    }

    /// Compute the half-open character range a motion covers when used as an
    /// operator target, applying Vim's inclusive/exclusive rules and the
    /// special `dw`/`dW` line-end trim.
    fn vim_char_span_for_motion(
        &self,
        motion: crate::vim::Motion,
        start: (usize, usize),
        mut end: (usize, usize),
    ) -> Option<VimSpan> {
        use crate::vim::Motion;
        if matches!(motion, Motion::WordForward | Motion::WordForwardBig)
            && start < end
            && end.1 == 0
            && end.0 > start.0
        {
            end = (end.0 - 1, self.vim_line_len(end.0 - 1));
        }
        let (lo, hi) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let inclusive = match motion {
            Motion::Find(kind, _) => matches!(
                kind,
                crate::vim::FindKind::CharForward | crate::vim::FindKind::TillForward
            ),
            Motion::RepeatFind => self.vim_last_find.is_some_and(|(kind, _)| {
                matches!(
                    kind,
                    crate::vim::FindKind::CharForward | crate::vim::FindKind::TillForward
                )
            }),
            Motion::RepeatFindRev => self.vim_last_find.is_some_and(|(kind, _)| {
                matches!(
                    kind,
                    crate::vim::FindKind::CharBackward | crate::vim::FindKind::TillBackward
                )
            }),
            Motion::MatchingBracket => true,
            m => vim_motion_is_forward_inclusive(m),
        };
        if lo == hi {
            // An inclusive motion that stays put (e.g. `d$` already at the
            // line end, `de` on a word's last char) still covers the
            // character under the caret.
            if inclusive
                && !matches!(
                    motion,
                    Motion::Find(..) | Motion::RepeatFind | Motion::RepeatFindRev
                )
            {
                let next = self.editor.next_grapheme_col_at(lo.0, lo.1);
                if next > lo.1 {
                    return Some(VimSpan::Chars {
                        start: lo,
                        end: (lo.0, next),
                    });
                }
            }
            return None;
        }
        let head = if inclusive && hi.1 < self.vim_line_len(hi.0) {
            let next = self.editor.next_grapheme_col_at(hi.0, hi.1);
            (hi.0, next.max(hi.1))
        } else {
            hi
        };
        Some(VimSpan::Chars {
            start: lo,
            end: head,
        })
    }

    pub(super) fn vim_operate_textobject(
        &mut self,
        op: crate::vim::Op,
        obj: crate::vim::TextObject,
        count: usize,
    ) {
        let Some(span) = self.vim_text_object_span(obj, count) else {
            return;
        };
        match span {
            VimSpan::Lines { first, last } => {
                self.vim_operate_lines(op, first, last + 1 - first);
            }
            VimSpan::Chars { start, end: head } => {
                if start > head {
                    return;
                }
                if start == head {
                    self.editor.clear_selection();
                    self.editor.cursor_row = start.0;
                    self.editor.cursor_col = start.1;
                    if op == crate::vim::Op::Change {
                        self.vim.enter_insert_mode();
                        self.status = String::from("-- INSERT --");
                    } else {
                        self.vim_clamp_normal_col();
                    }
                    return;
                }
                self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                    anchor: start,
                    head,
                });
                self.vim_apply_operator_to_selection(op, start);
            }
        }
    }

    /// Delete / yank / change whatever the editor selection currently spans,
    /// leaving the cursor at `start` and entering Insert mode for a change.
    pub(super) fn vim_apply_operator_to_selection(
        &mut self,
        op: crate::vim::Op,
        start: (usize, usize),
    ) {
        use crate::vim::Op;
        // A motion can leave a symbol tab's lines (`db` at its first
        // column); the operator covers only the part inside them (#369).
        let start = self.clamp_to_symbol_clip(start);
        if let Some(sel) = self.editor.selection {
            self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                anchor: self.clamp_to_symbol_clip(sel.anchor),
                head: self.clamp_to_symbol_clip(sel.head),
            });
        }
        let text = self.editor.selection_text();
        self.vim_store_register(op, &text, crate::vim_registers::RegisterKind::Charwise);
        match op {
            Op::Yank => {
                self.editor.clear_selection();
                self.editor.cursor_row = start.0;
                self.editor.cursor_col = start.1;
                self.vim_clamp_normal_col();
            }
            Op::Delete => {
                self.editor.delete_selection();
                self.vim_clamp_normal_col();
            }
            Op::Change => {
                self.editor.delete_selection();
                self.vim.enter_insert_mode();
                self.status = String::from("-- INSERT --");
            }
        }
    }

    /// `pos` pulled inside a symbol tab's lines: above them to the first
    /// line's start, below them to the last line's end. Unchanged on an
    /// ordinary tab.
    pub(super) fn clamp_to_symbol_clip(&self, pos: (usize, usize)) -> (usize, usize) {
        match self.editor.symbol_clip() {
            Some((first, _)) if pos.0 < first => (first, 0),
            Some((_, end)) if pos.0 >= end => (end - 1, self.vim_line_len(end - 1)),
            _ => pos,
        }
    }

    pub(super) fn vim_line_range_for_motion(
        &self,
        motion: crate::vim::Motion,
        count: usize,
    ) -> (usize, usize) {
        use crate::vim::Motion;
        let row = self.editor.cursor_row;
        let last = self.editor.lines.len().saturating_sub(1);
        let n = count.max(1);
        let ordered = |target: usize| {
            if target >= row {
                (row, target)
            } else {
                (target, row)
            }
        };
        match motion {
            Motion::Down | Motion::DownFirstNonBlank => (row, (row + n).min(last)),
            Motion::Up | Motion::UpFirstNonBlank => (row.saturating_sub(n), row),
            Motion::FileStart => (0, row),
            Motion::FileEnd => (row, last),
            Motion::GotoLine(line) => ordered(line.saturating_sub(1).min(last)),
            Motion::LineUnderline => (row, (row + n.saturating_sub(1)).min(last)),
            Motion::BufferPercent(pct) => {
                let total = self.editor.lines.len().max(1);
                let line = ((total * pct).div_ceil(100)).clamp(1, total);
                ordered(line.saturating_sub(1).min(last))
            }
            Motion::ViewportTop | Motion::ViewportMiddle | Motion::ViewportBottom => {
                let top = self.editor.scroll.min(last);
                let page = self.editor.page_size().max(1);
                let bottom = (top + page.saturating_sub(1)).min(last);
                let target = match motion {
                    Motion::ViewportTop => (top + n - 1).min(bottom),
                    Motion::ViewportBottom => bottom.saturating_sub(n - 1).max(top),
                    Motion::ViewportMiddle => (top + bottom) / 2,
                    _ => unreachable!(),
                };
                ordered(target)
            }
            _ => (row, row),
        }
    }

    pub(super) fn vim_delete_chars(&mut self, count: usize) {
        let row = self.editor.cursor_row;
        let Some(line) = self.editor.lines.get(row) else {
            return;
        };
        let chars: Vec<char> = line.chars().collect();
        let col = self.editor.cursor_col;
        // Bounded by the clusters the line really has, so a huge count on a
        // short line does as much work as deleting to its end.
        let (end, _) = self
            .editor
            .next_grapheme_col_n_at(row, col, count.max(1), chars.len());
        if col < end {
            let deleted: String = chars[col..end].iter().collect();
            self.vim_store_register(
                crate::vim::Op::Delete,
                &deleted,
                crate::vim_registers::RegisterKind::Charwise,
            );
            // The measured span goes in one edit: removing it a cluster at a
            // time re-segments what is left, so what goes could differ from
            // what was copied.
            self.editor.delete_forward_to(end);
        }
        self.vim_clamp_normal_col();
    }

    pub(super) fn vim_enter_insert(&mut self, at: crate::vim::InsertAt) {
        use crate::vim::InsertAt;
        let row = self.editor.cursor_row;
        // Inserting is never overwrite typing: `R` exits through ExitReplace,
        // but a leftover overwrite flag must not leak into `i`/`a`/`o`.
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        match at {
            InsertAt::Cursor => {}
            InsertAt::After => {
                self.editor.cursor_col = self
                    .editor
                    .next_grapheme_col_at(row, self.editor.cursor_col);
            }
            InsertAt::LineStart => self.editor.cursor_col = self.vim_first_non_blank(row),
            InsertAt::LineEnd => self.editor.cursor_col = self.vim_line_len(row),
            InsertAt::Below => self.editor.open_line_below(),
            InsertAt::Above => self.editor.open_line_above(),
        }
        self.status = String::from("-- INSERT --");
    }

    pub(super) fn vim_enter_insert_counted(&mut self, at: crate::vim::InsertAt, count: usize) {
        self.vim_enter_insert(at);
        if count > 1 {
            self.status = format!("-- INSERT ({count}) --");
        }
    }

    /// `Ctrl+v{char}` in Insert/Replace mode: insert the character literally,
    /// without auto-closing pairs or other insert-mode expansion. Replace mode
    /// overwrites the character under the caret (and appends at a line end),
    /// matching `.` replay.
    pub(super) fn vim_insert_literal(&mut self, c: char) {
        if c == '\n' {
            self.editor.insert_newline();
        } else {
            self.editor.insert_char_literal(c);
        }
    }

    /// Route one key through the Vim state machine and apply any resulting
    /// actions, maintaining the incsearch preview around `/` / `?` lines.
    /// Returns true when Vim consumed the key.
    pub(super) fn vim_feed_editor_key(&mut self, key: KeyEvent) -> bool {
        if self.vim_diff_active() {
            return self.vim_feed_diff_key(key);
        }
        let ctrl_char = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            && matches!(key.code, KeyCode::Char(_));
        if ctrl_char {
            let mode = self.vim.mode();
            let modal = matches!(
                mode,
                crate::vim::VimMode::Normal
                    | crate::vim::VimMode::Visual
                    | crate::vim::VimMode::VisualLine
                    | crate::vim::VimMode::VisualBlock
            );
            if modal && !self.vim_handle_key_owned(key) && !self.vim.is_pending_window() {
                return false;
            }
            if matches!(
                mode,
                crate::vim::VimMode::Insert | crate::vim::VimMode::Replace
            ) {
                let chord = crate::keymap::Chord::from_event(key);
                if self.vim_handle_keys.get(&chord) == Some(&false) {
                    return false;
                }
                if matches!(key.code, KeyCode::Char('c' | 'C'))
                    && !key.modifiers.contains(KeyModifiers::SHIFT)
                    && !self.vim_handle_key_owned(key)
                {
                    return false;
                }
            }
        }
        let was_search = self.vim.mode() == crate::vim::VimMode::Search;
        match self.vim.on_key(key) {
            crate::vim::VimKeyResult::Consumed(actions) => {
                let now_search = self.vim.mode() == crate::vim::VimMode::Search;
                if now_search && !was_search {
                    self.vim_incsearch_begin();
                }
                if was_search && now_search {
                    self.vim_incsearch_preview();
                } else if was_search
                    && !now_search
                    && !actions
                        .iter()
                        .any(|a| matches!(vim_inner_action(a), crate::vim::VimAction::Search { .. }))
                {
                    self.vim_incsearch_revert(true);
                }
                for action in actions {
                    self.apply_vim_action(action);
                }
                true
            }
            crate::vim::VimKeyResult::PassThrough => false,
        }
    }

    /// Insert/Replace-mode `Ctrl+r{reg}`: paste a register's text literally at
    /// the caret. Recorded into the `.` session and `{count}i` replay buffer.
    fn vim_insert_register(&mut self, reg: char) {
        let entry = match self.vim_register_for_paste(Some(reg)) {
            Ok(entry) => entry,
            Err(message) => {
                self.status = String::from(message);
                return;
            }
        };
        self.record_vim_insert_text(&entry.text);
        self.vim.record_insert_text(&entry.text);
        self.vim_insert_text(&entry.text);
    }

    /// Insert `text` at the caret, splitting on `\n` into separate lines.
    /// Replace mode writes without Insert-mode expansion and overwrites the
    /// characters under the caret (appending at a line end), matching
    /// `vim_replay_editor_key`.
    fn vim_insert_text(&mut self, text: &str) {
        let mut first = true;
        let replace = self.vim.mode() == crate::vim::VimMode::Replace;
        for part in text.split('\n') {
            if !first {
                self.editor.insert_newline();
            }
            if !part.is_empty() && replace {
                for c in part.chars() {
                    self.editor.insert_char_literal(c);
                }
            } else if !part.is_empty() {
                self.editor.insert_str(part);
            }
            first = false;
        }
    }

    /// Append `text` to the active `.` Insert session as literal keys (for
    /// `Ctrl+r{reg}`, whose text must survive a `.` replay without expansion).
    fn record_vim_insert_text(&mut self, text: &str) {
        if self.vim_replaying_change {
            return;
        }
        let Some(session) = self.vim_insert_session.as_mut() else {
            return;
        };
        for c in text.chars() {
            let key = if c == '\n' {
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
            } else {
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
            };
            session.keys.push(VimInsertKey { key, literal: true });
        }
    }

    /// Run the one Normal command accepted after Insert-mode `Ctrl+o`, then
    /// return to Insert mode with the caret where the command left it.
    fn vim_one_shot(&mut self, actions: Vec<crate::vim::VimAction>) {
        for action in actions {
            self.apply_vim_action_body(action);
        }
        self.vim.enter_insert_mode();
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.status = String::from("-- INSERT --");
    }

    /// `m{a-zA-Z}` — store a per-buffer mark (`a-z`) or global file mark (`A-Z`).
    fn vim_set_mark(&mut self, mark: char) {
        let (row, col) = (self.editor.cursor_row, self.editor.cursor_col);
        if mark.is_ascii_uppercase() {
            self.vim_marks.insert(
                mark,
                VimMarkLoc {
                    path: self.editor.path.clone(),
                    untitled: self.editor.untitled,
                    row,
                    col,
                },
            );
        } else {
            self.vim_local_marks.insert(
                (self.editor.path.clone(), self.editor.untitled, mark),
                (row, col),
            );
        }
        self.status = format!("Mark {mark} set");
    }

    /// `'{mark}` / `` `{mark} `` — jump to a mark. `linewise` lands on the
    /// mark row's first non-blank; otherwise the exact row and column. Global
    /// `A-Z` marks also switch to the mark's file when needed.
    fn vim_jump_mark(&mut self, mark: char, linewise: bool) {
        let target_pos = if mark.is_ascii_uppercase() {
            let Some(loc) = self.vim_marks.get(&mark).cloned() else {
                self.status = format!("E20: Mark not set: {mark}");
                return;
            };
            let same_buf = loc.path == self.editor.path
                && (loc.path.is_some() || loc.untitled == self.editor.untitled);
            if !same_buf {
                if let Some(path) = loc.path.as_deref() {
                    let from_loc = self.current_nav_loc();
                    if let Some(idx) = self.editor.find_tab_with_path(path) {
                        self.activate_editor_tab(idx);
                        self.focus_pane(Pane::Editor);
                    } else if let Err(e) = self.editor.open_pinned(path) {
                        self.status = format!("Open failed: {e}");
                        return;
                    } else {
                        self.sync_open_file_poll_mtime();
                        self.focus_pane(Pane::Editor);
                    }
                    if let Some(loc) = from_loc {
                        self.nav.record(loc);
                    }
                } else {
                    self.status = format!("E20: Mark not set: {mark}");
                    return;
                }
            }
            Some((loc.row, loc.col))
        } else {
            match mark {
                '\'' => self.vim_last_jump,
                '.' => self.vim_last_change_pos.or(self.vim_last_insert_pos),
                '^' => self.vim_last_insert_pos,
                '<' => self.vim.last_visual_bounds().map(|(start, _)| start),
                '>' => self.vim.last_visual_bounds().map(|(_, end)| end),
                c => self
                    .vim_local_marks
                    .get(&(self.editor.path.clone(), self.editor.untitled, c))
                    .copied(),
            }
        };
        let Some((row, col)) = target_pos else {
            self.status = format!("E20: Mark not set: {mark}");
            return;
        };
        let last_row = self.editor.lines.len().saturating_sub(1);
        let row = row.min(last_row);
        let col = if linewise {
            self.vim_first_non_blank(row)
        } else {
            col.min(self.vim_max_normal_col(row))
        };
        let from = (self.editor.cursor_row, self.editor.cursor_col);
        if let Some(loc) = self.current_nav_loc() {
            self.nav.record(loc);
        }
        self.vim_last_jump = Some(from);
        self.editor.cursor_row = row;
        self.editor.cursor_col = col;
        if !matches!(
            self.vim.mode(),
            crate::vim::VimMode::Visual
                | crate::vim::VimMode::VisualLine
                | crate::vim::VimMode::VisualBlock
        ) {
            self.editor.clear_selection();
        }
        self.editor.ensure_cursor_col_visible();
        self.vim_sync_visual_selection();
        self.status.clear();
    }

    /// Begin recording where a `/` / `?` search started so incsearch can
    /// preview from there and Esc can restore the cursor.
    fn vim_incsearch_begin(&mut self) {
        if self.vim_incsearch_origin.is_some() {
            return;
        }
        self.vim_incsearch_origin = Some(VimIncSearchOrigin {
            row: self.editor.cursor_row,
            col: self.editor.cursor_col,
            visual_cursor: self.vim.visual_cursor(),
            selection: self.editor.selection.map(|s| (s.anchor, s.head)),
        });
    }

    fn vim_incsearch_apply_origin(&mut self, origin: VimIncSearchOrigin) {
        let last_row = self.editor.lines.len().saturating_sub(1);
        self.editor.cursor_row = origin.row.min(last_row);
        self.editor.cursor_col = origin.col;
        self.editor.selection = origin
            .selection
            .map(|(anchor, head)| crate::widgets::editor::EditorSelection { anchor, head });
        if let Some((row, col)) = origin.visual_cursor {
            self.vim.set_visual_cursor(row, col);
        }
        self.editor.ensure_cursor_col_visible();
    }

    fn vim_incsearch_clear_highlight(&mut self) {
        self.editor.active_search_match = None;
        self.editor
            .set_search_highlight(None, crate::search::SearchOpts::default());
    }

    /// Drop the recorded search origin, restoring the cursor/selection. With
    /// `clear_highlight`, also clear the previewed highlight (Esc/cancel).
    fn vim_incsearch_revert(&mut self, clear_highlight: bool) {
        if let Some(origin) = self.vim_incsearch_origin.take() {
            self.vim_incsearch_apply_origin(origin);
            if clear_highlight {
                self.vim_incsearch_clear_highlight();
            }
        }
    }

    /// Preview the current `/` / `?` line (incsearch): move to the first
    /// match from the recorded origin and paint it, or restore the origin
    /// when the line is empty / invalid / matches nothing.
    fn vim_incsearch_preview(&mut self) {
        if self.vim_incsearch_origin.is_none() {
            self.vim_incsearch_begin();
        }
        let Some(origin) = self.vim_incsearch_origin else {
            return;
        };
        let Some((dir, pattern)) = self.vim.search_input() else {
            return;
        };
        let pattern = pattern.to_string();
        if pattern.is_empty() {
            self.vim_incsearch_apply_origin(origin);
            self.vim_incsearch_clear_highlight();
            return;
        }
        let compiled = match self.vim_compile_pattern(&pattern, false) {
            Ok(compiled) => compiled,
            Err(_) => {
                self.vim_incsearch_apply_origin(origin);
                self.vim_incsearch_clear_highlight();
                return;
            }
        };
        let opts = crate::search::SearchOpts {
            case_sensitive: compiled.case_sensitive,
            whole_word: false,
            use_regex: true,
            preserve_case: false,
        };
        self.editor
            .set_search_highlight(Some(compiled.regex_source), opts);
        match crate::vim::find_vim_match(
            &self.editor.lines,
            &compiled.regex,
            dir,
            (origin.row, origin.col),
            1,
        ) {
            Some((row, col, match_len)) => {
                let last_row = self.editor.lines.len().saturating_sub(1);
                self.editor.cursor_row = row.min(last_row);
                self.editor.cursor_col = col;
                self.editor.ensure_cursor_col_visible();
                self.vim_sync_visual_selection();
                self.editor.active_search_match = Some((row, col, match_len));
                self.status = match dir {
                    crate::vim::SearchDir::Forward => format!("/{pattern}"),
                    crate::vim::SearchDir::Backward => format!("?{pattern}"),
                };
            }
            None => {
                self.vim_incsearch_apply_origin(origin);
                self.vim_incsearch_clear_highlight();
                self.status = format!("Pattern not found: {pattern}");
            }
        }
    }

    pub(super) fn vim_enter_replace(&mut self) {
        self.overwrite_mode = true;
        self.editor.overwrite = true;
        self.editor.break_undo_coalescing();
        self.status = String::from("-- REPLACE --");
    }

    pub(super) fn vim_exit_replace(&mut self) {
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.vim_clamp_normal_col();
        self.status.clear();
    }

    /// Replay the recorded Insert-mode keys `times` more times, as Vim's
    /// `{count}i` / `{count}a` / `{count}o` / `{count}O` do on leaving
    /// Insert. Linewise repetitions (`o`/`O`) open a fresh line below the
    /// current one for every extra repetition, so all inserted lines sit
    /// together without changing their order.
    pub(super) fn vim_repeat_insert(
        &mut self,
        keys: &[KeyEvent],
        times: usize,
        newline: bool,
        _above: bool,
    ) {
        if times == 0 {
            return;
        }
        // Runs inside the enclosing Insert undo group so `{count}i`/`{count}o`
        // undoes all repetitions in a single `u`.
        for _ in 0..times {
            if newline {
                let row = self.editor.cursor_row;
                self.editor.cursor_col = self.vim_line_len(row);
                self.editor.open_line_below();
            }
            for key in keys {
                self.vim_replay_editor_key(*key, false, false);
            }
        }
        self.vim_clamp_normal_col();
        self.editor.ensure_cursor_col_visible();
    }

    /// Apply one recorded Insert-mode key directly to the editor buffer.
    /// `literal` keys came from `Ctrl+v{char}` / `Ctrl+r{reg}` and take the
    /// no-expansion path, overwriting under the caret in Replace sessions.
    fn vim_replay_editor_key(&mut self, key: KeyEvent, overwrite: bool, literal: bool) {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            && let KeyCode::Char(c) = key.code
        {
            match c.to_ascii_lowercase() {
                'h' => self.editor.backspace(),
                'w' => self.editor.delete_word_left(),
                'u' => self.editor.delete_to_line_start(),
                _ => {}
            }
            return;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return;
        }
        match key.code {
            KeyCode::Char(c) => {
                self.editor.overwrite = overwrite;
                if literal {
                    self.editor.insert_char_literal(c);
                } else {
                    self.editor.insert_char(c);
                }
            }
            KeyCode::Backspace => self.editor.backspace(),
            KeyCode::Delete => self.editor.delete_forward(),
            KeyCode::Enter => self.editor.insert_newline(),
            KeyCode::Tab if literal => {
                self.editor.overwrite = overwrite;
                self.editor.insert_char_literal('\t');
            }
            KeyCode::Tab => self.editor.insert_str("\t"),
            KeyCode::Left => self.editor.move_left(),
            KeyCode::Right => self.editor.move_right(),
            KeyCode::Up => self.editor.arrow_up(),
            KeyCode::Down => self.editor.arrow_down(),
            KeyCode::Home => self.editor.home_key(),
            KeyCode::End => self.editor.end_key(),
            _ => {}
        }
    }

    pub(super) fn vim_undo_count(&mut self, count: usize) {
        let n = count.max(1);
        let mut done = 0;
        for _ in 0..n {
            if self.editor.undo() {
                done += 1;
            } else {
                break;
            }
        }
        self.status = if done == 0 {
            String::from("Nothing to undo")
        } else if n == 1 {
            String::from("Undo")
        } else {
            format!("Undo {done}×")
        };
        // The step an operator opened holds the selection it acted on;
        // Normal mode shows none, and `x` must not delete it.
        self.editor.clear_selection();
        self.vim_clamp_normal_col();
    }

    pub(super) fn vim_redo_count(&mut self, count: usize) {
        let n = count.max(1);
        let mut done = 0;
        for _ in 0..n {
            if self.editor.redo() {
                done += 1;
            } else {
                break;
            }
        }
        self.status = if done == 0 {
            String::from("Nothing to redo")
        } else if n == 1 {
            String::from("Redo")
        } else {
            format!("Redo {done}×")
        };
        self.editor.clear_selection();
        self.vim_clamp_normal_col();
    }

    /// `r{char}` in Normal mode: replace `count` characters under the caret,
    /// refusing the whole change when fewer characters remain.
    pub(super) fn vim_replace_char(&mut self, ch: char, count: usize) {
        let row = self.editor.cursor_row;
        let col = self.editor.cursor_col;
        if !self.editor.vim_replace_chars(row, col, count, ch) {
            self.status = String::from("Not enough characters");
        }
        self.vim_clamp_normal_col();
    }

    /// `~` in Normal mode: swap the case of `count` characters and advance
    /// the caret over them.
    pub(super) fn vim_toggle_case(&mut self, count: usize) {
        let row = self.editor.cursor_row;
        let col = self.editor.cursor_col;
        self.editor.vim_toggle_case(row, col, count);
        self.vim_clamp_normal_col();
    }

    /// `J` / `gJ`: join `count` lines (minimum two) starting at the caret.
    pub(super) fn vim_join_lines(&mut self, count: usize, with_space: bool) {
        let row = self.editor.cursor_row;
        let last = self.editor.lines.len().saturating_sub(1);
        let n = count.max(2);
        let end = (row + n - 1).min(last);
        self.editor.vim_join_rows(row, end, with_space);
        self.vim_clamp_normal_col();
    }

    /// Read the register selected by `reg` (the unnamed register when `None`)
    /// for a paste. `"+`/`"*` and, with `vim.use_system_clipboard`, the
    /// unnamed register sync with the host clipboard while preserving the
    /// locally captured `RegisterKind` when the text is the same.
    fn vim_register_for_paste(
        &self,
        reg: Option<char>,
    ) -> Result<crate::vim_registers::RegisterEntry, &'static str> {
        use crate::vim_registers::RegisterEntry;
        match reg {
            Some('_') => Err("Nothing to paste: the register is empty"),
            Some('+') | Some('*') => {
                let cached = self
                    .vim_registers
                    .get(Some('+'))
                    .or_else(|| self.vim_registers.get(Some('*')));
                match self.clipboard_text() {
                    Some(text) if !text.is_empty() => Ok(match cached {
                        Some(local) if local.text == text => local,
                        _ => RegisterEntry::from_external(text),
                    }),
                    Some(_) => Err("Nothing to paste: the clipboard is empty"),
                    None => cached.ok_or("Nothing to paste: the clipboard can't be read"),
                }
            }
            _ => {
                let local = self.vim_registers.get(reg);
                let uses_clipboard = self.applied_settings.vim.use_system_clipboard
                    && matches!(reg, None | Some('"'));
                if !uses_clipboard {
                    return local.ok_or("Nothing to paste: the register is empty");
                }
                match self.clipboard_text() {
                    Some(text) if !text.is_empty() => Ok(match local {
                        Some(local) if local.text == text => local,
                        _ => RegisterEntry::from_external(text),
                    }),
                    Some(_) => local.ok_or("Nothing to paste: the clipboard is empty"),
                    None => local.ok_or("Nothing to paste: the clipboard can't be read"),
                }
            }
        }
    }

    pub(super) fn vim_paste(&mut self, at: crate::vim::PasteAt, count: usize) {
        self.vim_paste_inner(at, count, false);
    }

    fn vim_paste_inner(&mut self, at: crate::vim::PasteAt, count: usize, cursor_after: bool) {
        use crate::vim::PasteAt;
        use crate::vim_registers::RegisterKind;
        let reg = self.vim_current_register;
        let entry = match self.vim_register_for_paste(reg) {
            Ok(entry) => entry,
            Err(message) => {
                self.status = String::from(message);
                return;
            }
        };
        let n = count.max(1);
        match entry.kind {
            RegisterKind::Linewise => {
                // Linewise paste: the yank ended on a newline, so it lands
                // on fresh lines rather than inside the current one.
                let body = entry.text.strip_suffix('\n').unwrap_or(&entry.text);
                let block = std::iter::repeat_n(body, n).collect::<Vec<_>>().join("\n");
                let inserted_lines = block.matches('\n').count() + 1;
                let base_row = self.editor.cursor_row;
                match at {
                    PasteAt::After => {
                        self.editor.cursor_col = self.vim_line_len(base_row);
                        self.editor.insert_str(&format!("\n{block}"));
                        if cursor_after {
                            let after_row = (base_row + 1 + inserted_lines)
                                .min(self.editor.lines.len().saturating_sub(1));
                            self.editor.cursor_row = after_row;
                            self.editor.cursor_col = 0;
                        } else {
                            let first_pasted = (base_row + 1)
                                .min(self.editor.lines.len().saturating_sub(1));
                            self.editor.cursor_row = first_pasted;
                            self.editor.cursor_col = self.vim_first_non_blank(first_pasted);
                        }
                    }
                    PasteAt::Before => {
                        self.editor.cursor_col = 0;
                        self.editor.insert_str(&format!("{block}\n"));
                        if cursor_after {
                            let after_row = (base_row + inserted_lines)
                                .min(self.editor.lines.len().saturating_sub(1));
                            self.editor.cursor_row = after_row;
                            self.editor.cursor_col = 0;
                        } else {
                            let first_pasted = base_row
                                .min(self.editor.lines.len().saturating_sub(1));
                            self.editor.cursor_row = first_pasted;
                            self.editor.cursor_col = self.vim_first_non_blank(first_pasted);
                        }
                    }
                }
            }
            RegisterKind::Charwise => {
                let block = entry.text.repeat(n);
                // After the whole cluster under the cursor, so `$p` on a line
                // ending in `e` + combining accent never splits the pair.
                if at == PasteAt::After {
                    self.editor.cursor_col = self
                        .editor
                        .next_grapheme_col_at(self.editor.cursor_row, self.editor.cursor_col);
                }
                self.editor.insert_str(&block);
                if !cursor_after && !block.is_empty() && self.editor.cursor_col > 0 {
                    self.editor.cursor_col = self
                        .editor
                        .prev_grapheme_col_at(self.editor.cursor_row, self.editor.cursor_col);
                }
            }
            RegisterKind::Blockwise => {
                self.vim_paste_block(&entry.text, at, n, cursor_after);
            }
        }
        self.vim_clamp_normal_col();
        self.status = String::from("Pasted");
    }

    /// Blockwise `p`/`P`/`gp`/`gP`: put the register's rows as a column block
    /// starting at the cursor row and just after (`p`) or at (`P`) the cursor column.
    fn vim_paste_block(
        &mut self,
        text: &str,
        at: crate::vim::PasteAt,
        count: usize,
        cursor_after: bool,
    ) {
        use crate::vim::PasteAt;
        let top = self.editor.cursor_row;
        let len = self.vim_line_len(top);
        let col = match at {
            PasteAt::After => {
                if self.editor.cursor_col < len {
                    self.editor
                        .next_grapheme_col_at(top, self.editor.cursor_col)
                } else {
                    len
                }
            }
            PasteAt::Before => self.editor.cursor_col.min(len),
        };
        let rows: Vec<String> = text.split('\n').map(|line| line.repeat(count.max(1))).collect();
        let block = rows.join("\n");
        self.editor.vim_block_put(top, col, &block);
        if cursor_after {
            let last_row = (top + rows.len().saturating_sub(1))
                .min(self.editor.lines.len().saturating_sub(1));
            let last_width = rows.last().map_or(0, |r| r.chars().count());
            self.editor.cursor_row = last_row;
            self.editor.cursor_col = col.saturating_add(last_width);
        } else {
            self.editor.cursor_row = top;
            self.editor.cursor_col = col.min(self.vim_line_len(top).saturating_sub(1));
        }
    }

    pub(super) fn vim_visual_operate(&mut self, op: crate::vim::Op) {
        use crate::vim::Op;
        if self.vim_visual_block {
            self.vim_visual_block_operate(op);
            return;
        }
        let Some(sel) = self.editor.selection else {
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            self.editor.collapse_carets();
            return;
        };
        if self.vim_visual_line {
            let ((sr, _), (er, _)) = sel.normalised();
            self.vim_operate_lines(op, sr, er + 1 - sr);
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            // The Vim state machine already left Visual; the app must drop
            // the highlight and any extra carets too, or the next Normal `p`
            // replaces the stale selection instead of putting the register.
            self.editor.clear_selection();
            self.editor.collapse_carets();
            return;
        }
        // Charwise visual selection is already maintained inclusively by
        // `vim_sync_visual_selection`, so operate directly on its span (#1041).
        let ((sr, sc), (er, ec)) = sel.normalised();
        self.editor.selection = Some(crate::widgets::editor::EditorSelection {
            anchor: (sr, sc),
            head: (er, ec),
        });
        self.vim_apply_operator_to_selection(op, (sr, sc));
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.editor.clear_selection();
        self.editor.collapse_carets();
        if !matches!(op, Op::Change) {
            self.status.clear();
        }
    }

    /// The saved Visual Block rectangle `(top, bottom, left, right)`, all
    /// inclusive, or `None` when no block selection is active.
    fn vim_block_rect_from_fields(&self) -> Option<(usize, usize, usize, usize)> {
        let (ar, ac) = self.vim_block_anchor?;
        let (hr, hc) = self.vim_block_head?;
        Some((ar.min(hr), ar.max(hr), ac.min(hc), ac.max(hc)))
    }

    /// Drop the Visual Block state, its highlight selections and its extra
    /// carets (the primary cursor is left where it is).
    fn vim_clear_visual_block(&mut self) {
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.vim_block_anchor = None;
        self.vim_block_head = None;
        self.vim_block_editor = None;
        self.editor.clear_selection();
        self.editor.collapse_carets();
    }

    /// Tab on the `:` line: complete the Ex command name or the file-path
    /// argument of the current token.
    fn vim_complete_cmdline(&mut self) {
        let text = self.vim.cmdline_text().to_string();
        let range_len = if text.starts_with("'<,'>") {
            5
        } else if text.starts_with('%') {
            1
        } else {
            0
        };
        let (head, rest) = text.split_at(range_len);
        if !rest.contains(char::is_whitespace) {
            const COMMANDS: &[&str] = &[
                "delete",
                "edit",
                "enew",
                "noh",
                "nohlsearch",
                "q",
                "qa",
                "qall",
                "quit",
                "sort",
                "split",
                "substitute",
                "vsplit",
                "w",
                "wall",
                "write",
                "wq",
                "wqall",
                "x",
                "xit",
                "y",
                "yank",
            ];
            if let Some(done) = complete_prefix(rest, COMMANDS) {
                if done != rest {
                    self.vim.set_cmdline_text(format!("{head}{done}"));
                }
            }
            return;
        }
        // Complete the last whitespace-separated token as a file path.
        let token_start = text
            .rfind(char::is_whitespace)
            .map(|i| i + text[i..].chars().next().map_or(1, char::len_utf8))
            .unwrap_or(0);
        let token = &text[token_start..];
        if token.is_empty() {
            return;
        }
        let base = self
            .editor
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let (dir_part, prefix) = match token.rfind('/') {
            Some(i) => (&token[..=i], &token[i + 1..]),
            None => ("", token),
        };
        let dir = if dir_part.is_empty() {
            base
        } else if dir_part.starts_with('/') {
            std::path::PathBuf::from(dir_part)
        } else {
            base.join(dir_part)
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !prefix.starts_with('.') && name.starts_with('.') {
                    return None;
                }
                if !name.starts_with(prefix) {
                    return None;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                Some(if is_dir { format!("{name}/") } else { name })
            })
            .collect();
        names.sort();
        if names.is_empty() {
            return;
        }
        let completed = if names.len() == 1 {
            names[0].clone()
        } else {
            common_prefix(&names)
        };
        if completed.is_empty() {
            return;
        }
        let new_token = format!("{dir_part}{completed}");
        self.vim
            .set_cmdline_text(format!("{}{new_token}", &text[..token_start]));
    }

    /// `gv`: restore the last visual selection's mode, anchor and cursor.
    fn vim_reselect_visual(
        &mut self,
        anchor: (usize, usize),
        cursor: (usize, usize),
        line: bool,
        block: bool,
    ) {
        self.editor.break_undo_coalescing();
        if self.vim_block_anchor.is_some() {
            self.editor.collapse_carets();
            self.vim_block_anchor = None;
            self.vim_block_head = None;
            self.vim_block_editor = None;
        }
        if self.editor.lines.is_empty() {
            return;
        }
        let last = self.editor.lines.len() - 1;
        let row = cursor.0.min(last);
        self.editor.cursor_row = row;
        self.editor.cursor_col = if block {
            cursor.1
        } else {
            cursor.1.min(self.vim_max_normal_col(row))
        };
        self.vim_visual_line = line;
        self.vim_visual_block = block;
        self.vim.set_visual_anchor(anchor.0.min(last), anchor.1);
        self.vim_sync_visual_selection();
        self.status = String::from(if block {
            "-- VISUAL BLOCK --"
        } else if line {
            "-- VISUAL LINE --"
        } else {
            "-- VISUAL --"
        });
    }

    /// `gi`: jump back to the last Insert position and enter Insert there.
    fn vim_resume_insert(&mut self) {
        if let Some((row, col)) = self.vim_last_insert_pos
            && !self.editor.lines.is_empty()
        {
            let row = row.min(self.editor.lines.len() - 1);
            let len = self.vim_line_len(row);
            self.editor.cursor_row = row;
            self.editor.cursor_col = col.min(len);
        }
        self.editor.clear_selection();
        self.editor.collapse_carets();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.vim_block_anchor = None;
        self.vim_block_head = None;
        self.vim_block_editor = None;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.vim.enter_insert_mode();
        self.status = String::from("-- INSERT --");
    }

    /// Put one Insert caret on every row of the block: `I`/`c` start at the
    /// block's left column, `A` after its right column (both clamped to the
    /// row's length). The top row becomes the primary caret.
    fn vim_block_set_insert_carets(
        &mut self,
        top: usize,
        bottom: usize,
        left: usize,
        right: usize,
        at_end: bool,
    ) {
        if self.editor.lines.is_empty() {
            return;
        }
        let last = self.editor.lines.len() - 1;
        let top = top.min(last);
        let bottom = bottom.min(last).max(top);
        let targets: Vec<(usize, usize)> = (top..=bottom)
            .map(|r| {
                let len = self.vim_line_len(r);
                let col = if at_end {
                    (right + 1).min(len)
                } else {
                    left.min(len)
                };
                (r, col)
            })
            .collect();
        self.editor.clear_selection();
        self.editor.carets.clear();
        let Some(&(first_row, first_col)) = targets.first() else {
            return;
        };
        self.editor.cursor_row = first_row;
        self.editor.cursor_col = first_col;
        for &(r, col) in &targets[1..] {
            self.editor
                .carets
                .push(crate::widgets::editor::EditorSelection::new(r, col));
        }
        self.vim_block_insert = true;
        // 块插入的多光标同样属于当前标签：离开/关闭它时让
        // `vim_drop_block_editor` 能登记到 `vim_block_dirty`，切回时精准
        // 折叠该标签的多光标，而不是无条件清掉别的文本标签的选区。
        self.vim_block_editor = self.vim_editor_identity();
    }

    /// `d`/`x`/`y`/`c` over a Visual Block rectangle. The block's text is
    /// captured as `RegisterKind::Blockwise`; `c` leaves a multi-caret Insert
    /// at the block's left column on every spanned row.
    fn vim_visual_block_operate(&mut self, op: crate::vim::Op) {
        use crate::vim::Op;
        use crate::vim_registers::RegisterKind;
        let Some((top, bottom, left, right)) = self.vim_block_rect_from_fields() else {
            self.vim_clear_visual_block();
            return;
        };
        match op {
            Op::Yank => {
                let text = self.editor.vim_block_text(top, bottom, left, right);
                self.vim_clear_visual_block();
                self.vim_store_register(Op::Yank, &text, RegisterKind::Blockwise);
                self.editor.cursor_row = top;
                self.editor.cursor_col = left.min(self.vim_line_len(top).saturating_sub(1));
                self.vim_clamp_normal_col();
                self.status.clear();
            }
            Op::Delete => {
                let text = self.editor.vim_block_delete(top, bottom, left, right);
                self.vim_clear_visual_block();
                self.vim_store_register(Op::Delete, &text, RegisterKind::Blockwise);
                self.editor.cursor_row = top;
                self.editor.cursor_col = left.min(self.vim_line_len(top).saturating_sub(1));
                self.vim_clamp_normal_col();
                self.status.clear();
            }
            Op::Change => {
                let text = self.editor.vim_block_delete(top, bottom, left, right);
                self.vim_clear_visual_block();
                self.vim_store_register(Op::Change, &text, RegisterKind::Blockwise);
                self.vim_block_set_insert_carets(top, bottom, left, right, false);
                self.vim.enter_insert_mode();
                self.status = String::from("-- INSERT --");
            }
        }
    }

    /// The row range a visual selection covers, inclusive: linewise visual
    /// uses the anchor and caret rows, charwise visual maps its half-open
    /// character range to the touched rows.
    fn vim_visual_row_range(&self) -> Option<(usize, usize)> {
        let sel = self.editor.selection?;
        let ((sr, sc), (er, ec)) = sel.normalised();
        if self.vim_visual_line {
            return Some((sr, er));
        }
        if (sr, sc) >= (er, ec) {
            return if sr == er { Some((sr, sr)) } else { None };
        }
        let last = if er > sr && ec == 0 { er - 1 } else { er };
        Some((sr, last.min(self.editor.lines.len().saturating_sub(1))))
    }

    fn vim_visual_indent(&mut self, dedent: bool, count: usize) {
        if self.vim_visual_block {
            let rows = self
                .vim_block_rect_from_fields()
                .map(|(top, bottom, ..)| (top, bottom));
            self.vim_clear_visual_block();
            if let Some((first, last)) = rows {
                self.vim_indent_rows(first, last, dedent, count.max(1));
            }
            return;
        }
        let rows = self.vim_visual_row_range();
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        let Some((first, last)) = rows else {
            return;
        };
        self.vim_indent_rows(first, last, dedent, count.max(1));
    }

    fn vim_visual_case(&mut self, kind: crate::vim::CaseKind) {
        if self.vim_visual_block {
            let rect = self.vim_block_rect_from_fields();
            self.vim_clear_visual_block();
            if let Some((top, bottom, left, right)) = rect {
                if !self.vim_replaying_change {
                    self.end_vim_undo_groups();
                    self.editor.begin_undo_group();
                }
                for row in top..=bottom {
                    let len = self.vim_line_len(row);
                    let start = (row, left.min(len));
                    let end = (row, (right + 1).min(len));
                    if start < end {
                        self.vim_apply_case_span(kind, VimSpan::Chars { start, end });
                    }
                }
                if !self.vim_replaying_change {
                    self.end_vim_undo_groups();
                }
                self.vim_clamp_normal_col();
            }
            self.status.clear();
            return;
        }
        let span = self.vim_visual_char_span();
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        if let Some(span) = span {
            self.vim_apply_case_span(kind, span);
        } else {
            self.status.clear();
        }
    }

    fn vim_visual_comment(&mut self) {
        if self.vim_visual_block {
            let rows = self
                .vim_block_rect_from_fields()
                .map(|(top, bottom, ..)| (top, bottom));
            self.vim_clear_visual_block();
            if let Some((first, last)) = rows {
                self.vim_apply_comment_rows(first, last);
            } else {
                self.status.clear();
            }
            return;
        }
        let rows = self.vim_visual_row_range();
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        if let Some((first, last)) = rows {
            self.vim_apply_comment_rows(first, last);
        } else {
            self.status.clear();
        }
    }

    fn vim_visual_char_span(&self) -> Option<VimSpan> {
        let sel = self.editor.selection?;
        let ((sr, sc), (er, ec)) = sel.normalised();
        if (sr, sc) >= (er, ec) {
            return None;
        }
        Some(VimSpan::Chars {
            start: (sr, sc),
            end: (er, ec),
        })
    }

    fn vim_visual_textobject(&mut self, obj: crate::vim::TextObject, count: usize) {
        if self.vim_visual_block {
            self.vim_clear_visual_block();
        }
        let Some(span) = self.vim_text_object_span(obj, count) else {
            return;
        };
        let current = (self.editor.cursor_row, self.editor.cursor_col);
        match span {
            VimSpan::Lines { first, last } => {
                self.vim_visual_line = true;
                self.vim_visual_block = false;
                self.vim.set_visual_anchor(first, 0);
                self.editor.cursor_row = last;
                self.editor.cursor_col = 0;
                let _ = current;
                self.vim_sync_visual_selection();
            }
            VimSpan::Chars { start, end } => {
                if start >= end {
                    return;
                }
                let prev = if end.1 > 0 {
                    (end.0, end.1 - 1)
                } else if end.0 > 0 {
                    (end.0 - 1, self.vim_line_len(end.0 - 1).saturating_sub(1))
                } else {
                    return;
                };
                self.vim_visual_line = false;
                self.vim_visual_block = false;
                self.vim.set_visual_anchor(start.0, start.1);
                self.editor.cursor_row = prev.0;
                self.editor.cursor_col = prev.1;
                self.vim_sync_visual_selection();
            }
        }
    }

    fn vim_visual_swap_ends(&mut self) {
        let Some(anchor) = self.vim.visual_anchor() else {
            return;
        };
        let cursor = if self.vim_visual_block {
            self.vim_block_head
                .unwrap_or((self.editor.cursor_row, self.editor.cursor_col))
        } else {
            (self.editor.cursor_row, self.editor.cursor_col)
        };
        self.editor.cursor_row = anchor.0;
        self.editor.cursor_col = anchor.1;
        self.vim.set_visual_anchor(cursor.0, cursor.1);
        self.vim_sync_visual_selection();
    }

    fn vim_visual_paste(&mut self, at: crate::vim::PasteAt) {
        use crate::vim::PasteAt;
        use crate::vim_registers::{RegisterEntry, RegisterKind};
        let reg = self.vim_current_register;
        let entry = match self.vim_register_for_paste(reg) {
            Ok(entry) => entry,
            Err(message) => {
                self.status = String::from(message);
                return;
            }
        };
        let mirror = self.applied_settings.vim.use_system_clipboard;
        let own_group = !self.vim_replaying_change;
        if own_group {
            self.end_vim_undo_groups();
            self.editor.begin_undo_group();
        }
        if self.vim_visual_block {
            let rect = self.vim_block_rect_from_fields();
            self.vim_clear_visual_block();
            let Some((top, bottom, left, right)) = rect else {
                if own_group {
                    self.end_vim_undo_groups();
                }
                return;
            };
            let deleted = self.editor.vim_block_delete(top, bottom, left, right);
            if at == PasteAt::After && !deleted.is_empty() {
                if let Some(sync) = self.vim_registers.record_delete(
                    None,
                    RegisterEntry::new(deleted, RegisterKind::Blockwise),
                    mirror,
                ) {
                    self.copy_where_pasted(&sync.text);
                }
            }
            self.editor.cursor_row = top;
            self.editor.cursor_col = left.min(self.vim_line_len(top));
            match entry.kind {
                RegisterKind::Linewise => {
                    let body = entry.text.strip_suffix('\n').unwrap_or(&entry.text);
                    self.editor.cursor_col = 0;
                    self.editor.insert_str(&format!("{body}\n"));
                    self.editor.cursor_row = top;
                    self.editor.cursor_col = self.vim_first_non_blank(top);
                }
                _ => {
                    self.editor.vim_block_put(top, left, &entry.text);
                    self.editor.cursor_row = top;
                    self.editor.cursor_col = left;
                }
            }
            if own_group {
                self.end_vim_undo_groups();
            }
            self.vim_clamp_normal_col();
            self.status = String::from("Pasted");
            return;
        }
        if self.vim_visual_line {
            let rows = self.vim_visual_row_range();
            self.editor.clear_selection();
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            let Some((first, last)) = rows else {
                if own_group {
                    self.end_vim_undo_groups();
                }
                return;
            };
            let total_before = self.editor.lines.len();
            let count = last.saturating_sub(first) + 1;
            self.editor.cursor_row = first;
            let deleted = self.editor.delete_lines(count);
            if at == PasteAt::After && !deleted.is_empty() {
                if let Some(sync) = self.vim_registers.record_delete(
                    None,
                    RegisterEntry::new(deleted, RegisterKind::Linewise),
                    mirror,
                ) {
                    self.copy_where_pasted(&sync.text);
                }
            }
            let body = entry.text.strip_suffix('\n').unwrap_or(&entry.text);
            if count >= total_before {
                self.editor.cursor_row = 0;
                self.editor.cursor_col = 0;
                self.editor.insert_str(body);
                self.editor.cursor_row = 0;
            } else if first >= self.editor.lines.len() {
                let prev = self.editor.lines.len().saturating_sub(1);
                self.editor.cursor_row = prev;
                self.editor.cursor_col = self.vim_line_len(prev);
                self.editor.insert_str(&format!("\n{body}"));
                self.editor.cursor_row = prev + 1;
            } else {
                self.editor.cursor_row = first;
                self.editor.cursor_col = 0;
                self.editor.insert_str(&format!("{body}\n"));
                self.editor.cursor_row = first;
            }
            self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            if own_group {
                self.end_vim_undo_groups();
            }
            self.vim_clamp_normal_col();
            self.status = String::from("Pasted");
            return;
        }
        let mut insert_at = (self.editor.cursor_row, self.editor.cursor_col);
        if let Some(sel) = self.editor.selection {
            let ((sr, sc), (er, ec)) = sel.normalised();
            if (sr, sc) < (er, ec) {
                self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                    anchor: (sr, sc),
                    head: (er, ec),
                });
                let deleted = self.editor.selection_text();
                self.editor.delete_selection();
                if at == PasteAt::After && !deleted.is_empty() {
                    if let Some(sync) = self.vim_registers.record_delete(
                        None,
                        RegisterEntry::new(deleted, RegisterKind::Charwise),
                        mirror,
                    ) {
                        self.copy_where_pasted(&sync.text);
                    }
                }
                insert_at = (sr, sc);
            }
        }
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.editor.cursor_row = insert_at.0.min(self.editor.lines.len().saturating_sub(1));
        self.editor.cursor_col = insert_at.1.min(self.vim_line_len(self.editor.cursor_row));
        match entry.kind {
            RegisterKind::Linewise => {
                let body = entry.text.strip_suffix('\n').unwrap_or(&entry.text);
                let row = self.editor.cursor_row;
                let col = self.editor.cursor_col;
                let len = self.vim_line_len(row);
                if len == 0 {
                    self.editor.insert_str(body);
                    self.editor.cursor_row = row;
                } else if col == 0 {
                    self.editor.insert_str(&format!("{body}\n"));
                    self.editor.cursor_row = row;
                } else if col >= len {
                    self.editor.insert_str(&format!("\n{body}"));
                    self.editor.cursor_row = row + 1;
                } else {
                    self.editor.insert_str(&format!("\n{body}\n"));
                    self.editor.cursor_row = row + 1;
                }
                self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            }
            RegisterKind::Charwise => {
                self.editor.insert_str(&entry.text);
                if !entry.text.is_empty() && self.editor.cursor_col > 0 {
                    self.editor.cursor_col = self
                        .editor
                        .prev_grapheme_col_at(self.editor.cursor_row, self.editor.cursor_col);
                }
            }
            RegisterKind::Blockwise => {
                let (row, col) = (self.editor.cursor_row, self.editor.cursor_col);
                self.editor.vim_block_put(row, col, &entry.text);
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
            }
        }
        if own_group {
            self.end_vim_undo_groups();
        }
        self.vim_clamp_normal_col();
        self.status = String::from("Pasted");
    }

    fn vim_visual_insert(&mut self, at_end: bool) {
        if self.vim_visual_block {
            let rect = self.vim_block_rect_from_fields();
            self.vim_clear_visual_block();
            if let Some((top, bottom, left, right)) = rect {
                self.vim_block_set_insert_carets(top, bottom, left, right, at_end);
            }
            self.overwrite_mode = false;
            self.editor.overwrite = false;
            self.status = String::from("-- INSERT --");
            return;
        }
        let sel = self.editor.selection;
        let cursor = if let Some(sel) = sel {
            if self.vim_visual_line {
                let ((sr, _), (er, _)) = sel.normalised();
                if at_end {
                    (er, self.vim_line_len(er))
                } else {
                    (sr, self.vim_first_non_blank(sr))
                }
            } else {
                let ((sr, sc), (er, ec)) = sel.normalised();
                if at_end {
                    if er > sr && ec == 0 {
                        (er - 1, self.vim_line_len(er - 1))
                    } else {
                        (er, ec)
                    }
                } else {
                    (sr, sc)
                }
            }
        } else {
            (self.editor.cursor_row, self.editor.cursor_col)
        };
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.editor.cursor_row = cursor.0;
        self.editor.cursor_col = cursor.1;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.status = String::from("-- INSERT --");
    }

    fn vim_visual_replace_char(&mut self, ch: char) {
        if self.vim_visual_block {
            let rect = self.vim_block_rect_from_fields();
            self.vim_clear_visual_block();
            if let Some((top, bottom, left, right)) = rect {
                self.editor.vim_block_replace(top, bottom, left, right, ch);
                self.editor.cursor_row = top;
                self.editor.cursor_col = left.min(self.vim_line_len(top).saturating_sub(1));
                self.vim_clamp_normal_col();
            }
            self.status.clear();
            return;
        }
        let Some(sel) = self.editor.selection else {
            return;
        };
        let ((sr, sc), (er, ec)) = sel.normalised();
        self.editor.clear_selection();
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        if (sr, sc) < (er, ec) {
            self.editor.vim_replace_range_with((sr, sc), (er, ec), ch);
            self.editor.cursor_row = sr;
            self.editor.cursor_col = sc;
        }
        self.vim_clamp_normal_col();
        self.status.clear();
    }

    fn vim_target_span(&mut self, target: crate::vim::Target, count: usize) -> Option<VimSpan> {
        use crate::vim::Target;
        match target {
            Target::Lines => {
                let row = self.editor.cursor_row;
                let last = self.editor.lines.len().saturating_sub(1);
                Some(VimSpan::Lines {
                    first: row,
                    last: (row + count.max(1) - 1).min(last),
                })
            }
            Target::Object(obj) => self.vim_text_object_span(obj, count),
            Target::Motion(motion) => {
                if vim_motion_is_linewise(motion) {
                    let (first, last) = self.vim_line_range_for_motion(motion, count);
                    Some(VimSpan::Lines { first, last })
                } else {
                    let start = (self.editor.cursor_row, self.editor.cursor_col);
                    use crate::vim::Motion;
                    match motion {
                        Motion::Find(kind, ch) => {
                            self.vim_last_find = Some((kind, ch));
                            if !self.vim_find_char(kind, ch, count) {
                                self.editor.cursor_row = start.0;
                                self.editor.cursor_col = start.1;
                                return None;
                            }
                        }
                        Motion::RepeatFind => {
                            let (kind, ch) = self.vim_last_find?;
                            if !self.vim_find_char(kind, ch, count) {
                                self.editor.cursor_row = start.0;
                                self.editor.cursor_col = start.1;
                                return None;
                            }
                        }
                        Motion::RepeatFindRev => {
                            let (kind, ch) = self.vim_last_find?;
                            if !self.vim_find_char(reverse_find(kind), ch, count) {
                                self.editor.cursor_row = start.0;
                                self.editor.cursor_col = start.1;
                                return None;
                            }
                        }
                        _ => self.vim_apply_motion_inner(motion, count, true),
                    }
                    let end = (self.editor.cursor_row, self.editor.cursor_col);
                    self.editor.cursor_row = start.0;
                    self.editor.cursor_col = start.1;
                    self.vim_char_span_for_motion(motion, start, end)
                }
            }
        }
    }

    fn vim_span_rows(&self, span: VimSpan) -> Option<(usize, usize)> {
        match span {
            VimSpan::Lines { first, last } => {
                let last = last.min(self.editor.lines.len().saturating_sub(1));
                Some((first.min(last), last))
            }
            VimSpan::Chars { start, end } => {
                if start >= end {
                    return None;
                }
                let last = if end.0 > start.0 && end.1 == 0 {
                    end.0 - 1
                } else {
                    end.0
                };
                Some((start.0, last.min(self.editor.lines.len().saturating_sub(1))))
            }
        }
    }

    fn vim_apply_case_span(&mut self, kind: crate::vim::CaseKind, span: VimSpan) {
        let transform = match kind {
            crate::vim::CaseKind::Lower => crate::widgets::editor::CaseTransform::Lower,
            crate::vim::CaseKind::Upper => crate::widgets::editor::CaseTransform::Upper,
            crate::vim::CaseKind::Toggle => crate::widgets::editor::CaseTransform::Toggle,
        };
        match span {
            VimSpan::Lines { first, last } => {
                let last = last.min(self.editor.lines.len().saturating_sub(1));
                let len = self.vim_line_len(last);
                self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                    anchor: (first, 0),
                    head: (last, len.max(1)),
                });
                self.editor.transform_selection_case(transform);
                self.editor.clear_selection();
                self.editor.cursor_row = first;
                self.editor.cursor_col = self.vim_first_non_blank(first);
            }
            VimSpan::Chars { start, end } => {
                if start >= end {
                    return;
                }
                self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                    anchor: start,
                    head: end,
                });
                self.editor.transform_selection_case(transform);
                self.editor.clear_selection();
                self.editor.cursor_row = start.0;
                self.editor.cursor_col = start.1;
            }
        }
        self.vim_clamp_normal_col();
        self.status.clear();
    }

    fn vim_operate_case(
        &mut self,
        kind: crate::vim::CaseKind,
        target: crate::vim::Target,
        count: usize,
    ) {
        let Some(span) = self.vim_target_span(target, count) else {
            return;
        };
        self.vim_apply_case_span(kind, span);
    }

    fn vim_apply_comment_rows(&mut self, first: usize, last: usize) {
        let last = last.min(self.editor.lines.len().saturating_sub(1));
        let len = self.vim_line_len(last);
        self.editor.selection = Some(crate::widgets::editor::EditorSelection {
            anchor: (first, 0),
            head: (last, len.max(1)),
        });
        if !self.editor.toggle_line_comment() {
            self.status = String::from("No comment syntax for this file");
        }
        self.editor.clear_selection();
        self.editor.cursor_row = first;
        self.editor.cursor_col = self.vim_first_non_blank(first);
        self.vim_clamp_normal_col();
    }

    fn vim_operate_comment(&mut self, target: crate::vim::Target, count: usize) {
        let Some(span) = self.vim_target_span(target, count) else {
            return;
        };
        if let Some((first, last)) = self.vim_span_rows(span) {
            self.vim_apply_comment_rows(first, last);
        }
    }

    fn vim_indent_rows(&mut self, first: usize, last: usize, dedent: bool, times: usize) {
        let last = last.min(self.editor.lines.len().saturating_sub(1));
        let len = self.vim_line_len(last);
        let times = times.max(1);
        let own_group = times > 1 && !self.vim_replaying_change;
        if own_group {
            self.end_vim_undo_groups();
            self.editor.begin_undo_group();
        }
        self.editor.selection = Some(crate::widgets::editor::EditorSelection {
            anchor: (first, 0),
            head: (last, len.max(1)),
        });
        for _ in 0..times {
            if dedent {
                self.editor.dedent_lines();
            } else {
                self.editor.indent_lines();
            }
        }
        if own_group {
            self.end_vim_undo_groups();
        }
        self.editor.clear_selection();
        self.editor.cursor_row = first;
        self.editor.cursor_col = self.vim_first_non_blank(first);
        self.vim_clamp_normal_col();
        self.status.clear();
    }

    fn vim_operate_indent(&mut self, dedent: bool, target: crate::vim::Target, count: usize) {
        let Some(span) = self.vim_target_span(target, count) else {
            return;
        };
        if let Some((first, last)) = self.vim_span_rows(span) {
            self.vim_indent_rows(first, last, dedent, 1);
        }
    }

    fn vim_text_object_span(&self, obj: crate::vim::TextObject, count: usize) -> Option<VimSpan> {
        use crate::vim::TextObject;
        match obj {
            TextObject::InnerWord => self.vim_word_object_span(count, false, true),
            TextObject::AWord => self.vim_word_object_span(count, false, false),
            TextObject::InnerBigWord => self.vim_word_object_span(count, true, true),
            TextObject::ABigWord => self.vim_word_object_span(count, true, false),
            TextObject::InnerQuote(q) => self.vim_quote_span(q, true),
            TextObject::AQuote(q) => self.vim_quote_span(q, false),
            TextObject::InnerParen => self.vim_bracket_span('(', ')', true, count),
            TextObject::AParen => self.vim_bracket_span('(', ')', false, count),
            TextObject::InnerBracket => self.vim_bracket_span('[', ']', true, count),
            TextObject::ABracket => self.vim_bracket_span('[', ']', false, count),
            TextObject::InnerBrace => self.vim_bracket_span('{', '}', true, count),
            TextObject::ABrace => self.vim_bracket_span('{', '}', false, count),
            TextObject::InnerAngle => self.vim_bracket_span('<', '>', true, count),
            TextObject::AAngle => self.vim_bracket_span('<', '>', false, count),
            TextObject::InnerParagraph => self.vim_paragraph_object_span(count, true),
            TextObject::AParagraph => self.vim_paragraph_object_span(count, false),
            TextObject::InnerSentence => self.vim_sentence_object_span(true),
            TextObject::ASentence => self.vim_sentence_object_span(false),
            TextObject::InnerTag => self.vim_tag_object_span(true, count),
            TextObject::ATag => self.vim_tag_object_span(false, count),
        }
    }

    /// `iw`/`aw`/`iW`/`aW` on the current row, treating blank, keyword and
    /// punctuation runs as separate blocks; `count` merges adjacent blocks
    /// the way Vim's counted word objects do.
    fn vim_word_object_span(&self, count: usize, big: bool, inner: bool) -> Option<VimSpan> {
        let row = self.editor.cursor_row;
        let line = self.editor.lines.get(row)?;
        let chars: Vec<char> = line.chars().collect();
        let len = chars.len();
        if len == 0 {
            return None;
        }
        let class_static = |c: char| -> u8 {
            if c.is_whitespace() {
                0
            } else if big || c.is_alphanumeric() || c == '_' {
                1
            } else {
                2
            }
        };
        let class_of = |i: usize| -> u8 { chars.get(i).map_or(0, |&c| class_static(c)) };
        let col = self.editor.cursor_col.min(len - 1);
        let mut blocks: Vec<(usize, usize, u8)> = Vec::new();
        let mut i = 0;
        while i < len {
            let cls = class_of(i);
            let s = i;
            i += 1;
            while i < len && class_of(i) == cls {
                i += 1;
            }
            blocks.push((s, i, cls));
        }
        let k = blocks
            .iter()
            .position(|&(s, e, _)| col >= s && col < e)
            .unwrap_or(blocks.len() - 1);
        let n = count.max(1);
        let (start, end) = if inner {
            let end_idx = (k + n - 1).min(blocks.len() - 1);
            (blocks[k].0, blocks[end_idx].1)
        } else if blocks[k].2 != 0 {
            let mut idx = k;
            let mut end_idx = k;
            let mut taken = 0;
            let mut take_leading = false;
            while taken < n && idx < blocks.len() {
                if blocks[idx].2 == 0 {
                    idx += 1;
                    continue;
                }
                end_idx = idx;
                taken += 1;
                if idx + 1 < blocks.len() && blocks[idx + 1].2 == 0 {
                    end_idx = idx + 1;
                    idx += 2;
                } else {
                    if taken == 1 && idx > 0 && blocks[idx - 1].2 == 0 {
                        take_leading = true;
                    }
                    idx += 1;
                }
            }
            let s = if take_leading {
                blocks[k.saturating_sub(1)].0
            } else {
                blocks[k].0
            };
            (s, blocks[end_idx].1)
        } else {
            let end_idx = (k + 2 * n - 1).min(blocks.len() - 1);
            (blocks[k].0, blocks[end_idx].1)
        };
        if start >= end {
            return None;
        }
        Some(VimSpan::Chars {
            start: (row, start),
            end: (row, end),
        })
    }

    /// `i"`/`a"` and friends: the quoted run containing (or following) the
    /// caret on its line. `a` also takes the whitespace after the closing
    /// quote, as Vim does.
    fn vim_quote_span(&self, q: char, inner: bool) -> Option<VimSpan> {
        let row = self.editor.cursor_row;
        let line = self.editor.lines.get(row)?;
        let chars: Vec<char> = line.chars().collect();
        let col = self.editor.cursor_col;
        let quotes: Vec<usize> = chars
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| {
                if c != q {
                    return None;
                }
                // Skip backslash-escaped quotes (`\"`, `\'`), counting consecutive
                // preceding backslashes so `\\"` is NOT treated as escaped.
                if q != '`' {
                    let backslashes = chars[..i].iter().rev().take_while(|&&b| b == '\\').count();
                    if backslashes % 2 == 1 {
                        return None;
                    }
                }
                Some(i)
            })
            .collect();
        let pairs: Vec<(usize, usize)> = quotes
            .chunks(2)
            .filter(|w| w.len() == 2)
            .map(|w| (w[0], w[1]))
            .collect();
        let pair = pairs
            .iter()
            .copied()
            .find(|&(o, c)| col >= o && col <= c)
            .or_else(|| pairs.iter().copied().find(|&(o, _)| o > col))?;
        let (open, close) = pair;
        if inner {
            Some(VimSpan::Chars {
                start: (row, open + 1),
                end: (row, close),
            })
        } else {
            let mut end = close + 1;
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
            Some(VimSpan::Chars {
                start: (row, open),
                end: (row, end),
            })
        }
    }

    fn vim_flat_chars(&self) -> Vec<(usize, usize, char)> {
        let mut flat = Vec::new();
        for (r, line) in self.editor.lines.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                flat.push((r, c, ch));
            }
            flat.push((r, line.chars().count(), '\n'));
        }
        flat
    }

    /// `i(`/`a(`/`i[`/`i{`/`i<` and their around forms, across lines.
    fn vim_bracket_span(
        &self,
        open: char,
        close: char,
        inner: bool,
        count: usize,
    ) -> Option<VimSpan> {
        let flat = self.vim_flat_chars();
        if flat.is_empty() {
            return None;
        }
        let cursor = (self.editor.cursor_row, self.editor.cursor_col);
        let cursor_idx = flat
            .iter()
            .position(|&(r, c, ch)| (r, c) == cursor && ch != '\n')
            .or_else(|| flat.iter().position(|&(r, c, _)| (r, c) == cursor))?;
        let find_close = |from: usize| -> Option<usize> {
            let mut depth = 0i32;
            for k in from..flat.len() {
                if flat[k].2 == open {
                    depth += 1;
                } else if flat[k].2 == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(k);
                    }
                }
            }
            None
        };
        let find_open_back = |from: usize| -> Option<usize> {
            let mut depth = 0i32;
            for k in (0..from).rev() {
                if flat[k].2 == close {
                    depth += 1;
                } else if flat[k].2 == open {
                    if depth == 0 {
                        return Some(k);
                    }
                    depth -= 1;
                }
            }
            None
        };
        let ch = flat[cursor_idx].2;
        let mut pair: Option<(usize, usize)> = None;
        if ch == open {
            if let Some(ci) = find_close(cursor_idx) {
                pair = Some((cursor_idx, ci));
            }
        } else if ch == close {
            if let Some(oi) = find_open_back(cursor_idx) {
                pair = Some((oi, cursor_idx));
            }
        }
        if pair.is_none() {
            if let Some(oi) = find_open_back(cursor_idx.saturating_add(1)) {
                if let Some(ci) = find_close(oi) {
                    if ci >= cursor_idx {
                        pair = Some((oi, ci));
                    }
                }
            }
        }
        if pair.is_none() {
            for k in cursor_idx + 1..flat.len() {
                if flat[k].2 == open {
                    if let Some(ci) = find_close(k) {
                        pair = Some((k, ci));
                        break;
                    }
                }
            }
        }
        let (mut oi, mut ci) = pair?;
        for _ in 1..count.max(1) {
            let Some(outer) = find_open_back(oi) else {
                break;
            };
            let Some(outer_close) = find_close(outer) else {
                break;
            };
            if outer_close < ci {
                break;
            }
            oi = outer;
            ci = outer_close;
        }
        let pos_of = |i: usize| -> (usize, usize) {
            if i < flat.len() {
                (flat[i].0, flat[i].1)
            } else {
                let last = flat[flat.len() - 1];
                (last.0, last.1 + 1)
            }
        };
        let (start, end) = if inner {
            (pos_of(oi + 1), pos_of(ci))
        } else {
            (pos_of(oi), pos_of(ci + 1))
        };
        if start > end || (!inner && start == end) {
            return None;
        }
        Some(VimSpan::Chars { start, end })
    }

    /// `ip` / `ap`: the paragraph around the caret, made of non-blank (or,
    /// on an empty line, blank) runs; `ap` also takes the adjacent blank
    /// lines.
    fn vim_paragraph_object_span(&self, count: usize, inner: bool) -> Option<VimSpan> {
        let total = self.editor.lines.len();
        if total == 0 {
            return None;
        }
        let row = self.editor.cursor_row.min(total - 1);
        let blank = |r: usize| {
            self.editor
                .lines
                .get(r)
                .is_some_and(|l| l.trim().is_empty())
        };
        let is_blank = blank(row);
        let mut first = row;
        while first > 0 && blank(first - 1) == is_blank {
            first -= 1;
        }
        let mut last = row;
        while last + 1 < total && blank(last + 1) == is_blank {
            last += 1;
        }
        if !is_blank {
            for _ in 1..count.max(1) {
                let mut b = last + 1;
                while b < total && blank(b) {
                    b += 1;
                }
                if b >= total {
                    break;
                }
                let mut e = b;
                while e + 1 < total && !blank(e + 1) {
                    e += 1;
                }
                last = e;
            }
        }
        if inner {
            return Some(VimSpan::Lines { first, last });
        }
        if is_blank {
            let mut b = last + 1;
            while b < total && blank(b) {
                b += 1;
            }
            if b < total {
                let mut e = b;
                while e + 1 < total && !blank(e + 1) {
                    e += 1;
                }
                last = e;
            }
            Some(VimSpan::Lines { first, last })
        } else {
            let mut e = last + 1;
            while e < total && blank(e) {
                e += 1;
            }
            if e > last + 1 {
                last = e - 1;
            } else {
                let mut s = first;
                while s > 0 && blank(s - 1) {
                    s -= 1;
                }
                first = s;
            }
            Some(VimSpan::Lines { first, last })
        }
    }

    /// `is` / `as`: the sentence around the caret. Sentence endings are
    /// `.`, `!`, `?` followed by whitespace or the end of the buffer.
    fn vim_sentence_object_span(&self, inner: bool) -> Option<VimSpan> {
        let flat = self.vim_flat_chars();
        if flat.is_empty() {
            return None;
        }
        let cursor = (self.editor.cursor_row, self.editor.cursor_col);
        let idx = flat
            .iter()
            .position(|&(r, c, _)| (r, c) == cursor)
            .unwrap_or(0);
        let is_end = |ch: char| matches!(ch, '.' | '!' | '?');
        let mut seg_start = 0usize;
        let mut seg_end = flat.len();
        let mut i = 0usize;
        while i < flat.len() {
            if is_end(flat[i].2) && flat.get(i + 1).is_none_or(|&(_, _, n)| n.is_whitespace()) {
                let mut j = i + 1;
                while j < flat.len() && flat[j].2.is_whitespace() {
                    j += 1;
                }
                if idx <= i && idx >= seg_start {
                    seg_end = i + 1;
                    break;
                }
                if idx >= j {
                    seg_start = j;
                } else {
                    seg_end = i + 1;
                    break;
                }
                i = j;
            } else {
                i += 1;
            }
        }
        let mut s_idx = seg_start;
        while s_idx < seg_end && flat[s_idx].2.is_whitespace() {
            s_idx += 1;
        }
        let mut e_idx = seg_end;
        if inner {
            while e_idx > s_idx && flat[e_idx - 1].2.is_whitespace() {
                e_idx -= 1;
            }
        } else {
            while e_idx < flat.len() && flat[e_idx].2.is_whitespace() {
                e_idx += 1;
            }
        }
        if s_idx >= e_idx {
            return None;
        }
        let start = (flat[s_idx].0, flat[s_idx].1);
        let end = if e_idx < flat.len() {
            (flat[e_idx].0, flat[e_idx].1)
        } else {
            let last = flat[flat.len() - 1];
            (last.0, last.1 + 1)
        };
        Some(VimSpan::Chars { start, end })
    }

    /// `it` / `at`: the `count`-th innermost enclosing `<tag>...</tag>` block,
    /// properly tracking nested and sibling tags.
    fn vim_tag_object_span(&self, inner: bool, count: usize) -> Option<VimSpan> {
        let flat = self.vim_flat_chars();
        if flat.is_empty() {
            return None;
        }
        let cursor = (self.editor.cursor_row, self.editor.cursor_col);
        let idx = flat
            .iter()
            .position(|&(r, c, _)| (r, c) == cursor)
            .unwrap_or(0);
        // Scan tags left-to-right with a stack so sibling closed tags and
        // same-name nested tags match their true partner.
        let mut stack: Vec<(usize, usize, String)> = Vec::new();
        let mut pairs: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut i = 0;
        while i < flat.len() {
            if flat[i].2 != '<' {
                i += 1;
                continue;
            }
            let Some(&(_, _, next_ch)) = flat.get(i + 1) else {
                break;
            };
            // Skip comments (`<!-- ... -->`) and directives (`<!...>`, `<?...>`).
            if next_ch == '!' || next_ch == '?' {
                if let Some(end) = (i + 2..flat.len()).find(|&k| flat[k].2 == '>') {
                    i = end + 1;
                    continue;
                }
                break;
            }
            let closing = next_ch == '/';
            let name_start = if closing { i + 2 } else { i + 1 };
            let mut j = name_start;
            let mut name = String::new();
            while j < flat.len() {
                let c = flat[j].2;
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.') {
                    name.push(c.to_ascii_lowercase());
                    j += 1;
                } else {
                    break;
                }
            }
            if name.is_empty() {
                i += 1;
                continue;
            }
            // Find the closing `>` of this tag (respecting quotes inside attrs).
            let mut quote: Option<char> = None;
            let mut gt = None;
            let mut k = j;
            while k < flat.len() {
                let c = flat[k].2;
                if let Some(q) = quote {
                    if c == q {
                        quote = None;
                    }
                } else if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c == '>' {
                    gt = Some(k);
                    break;
                }
                k += 1;
            }
            let Some(gt) = gt else {
                break;
            };
            let tag_end = gt + 1;
            let self_closing = !closing
                && (j..gt)
                    .rev()
                    .find(|&p| !flat[p].2.is_whitespace())
                    .is_some_and(|p| flat[p].2 == '/');
            if closing {
                if let Some(pos) = stack.iter().rposition(|(_, _, n)| n == &name) {
                    let (open_start, open_end, _) = stack[pos].clone();
                    stack.truncate(pos);
                    pairs.push((open_start, open_end, i, tag_end));
                }
            } else if !self_closing {
                stack.push((i, tag_end, name));
            }
            i = tag_end;
        }
        let mut enclosing: Vec<(usize, usize, usize, usize)> = pairs
            .into_iter()
            .filter(|&(os, _, _, ce)| os <= idx && idx < ce)
            .collect();
        // Sort innermost first (smallest outer span, then largest open_start).
        enclosing.sort_by_key(|&(os, _, _, ce)| (ce - os, std::cmp::Reverse(os)));
        let &(open_start, open_end, close_start, close_end) =
            enclosing.get(count.max(1) - 1).or_else(|| enclosing.last())?;
        let pos_of = |p: usize| -> (usize, usize) {
            if p < flat.len() {
                (flat[p].0, flat[p].1)
            } else {
                let last = flat[flat.len() - 1];
                (last.0, last.1 + 1)
            }
        };
        let (s_idx, e_idx) = if inner {
            (open_end, close_start)
        } else {
            (open_start, close_end)
        };
        if s_idx > e_idx || (!inner && s_idx == e_idx) {
            return None;
        }
        Some(VimSpan::Chars {
            start: pos_of(s_idx),
            end: pos_of(e_idx),
        })
    }

    pub(super) fn vim_search_word(
        &mut self,
        dir: crate::vim::SearchDir,
        whole: bool,
        count: usize,
        op: Option<crate::vim::Op>,
    ) {
        let row = self.editor.cursor_row;
        let col = self.editor.cursor_col;
        let Some(word) = self.editor.word_string_at(row, col) else {
            self.status = String::from("No word under cursor");
            return;
        };
        let pattern = if whole { format!("\\<{word}\\>") } else { word };
        self.vim.set_last_search(dir, pattern.clone());
        self.vim_search(dir, &pattern, count, op);
    }

    pub(super) fn vim_page(&mut self, motion: crate::vim::PageMove) {
        use crate::vim::PageMove;
        let cmd = match motion {
            PageMove::PageUp => PageCommand::PageUp,
            PageMove::PageDown => PageCommand::PageDown,
            PageMove::HalfPageUp => PageCommand::HalfPageUp,
            PageMove::HalfPageDown => PageCommand::HalfPageDown,
            PageMove::ScrollLineUp => PageCommand::ScrollLineUp,
            PageMove::ScrollLineDown => PageCommand::ScrollLineDown,
            PageMove::RevealCenter => PageCommand::RevealCenter,
            PageMove::RevealTop => PageCommand::RevealTop,
            PageMove::RevealBottom => PageCommand::RevealBottom,
        };
        self.run_page_command(cmd, false);
    }

    pub(super) fn vim_show_info(&mut self) {
        let path = self
            .editor
            .path
            .as_deref()
            .map(|p| self.status_path(p))
            .unwrap_or_else(|| String::from("[No Name]"));
        let total = self.editor.lines.len().max(1);
        let line = (self.editor.cursor_row + 1).min(total);
        let pct = if total <= 1 {
            100
        } else {
            (line * 100) / total
        };
        self.status = format!("\"{path}\" {line}/{total} {pct}%");
    }

    pub(super) fn vim_open_link(&mut self) {
        let row = self.editor.cursor_row;
        let col = self.editor.cursor_col;
        if let Some(target) = self.editor.document_link_at(row, col) {
            let target = target.to_string();
            self.open_document_link(&target);
            return;
        }
        // Fall back to scanning the text around the caret for a URL.
        let line = self.editor.lines.get(row).cloned().unwrap_or_default();
        let chars: Vec<char> = line.chars().collect();
        let mut start = col.min(chars.len().saturating_sub(1));
        let is_url_char = |c: char| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '\'' | ','
                )
        };
        if chars.get(start).is_some_and(|&c| is_url_char(c)) {
            while start > 0 && is_url_char(chars[start - 1]) {
                start -= 1;
            }
            let mut end = start;
            while end < chars.len() && is_url_char(chars[end]) {
                end += 1;
            }
            let url: String = chars[start..end].iter().collect();
            if url.starts_with("http://") || url.starts_with("https://") {
                self.open_url_for_user(&url);
                return;
            }
        }
        self.status = String::from("No link under cursor");
    }

    pub(super) fn vim_open_file_under_cursor(&mut self, _force: bool) {
        let row = self.editor.cursor_row;
        let col = self.editor.cursor_col;
        let line = self.editor.lines.get(row).cloned().unwrap_or_default();
        let chars: Vec<char> = line.chars().collect();
        let is_path_char = |c: char| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '\'' | ',' | ';' | '`'
                )
        };
        let Some(token) = (!chars.is_empty()).then(|| {
            let mut start = col.min(chars.len() - 1);
            if !is_path_char(chars[start]) {
                return None;
            }
            while start > 0 && is_path_char(chars[start - 1]) {
                start -= 1;
            }
            let mut end = start;
            while end < chars.len() && is_path_char(chars[end]) {
                end += 1;
            }
            let raw: String = chars[start..end].iter().collect();
            let trimmed = raw.trim_end_matches([':', '.']).to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        }).flatten() else {
            self.status = String::from("No file name under cursor");
            return;
        };
        let mut parts = token.splitn(3, ':');
        let path_part = parts.next().unwrap_or("");
        let line = parts
            .next()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        let col_part = parts
            .next()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        let raw = std::path::PathBuf::from(path_part);
        let mut candidates = Vec::new();
        if raw.is_absolute() {
            candidates.push(raw.clone());
        } else {
            if let Some(parent) = self.editor.path.as_deref().and_then(|p| p.parent()) {
                candidates.push(parent.join(&raw));
            }
            candidates.push(self.workspace_root().join(&raw));
            candidates.push(raw.clone());
        }
        let Some(path) = candidates.into_iter().find(|p| p.exists()) else {
            self.status = format!("File not found: {path_part}");
            return;
        };
        let from = self.current_nav_loc();
        match self.editor.open_pinned(&path) {
            Ok(()) => {
                if let Some(loc) = from {
                    self.nav.record(loc);
                }
                self.sync_open_file_poll_mtime();
                self.focus_pane(Pane::Editor);
                self.editor.cursor_row = line.saturating_sub(1);
                self.editor.cursor_col = col_part.saturating_sub(1);
                self.vim_clamp_normal_col();
                self.editor.ensure_cursor_col_visible();
                self.status = format!("Opened {}", self.status_path(&path));
            }
            Err(e) => self.status = format!("Open failed: {e}"),
        }
    }

    /// Select tab `idx` in the focused editor group, refresh the open-file
    /// poll baseline and report `Tab N` in the status line.
    /// 切到 `idx` 之前，如果目标是 COMMITS 非文本视图且不是当前标签，先按
    /// 离开文本标签的规则清掉 Vim Insert / Replace / Visual / command 临态
    /// （发 Esc），避免文本标签的 Vim 状态带到提交图。目标已是活动标签或
    /// 文本标签时不动。
    pub(super) fn prepare_select_editor_tab(&mut self, idx: usize) {
        let target_is_graph = self
            .editor
            .editors
            .get(idx)
            .is_some_and(|ed| ed.commit_graph_view);
        if target_is_graph && self.editor.active_index() != idx {
            self.leave_editor_tab(true);
        }
    }

    /// 选中 `idx` 标签并按统一顺序完成切换：先准备（离开文本标签时清 Vim
    /// 临态），选中后清掉 COMMITS 成为活动页时残留的文本查找栏/补全等临态，
    /// 再同步打开文件的轮询基线。不写状态栏；`select_editor_tab` 在此之上
    /// 加 `Tab N` 文案。
    pub(super) fn activate_editor_tab(&mut self, idx: usize) -> bool {
        self.prepare_select_editor_tab(idx);
        if !self.editor.select(idx) {
            return false;
        }
        // 切回文本标签时立即消费之前记下的非活动标签 Vim 临态（如块插入
        // 多光标），不必等下一次编辑器按键。
        if self.vim.enabled && !self.editor.commit_graph_view {
            self.vim_normalize_for_current_view();
        }
        self.settle_text_editor_transients_for_graph();
        self.sync_open_file_poll_mtime();
        true
    }

    fn select_editor_tab(&mut self, idx: usize) -> bool {
        if !self.activate_editor_tab(idx) {
            return false;
        }
        self.status = format!("Tab {}", idx + 1);
        true
    }

    /// The next / previous open tab in the focused group, wrapping at both
    /// ends; `None` only when the group has no tabs at all.
    fn stepped_tab_index(&self, forward: bool) -> Option<usize> {
        let count = self.editor.tab_count();
        if count == 0 {
            return None;
        }
        let active = self.editor.active_index();
        Some(if forward {
            (active + 1) % count
        } else {
            (active + count - 1) % count
        })
    }

    fn vim_switch_tab(&mut self, idx: usize) {
        let count = self.editor.tab_count();
        if count == 0 {
            return;
        }
        let old = self.editor.path.clone();
        let idx = idx % count;
        if self.select_editor_tab(idx) {
            if old != self.editor.path {
                if let Some(old) = old {
                    self.vim_alternate_path = Some(old);
                }
            }
            self.focus_pane(Pane::Editor);
        }
    }

    /// Drop the transient edit state that belongs to the outgoing tab before
    /// another tab takes the caret: the completion popup and its pending
    /// request, parameter hints, a live snippet session, and a Vim Insert /
    /// Replace / Visual / command state (via its Esc) so the `.` record, undo
    /// group and command line stay on the file they were typed in. With no
    /// other tab to switch to, leave the Vim mode as it is.
    pub(super) fn leave_editor_tab(&mut self, switching: bool) {
        self.dismiss_completion_popup();
        self.dismiss_signature_help();
        if self.editor.snippet_active() {
            self.editor.cancel_snippet();
        }
        if switching
            && self.vim.enabled
            && (self.vim.mode() != crate::vim::VimMode::Normal || self.vim.has_pending())
        {
            let _ = self.vim_feed_editor_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        }
    }

    /// 活动编辑器标签切到 COMMITS 非文本视图后，清掉文本标签可能遗留的
    /// 查找栏、补全/参数提示与片段会话：否则查找栏会盖在 COMMITS 图上，
    /// 且 `handle_editor_key` 会先把按键交给查找栏而不是提交图。
    pub(super) fn settle_text_editor_transients_for_graph(&mut self) {
        if !self.editor.commit_graph_view {
            return;
        }
        self.close_editor_find();
        self.dismiss_completion_popup();
        self.dismiss_signature_help();
        if self.editor.snippet_active() {
            self.editor.cancel_snippet();
        }
        // COMMITS 是非文本视图：无条件归一化 Vim 状态（Vim 已关闭时也清掉
        // 可能残留的 `:s///c` 确认等临态），覆盖切换与关闭标签的所有入口。
        self.vim_normalize_for_current_view();
    }

    /// `Alt+J` / `Alt+K`: switch to the next / previous open editor tab in
    /// the focused group, wrapping at the ends. A right-click menu open over
    /// the editor keeps these chords for its own highlight navigation.
    pub(super) fn switch_editor_tab(&mut self, forward: bool) {
        let switching = self.editor.tab_count() > 1;
        self.leave_editor_tab(switching);
        if !switching {
            return;
        }
        let Some(idx) = self.stepped_tab_index(forward) else {
            return;
        };
        if self.select_editor_tab(idx) {
            self.focus_pane(Pane::Editor);
        }
    }

    pub(super) fn vim_next_tab(&mut self) {
        if let Some(idx) = self.stepped_tab_index(true) {
            self.vim_switch_tab(idx);
        }
    }

    pub(super) fn vim_prev_tab(&mut self) {
        if let Some(idx) = self.stepped_tab_index(false) {
            self.vim_switch_tab(idx);
        }
    }

    pub(super) fn vim_goto_tab(&mut self, one_based: usize) {
        let count = self.editor.tab_count();
        if count == 0 || one_based == 0 {
            return;
        }
        self.vim_switch_tab(one_based - 1);
    }

    /// `]]` / `[[`: jump to the next / previous top-level `{` at column 0
    /// (or file end / start when none lies in that direction).
    fn vim_section_jump(&mut self, forward: bool) -> bool {
        let total = self.editor.lines.len();
        if total == 0 {
            return false;
        }
        let before = (self.editor.cursor_row, self.editor.cursor_col);
        if forward {
            let found = (self.editor.cursor_row + 1..total)
                .find(|&r| self.editor.lines[r].starts_with('{'))
                .unwrap_or(total - 1);
            self.editor.cursor_row = found;
            self.editor.cursor_col = 0;
        } else {
            let found = (0..self.editor.cursor_row)
                .rev()
                .find(|&r| self.editor.lines[r].starts_with('{'))
                .unwrap_or(0);
            self.editor.cursor_row = found;
            self.editor.cursor_col = 0;
        }
        (self.editor.cursor_row, self.editor.cursor_col) != before
    }

    /// `[(` / `])` / `[{` / `]}`: jump to the enclosing unmatched opening
    /// delimiter backward or closing delimiter forward.
    fn vim_unmatched_delimiter_jump(&mut self, open: char, close: char, forward: bool) -> bool {
        let flat = self.vim_flat_chars();
        if flat.is_empty() {
            return false;
        }
        let cursor = (self.editor.cursor_row, self.editor.cursor_col);
        let Some(cursor_idx) = flat
            .iter()
            .position(|&(r, c, ch)| (r, c) == cursor && ch != '\n')
            .or_else(|| flat.iter().position(|&(r, c, _)| (r, c) == cursor))
        else {
            return false;
        };
        let target = if forward {
            let mut depth = 0i32;
            let mut hit = None;
            for (k, &(_, _, ch)) in flat.iter().enumerate().skip(cursor_idx + 1) {
                if ch == open {
                    depth += 1;
                } else if ch == close {
                    if depth == 0 {
                        hit = Some(k);
                        break;
                    }
                    depth -= 1;
                }
            }
            hit
        } else {
            let mut depth = 0i32;
            let mut hit = None;
            for k in (0..cursor_idx).rev() {
                let ch = flat[k].2;
                if ch == close {
                    depth += 1;
                } else if ch == open {
                    if depth == 0 {
                        hit = Some(k);
                        break;
                    }
                    depth -= 1;
                }
            }
            hit
        };
        let Some(idx) = target else {
            return false;
        };
        self.editor.cursor_row = flat[idx].0;
        self.editor.cursor_col = flat[idx].1;
        true
    }

    /// 切换编辑区分屏焦点：离开旧分屏前先结束旧标签的 Vim Insert/Visual
    /// 临态并收口撤销组（避免块插入多光标留在旧分屏），聚焦目标分屏后在
    /// COMMITS 接管时清理查找栏/补全/Vim 临态，并立即消费切回文本标签时
    /// 记下的块多光标。各分屏焦点切换入口共用。
    pub(super) fn refocus_editor_group(&mut self, target: usize) {
        self.leave_editor_tab(true);
        let current = std::mem::take(&mut self.editor);
        self.editor = self.editor_layout.refocus_to_dfs(current, target);
        self.sync_symbol_views();
        self.focus_pane(Pane::Editor);
        if self.vim.enabled && !self.editor.commit_graph_view {
            self.vim_normalize_for_current_view();
        }
        self.settle_text_editor_transients_for_graph();
        self.sync_run_debug_if_file_changed();
    }

    /// `Ctrl+w h/j/k/l`: focus the spatially adjacent editor split in `dir`,
    /// falling back to the adjacent workbench pane (sidebar, editor, bottom
    /// panel) when no split lies that way.
    pub(super) fn vim_focus_group_dir(&mut self, dir: crate::app::editor_layout::Dir) {
        if self.editor_layout.is_split() {
            let synth = ratatui::layout::Rect::new(0, 0, 10_000, 10_000);
            if let Some(target) = self.editor_layout.neighbor_leaf_in_dir(synth, 1, dir) {
                self.refocus_editor_group(target);
                return;
            }
        }
        self.vim_focus_pane_dir(dir);
    }

    /// `Ctrl+w h/j/k/l` outside the editor split grid: focus the workbench
    /// pane adjacent to the focused one in `dir`, judged from the last
    /// rendered pane rects. Used from the sidebar, the bottom panel (including
    /// the live shell) and the editor at its outer edge.
    pub(super) fn vim_focus_pane_dir(&mut self, dir: crate::app::editor_layout::Dir) {
        let Some(current) = self.focused_pane_rect() else {
            return;
        };
        let mut best: Option<(Pane, u16, u16)> = None;
        for candidate in [Pane::Editor, Pane::Tree, Pane::Terminal] {
            if candidate == self.focus {
                continue;
            }
            let Some(rect) = self.pane_rect(candidate) else {
                continue;
            };
            let Some((overlap, gap)) = pane_dir_metric(current, rect, dir) else {
                continue;
            };
            if overlap == 0 {
                continue;
            }
            let better = match best {
                None => true,
                Some((_, best_overlap, best_gap)) => {
                    overlap > best_overlap || (overlap == best_overlap && gap < best_gap)
                }
            };
            if better {
                best = Some((candidate, overlap, gap));
            }
        }
        if let Some((target, _, _)) = best {
            self.focus_pane(target);
        }
    }

    /// `Ctrl+w w` / `Ctrl+w W`: cycle focus forward or backward across splits.
    pub(super) fn vim_cycle_group(&mut self, forward: bool) {
        let n = self.editor_layout.leaf_count();
        if n <= 1 {
            return;
        }
        let cur = self.editor_layout.active_dfs_index();
        let next = if forward {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        self.refocus_editor_group(next);
    }

    /// `Ctrl+w o` / `:only`: collapse all other splits, keeping the focused one.
    pub(super) fn vim_close_other_groups(&mut self, force: bool) {
        if !self.editor_layout.is_split() {
            return;
        }
        if !force {
            let has_unsaved = self.editor_layout.inactive_groups().any(|group| {
                group.editors.iter().any(|tab| {
                    tab.dirty
                        && !self.editor.editors.iter().any(|active_tab| {
                            tab.path.is_some() && active_tab.path == tab.path
                        })
                })
            });
            if has_unsaved {
                self.status = String::from("Unsaved changes in other splits: use :only! to force");
                return;
            }
        }
        self.editor_layout = crate::app::editor_layout::EditorLayout::single();
        self.focus_pane(Pane::Editor);
    }

    pub(super) fn vim_alternate_file(&mut self) {
        let Some(path) = self.vim_alternate_path.take() else {
            self.status = String::from("No alternate file");
            return;
        };
        self.vim_alternate_path = self.editor.path.clone();
        if let Some(idx) = self.editor.find_tab_with_path(&path) {
            self.activate_editor_tab(idx);
            self.focus_pane(Pane::Editor);
            return;
        }
        if let Err(e) = self.editor.open_pinned(&path) {
            self.status = format!("Open failed: {e}");
        } else {
            self.sync_open_file_poll_mtime();
            self.focus_pane(Pane::Editor);
            self.status = format!("Opened {}", self.status_path(&path));
        }
    }

    pub(super) fn vim_fold(&mut self, action: crate::vim::FoldAction) {
        use crate::vim::FoldAction;
        let line = self.editor.cursor_row;
        match action {
            FoldAction::Toggle => self.editor.toggle_fold(line),
            FoldAction::Close => self.editor.vim_fold_at_cursor(true),
            FoldAction::Open => self.editor.vim_fold_at_cursor(false),
            FoldAction::CloseRecursive => self.editor.fold_recursively(line),
            FoldAction::OpenRecursive => self.editor.unfold_recursively(line),
            FoldAction::CloseAll => self.editor.fold_all(),
            FoldAction::OpenAll => self.editor.unfold_all(),
        }
    }

    /// Compile a Vim search/substitute pattern with the configured
    /// `vim.ignorecase` / `vim.smartcase` defaults; `force_ignore_case` is the
    /// `:s///i` flag (which also disables `smartcase` for that command).
    pub(super) fn vim_compile_pattern(
        &self,
        pattern: &str,
        force_ignore_case: bool,
    ) -> Result<crate::vim::CompiledVimSearch, String> {
        let ignore = self.applied_settings.vim.ignorecase || force_ignore_case;
        let smart = self.applied_settings.vim.smartcase && !force_ignore_case;
        if !ignore && !smart {
            crate::vim::compile_vim_search(pattern)
        } else {
            crate::vim::compile_vim_search_with(pattern, ignore, smart)
        }
    }

    /// `:s`, `:%s` and `:'<,'>s` over rows `first..=last`.
    fn vim_substitute(&mut self, first: usize, last: usize, spec: &ExSubstitute) {
        let total = self.editor.lines.len();
        if total == 0 {
            return;
        }
        let first = first.min(total - 1);
        let last = last.min(total - 1).max(first);
        let pattern = if spec.pattern.is_empty() {
            match self.vim.last_search_pattern() {
                Some((_, pat)) => pat.to_string(),
                None => {
                    self.status = String::from("No previous search pattern");
                    return;
                }
            }
        } else {
            spec.pattern.clone()
        };
        let compiled = match self.vim_compile_pattern(&pattern, spec.ignore_case) {
            Ok(compiled) => compiled,
            Err(_) => {
                self.status = format!("Invalid pattern: {pattern}");
                return;
            }
        };
        let mut rows: Vec<VimSubstituteRow> = Vec::new();
        for row in first..=last {
            let original = self.editor.lines[row].clone();
            let mut matches = Vec::new();
            for caps in compiled.regex.captures_iter(&original) {
                let Some(m) = caps.get(0) else {
                    continue;
                };
                matches.push((
                    m.start(),
                    m.end(),
                    expand_substitute_replacement(&spec.replacement, &caps),
                ));
                if !spec.global {
                    break;
                }
            }
            if !matches.is_empty() {
                rows.push(VimSubstituteRow {
                    row,
                    original,
                    matches,
                });
            }
        }
        if rows.is_empty() {
            self.status = format!("Pattern not found: {pattern}");
            return;
        }
        if spec.confirm {
            self.vim_confirm_begin(rows);
            return;
        }
        let subs: usize = rows.iter().map(|row| row.matches.len()).sum();
        let lines = rows.len();
        let edits: Vec<(usize, String)> = rows
            .iter()
            .map(|row| (row.row, substitute_line_all(&row.original, &row.matches)))
            .collect();
        let first_changed = edits.first().map(|(row, _)| *row).unwrap_or(first);
        self.editor.vim_replace_rows(&edits);
        self.editor.cursor_row = first_changed.min(self.editor.lines.len().saturating_sub(1));
        self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
        self.vim_clamp_normal_col();
        self.status = format!("{subs} substitution(s) on {lines} line(s)");
    }

    fn vim_confirm_focus_current(&mut self, state: &VimSubstituteConfirm) {
        let Some(row_state) = state.rows.get(state.row) else {
            return;
        };
        let Some(&(byte_start, byte_end, _)) = row_state.matches.get(state.next_match) else {
            return;
        };
        let row = row_state
            .row
            .min(self.editor.lines.len().saturating_sub(1));
        let char_col = row_state.original[..byte_start.min(row_state.original.len())]
            .chars()
            .count();
        let char_len = row_state.original
            [byte_start.min(row_state.original.len())..byte_end.min(row_state.original.len())]
            .chars()
            .count();
        self.editor.cursor_row = row;
        self.editor.cursor_col = char_col;
        self.editor.ensure_cursor_col_visible();
        self.editor.active_search_match = Some((row, char_col, char_len));
    }

    fn vim_confirm_begin(&mut self, rows: Vec<VimSubstituteRow>) {
        if rows.is_empty() {
            return;
        }
        self.end_vim_undo_groups();
        self.editor.begin_undo_group();
        let state = VimSubstituteConfirm {
            rows,
            row: 0,
            next_match: 0,
            output: String::new(),
            copied_to: 0,
            done: Vec::new(),
            replaced: 0,
            lines_changed: 0,
        };
        self.vim_confirm_focus_current(&state);
        self.status = confirm_status_text(&state);
        self.vim_substitute_confirm = Some(state);
    }

    /// One key during an interactive `:s///c` confirmation: y accept, n
    /// skip, a accept all remaining, l accept and stop, q/Esc/Ctrl+c stop.
    pub(super) fn handle_vim_substitute_confirm_key(&mut self, key: KeyEvent) {
        let Some(mut state) = self.vim_substitute_confirm.take() else {
            return;
        };
        let ctrl_abort = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            && matches!(key.code, KeyCode::Char('c' | 'C' | '['));
        let ch = if ctrl_abort || key.code == KeyCode::Esc {
            'q'
        } else if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            && let KeyCode::Char(c) = key.code
        {
            c.to_ascii_lowercase()
        } else {
            self.vim_substitute_confirm = Some(state);
            return;
        };
        let finished = match ch {
            'y' => {
                confirm_accept_match(&mut state);
                if state.next_match >= state.rows[state.row].matches.len() {
                    confirm_advance(&mut state)
                } else {
                    false
                }
            }
            'n' => confirm_skip_match(&mut state),
            'a' => confirm_accept_all(&mut state),
            'l' => {
                confirm_accept_match(&mut state);
                confirm_stop(&mut state);
                true
            }
            'q' => {
                confirm_stop(&mut state);
                true
            }
            _ => false,
        };
        if finished {
            self.vim_confirm_finish(state);
        } else {
            self.vim_confirm_focus_current(&state);
            self.status = confirm_status_text(&state);
            self.vim_substitute_confirm = Some(state);
        }
    }

    fn vim_confirm_finish(&mut self, state: VimSubstituteConfirm) {
        let done = state.done;
        let replaced = state.replaced;
        let lines = state.lines_changed;
        let first_row = done.iter().map(|(row, _)| *row).min();
        self.editor.active_search_match = None;
        if !done.is_empty() {
            self.editor.vim_replace_rows(&done);
        }
        self.end_vim_undo_groups();
        if let Some(row) = first_row {
            self.editor.cursor_row = row.min(self.editor.lines.len().saturating_sub(1));
            self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            self.vim_clamp_normal_col();
        }
        self.status = format!("{replaced} substitution(s) on {lines} line(s)");
    }

    pub(super) fn vim_run_ex(&mut self, cmd: &str) {
        let text = cmd.trim();
        if text.is_empty() {
            return;
        }
        if let Ok(line) = text.parse::<usize>() {
            let from_pos = (self.editor.cursor_row, self.editor.cursor_col);
            let from_loc = self.current_nav_loc();
            self.editor.goto_line(line);
            self.editor.cursor_col = self.vim_first_non_blank(self.editor.cursor_row);
            self.vim_clamp_normal_col();
            if (self.editor.cursor_row, self.editor.cursor_col) != from_pos {
                if let Some(loc) = from_loc {
                    self.nav.record(loc);
                }
                self.vim_last_jump = Some(from_pos);
            }
            return;
        }
        let total = self.editor.lines.len().max(1);
        let mut range: Option<(usize, usize)> = None;
        let mut body = text;
        if let Some(rest) = body.strip_prefix("'<,'>") {
            let visual_rows = if self.vim_visual_block {
                self.vim_block_rect_from_fields()
                    .map(|(top, bottom, ..)| (top, bottom))
            } else if let Some(sel) = self.editor.selection {
                let ((sr, _), (er, ec)) = sel.normalised();
                let last = if er > sr && ec == 0 { er - 1 } else { er };
                Some((sr.min(total - 1), last.min(total - 1)))
            } else if let Some(anchor) = self.vim.visual_anchor() {
                let row = self.editor.cursor_row;
                Some((
                    anchor.0.min(row).min(total - 1),
                    anchor.0.max(row).min(total - 1),
                ))
            } else {
                self.vim
                    .last_visual_bounds()
                    .map(|(start, end)| (start.0.min(total - 1), end.0.min(total - 1)))
            };
            range = visual_rows.or(Some((self.editor.cursor_row, self.editor.cursor_row)));
            body = rest.trim_start();
        } else if let Some(rest) = body.strip_prefix('%') {
            range = Some((0, total - 1));
            body = rest.trim_start();
        } else if let Some((r, rest)) = parse_ex_line_range(body, total - 1, self.editor.cursor_row)
        {
            range = Some(r);
            body = rest.trim_start();
        }
        // Running an Ex command leaves Visual mode; the range above was
        // already resolved from the selection.
        if self.vim_visual_line || self.vim_visual_block || self.editor.selection.is_some() {
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            self.vim_block_anchor = None;
            self.vim_block_head = None;
            self.vim_block_editor = None;
            self.editor.clear_selection();
            self.editor.collapse_carets();
        }
        if let Some(spec) = parse_ex_substitute(body) {
            if self.editor.read_only {
                self.status = String::from("Assembly view is read-only");
                return;
            }
            let (first, last) = range.unwrap_or((self.editor.cursor_row, self.editor.cursor_row));
            self.vim_substitute(first, last, &spec);
            return;
        }
        let (verb, arg) = split_ex_verb(body);
        match verb {
            "w" | "write" => {
                if self.editor.read_only {
                    self.status = String::from("Assembly view is read-only");
                    return;
                }
                if arg.is_empty() {
                    self.save();
                } else {
                    let path = self.typed_path(arg);
                    if let Err(e) = self.save_as(&path) {
                        self.status = format!("Save failed: {e}");
                    }
                }
            }
            "q" | "quit" => self.request_close_tab(self.editor.active_index()),
            // vim's `!` is the answer to "discard the changes?" given up
            // front, so these two never ask (#862).
            "q!" => self.close_tab_now(self.editor.active_index()),
            "qa!" | "qall!" => {
                self.clear_hot_exit();
                self.quit = true;
            }
            "qa" | "qall" | "quitall" => self.guard_unsaved(UnsavedExit::Quit),
            "wq" | "x" | "wq!" | "xit" | "exit" => {
                if self.editor.read_only {
                    self.status = String::from("Assembly view is read-only");
                    return;
                }
                self.save();
                // A save that did not land (a disk conflict, a format still
                // running) leaves the tab dirty, and the close asks.
                self.request_close_tab(self.editor.active_index());
            }
            "wqa" | "xa" | "wqall" | "xall" => {
                self.save_all();
                self.guard_unsaved(UnsavedExit::Quit);
            }
            "wa" | "wall" => self.save_all(),
            "e" | "edit" => {
                if arg.is_empty() {
                    if self.editor.dirty {
                        self.status = String::from("Unsaved changes: use :e! to reload");
                    } else {
                        self.revert_file();
                    }
                } else {
                    let path = self.typed_path(arg);
                    if let Err(e) = self.open_at(&path, 0, 0) {
                        self.status = format!("Open failed: {e}");
                    }
                }
            }
            "e!" | "edit!" => self.revert_file(),
            "enew" => self.new_untitled_file(),
            verb if is_ex_abbrev(verb, "vsplit") => {
                let before = self.editor_layout.leaf_count();
                self.split_editor();
                if !arg.is_empty() && self.editor_layout.leaf_count() > before {
                    let path = self.typed_path(arg);
                    if let Err(e) = self.open_at(&path, 0, 0) {
                        self.status = format!("Open failed: {e}");
                    }
                }
            }
            verb if is_ex_abbrev(verb, "split") => {
                let before = self.editor_layout.leaf_count();
                self.split_editor_dir(crate::app::editor_layout::SplitDir::Vertical, true);
                if !arg.is_empty() && self.editor_layout.leaf_count() > before {
                    let path = self.typed_path(arg);
                    if let Err(e) = self.open_at(&path, 0, 0) {
                        self.status = format!("Open failed: {e}");
                    }
                }
            }
            "on" | "only" => self.vim_close_other_groups(false),
            "on!" | "only!" => self.vim_close_other_groups(true),
            "bd" | "bdelete" => self.request_close_tab(self.editor.active_index()),
            "bd!" | "bdelete!" => self.close_tab_now(self.editor.active_index()),
            "bn" | "bnext" | "tabn" | "tabnext" => self.vim_next_tab(),
            "bp" | "bprev" | "bprevious" | "tabp" | "tabprev" | "tabprevious" => {
                self.vim_prev_tab();
            }
            "b#" => self.vim_alternate_file(),
            "noh" | "nohlsearch" => self.vim_clear_search_highlight_command(),
            "sort" => {
                if self.editor.read_only {
                    self.status = String::from("Assembly view is read-only");
                    return;
                }
                let (first, last) = range.unwrap_or((0, total - 1));
                let first = first.min(total - 1);
                let last = last.min(total - 1).max(first);
                let len = self.vim_line_len(last);
                self.editor.selection = Some(crate::widgets::editor::EditorSelection {
                    anchor: (first, 0),
                    head: (last, len.max(1)),
                });
                self.editor.sort_lines(!arg.starts_with('!'));
                self.editor.clear_selection();
                self.editor.cursor_row = first;
                self.editor.cursor_col = self.vim_first_non_blank(first);
                self.vim_clamp_normal_col();
                self.status = String::from("Sorted");
            }
            "set" => self.vim_run_ex_set(arg),
            other => {
                if let Some((is_yank, reg)) = parse_ex_yank_or_delete(other, arg) {
                    if !is_yank && self.editor.read_only {
                        self.status = String::from("Assembly view is read-only");
                        return;
                    }
                    let (first, last) =
                        range.unwrap_or_else(|| (self.editor.cursor_row, self.editor.cursor_row));
                    let op = if is_yank {
                        crate::vim::Op::Yank
                    } else {
                        crate::vim::Op::Delete
                    };
                    let prev_reg = self.vim_current_register;
                    if let Some(r) = reg {
                        self.vim_current_register = Some(r);
                    }
                    self.vim_operate_lines(op, first, last.saturating_sub(first) + 1);
                    self.vim_current_register = prev_reg;
                } else {
                    self.status = format!("Unknown command: {other}");
                }
            }
        }
    }

    pub(super) fn vim_search(
        &mut self,
        dir: crate::vim::SearchDir,
        term: &str,
        count: usize,
        op: Option<crate::vim::Op>,
    ) {
        // Committing a `/` / `?` line after incsearch previewed it: go back
        // to where the search started, then take the first match from there
        // (including one at the cursor, as the preview showed).
        let origin = self.vim_incsearch_origin.take();
        if let Some(origin) = origin {
            self.vim_incsearch_apply_origin(origin);
        }
        let compiled = match self.vim_compile_pattern(term, false) {
            Ok(c) => c,
            Err(_) => {
                self.editor.active_search_match = None;
                self.editor
                    .set_search_highlight(None, crate::search::SearchOpts::default());
                self.status = format!("Invalid pattern: {term}");
                return;
            }
        };
        let opts = crate::search::SearchOpts {
            case_sensitive: compiled.case_sensitive,
            whole_word: false,
            use_regex: true,
            preserve_case: false,
        };
        self.editor
            .set_search_highlight(Some(compiled.regex_source), opts);
        let start = (self.editor.cursor_row, self.editor.cursor_col);
        let found =
            crate::vim::find_vim_match(&self.editor.lines, &compiled.regex, dir, start, count);
        match found {
            Some((row, col, match_len)) => {
                if let Some(op) = op {
                    if (row, col) != start {
                        let (lo, hi) = if start < (row, col) {
                            (start, (row, col))
                        } else {
                            ((row, col), start)
                        };
                        self.vim_operate_exclusive(op, lo, hi);
                    }
                    self.editor.active_search_match = None;
                    return;
                }
                let from_loc = self.current_nav_loc();
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                if (row, col) != start {
                    if let Some(loc) = from_loc {
                        self.nav.record(loc);
                    }
                    self.vim_last_jump = Some(start);
                }
                self.editor.ensure_cursor_col_visible();
                // In Visual mode the search is a motion: the selection
                // reaches the match, so `v/bar<Enter>d` deletes through it.
                self.vim_sync_visual_selection();
                // Record the hit the cursor jumped to so the renderer paints it
                // in the distinct active colour (orange) while the remaining
                // matches keep the regular yellow.
                self.editor.active_search_match = Some((row, col, match_len));
                self.status = match dir {
                    crate::vim::SearchDir::Forward => format!("/{term}"),
                    crate::vim::SearchDir::Backward => format!("?{term}"),
                };
            }
            None => {
                self.editor.active_search_match = None;
                self.status = format!("Pattern not found: {term}");
            }
        }
    }

    /// Apply `op` over `lo..hi`, the span of an exclusive charwise motion
    /// (`d/foo`), with Vim's rule for one that ends in column 1 of a later
    /// line (`:help exclusive-linewise`): the span stops at the end of the
    /// line before, keeping its line break, and when it starts at or before
    /// the first non-blank it covers those whole lines instead. A change is
    /// one undo step with the text typed after it, as `cw` is (#934).
    fn vim_operate_exclusive(
        &mut self,
        op: crate::vim::Op,
        lo: (usize, usize),
        mut hi: (usize, usize),
    ) {
        if hi.1 == 0 && hi.0 > lo.0 {
            if lo.1 <= self.vim_first_non_blank(lo.0) {
                self.vim_operate_lines(op, lo.0, hi.0 - lo.0);
                return;
            }
            hi = (hi.0 - 1, self.vim_line_len(hi.0 - 1));
        }
        self.editor.selection = Some(crate::widgets::editor::EditorSelection {
            anchor: lo,
            head: hi,
        });
        self.vim_apply_operator_to_selection(op, lo);
    }

    pub(super) fn vim_sync_visual_selection(&mut self) {
        if !matches!(
            self.vim.mode(),
            crate::vim::VimMode::Visual
                | crate::vim::VimMode::VisualLine
                | crate::vim::VimMode::VisualBlock
        ) {
            return;
        }
        if let Some(anchor) = self.vim.visual_anchor() {
            let cursor = (self.editor.cursor_row, self.editor.cursor_col);
            self.vim.set_visual_cursor(cursor.0, cursor.1);
            if self.vim_visual_block {
                self.vim_block_anchor = Some(anchor);
                self.vim_block_head = Some(cursor);
                self.vim_block_editor = self.vim_editor_identity();
                self.editor.vim_block_select(anchor, cursor);
                return;
            }
            let sel = if self.vim_visual_line {
                let lo = anchor.0.min(cursor.0);
                let hi = anchor.0.max(cursor.0);
                crate::widgets::editor::EditorSelection {
                    anchor: (lo, 0),
                    head: (hi, self.vim_line_len(hi)),
                }
            } else if cursor >= anchor {
                // Vim charwise Visual mode is inclusive of the grapheme under
                // the cursor, so highlight through its end while keeping the
                // cursor on the grapheme's start (#1041).
                crate::widgets::editor::EditorSelection {
                    anchor,
                    head: (
                        cursor.0,
                        self.editor.next_grapheme_col_at(cursor.0, cursor.1),
                    ),
                }
            } else {
                crate::widgets::editor::EditorSelection {
                    anchor: (
                        anchor.0,
                        self.editor.next_grapheme_col_at(anchor.0, anchor.1),
                    ),
                    head: cursor,
                }
            };
            self.editor.selection = Some(sel);
        }
    }

    /// The editor a half-typed Vim command or buffered remap prefix belongs
    /// to, taken before a key or click runs: `None` when neither is pending.
    pub(super) fn vim_command_editor(&self) -> Option<VimCommandEditor> {
        if self.vim.enabled && (self.vim.has_half_typed_command() || self.vim_remap.has_pending()) {
            self.vim_editor_identity()
        } else {
            None
        }
    }

    /// The active editor's identity while Vim is enabled, independent of
    /// whether anything is half typed (used to compare a remap prefix's owner
    /// after the editor may have changed).
    pub(super) fn vim_editor_identity(&self) -> Option<VimCommandEditor> {
        self.vim.enabled.then(|| VimCommandEditor {
            group: self.editor_group_identity(),
            tab: self.editor.active_index(),
            path: self.editor.path.clone(),
            untitled: self.editor.untitled,
        })
    }

    /// Cancel the half-typed Vim command when the key or click that just ran
    /// took the active editor away from `typed_in`, the one it was typed in
    /// (#1043): another tab, a closed tab or another split. Vim's command
    /// line keeps every key, so it never sees this; here the shortcuts that
    /// switch tabs run ahead of it, and `d/foo` finished after one deleted
    /// from a buffer it was never typed in.
    pub(super) fn cancel_vim_command_left_behind(&mut self, typed_in: Option<VimCommandEditor>) {
        let Some(typed_in) = typed_in else {
            return;
        };
        if (self.vim.has_half_typed_command() || self.vim_remap.has_pending())
            && self.vim_command_editor().as_ref() != Some(&typed_in)
        {
            self.vim.cancel_half_typed_command();
            self.vim_remap.clear_pending();
            self.vim_remap_editor = None;
            // A `/` / `?` preview that never committed is dropped with the
            // editor it was typed in; do not reuse its origin in the new one.
            self.vim_incsearch_origin = None;
            self.diff_vim_incsearch_origin = None;
            self.editor.active_search_match = None;
        }
    }
    /// `:set` option toggles (`ignorecase`/`smartcase`, `number`/`relativenumber`,
    /// `wrap`/`nowrap`, `hlsearch`, `clipboard`).
    fn vim_run_ex_set(&mut self, arg: &str) {
        use crate::widgets::editor::LineNumbers;
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            return;
        }
        for tok in trimmed.split_whitespace() {
            match tok {
                "ic" | "ignorecase" => self.applied_settings.vim.ignorecase = true,
                "noic" | "noignorecase" => self.applied_settings.vim.ignorecase = false,
                "ic!" | "ignorecase!" => {
                    self.applied_settings.vim.ignorecase = !self.applied_settings.vim.ignorecase;
                }
                "scs" | "smartcase" => self.applied_settings.vim.smartcase = true,
                "noscs" | "nosmartcase" => {
                    self.applied_settings.vim.smartcase = false;
                }
                "scs!" | "smartcase!" => {
                    self.applied_settings.vim.smartcase = !self.applied_settings.vim.smartcase;
                }
                "nu" | "number" => {
                    if self.line_numbers == LineNumbers::Off {
                        self.line_numbers = LineNumbers::On;
                        self.apply_view_prefs();
                    }
                }
                "nonu" | "nonumber" => {
                    self.line_numbers = LineNumbers::Off;
                    self.apply_view_prefs();
                }
                "rnu" | "relativenumber" => {
                    self.line_numbers = LineNumbers::Relative;
                    self.apply_view_prefs();
                }
                "nornu" | "norelativenumber" => {
                    if self.line_numbers == LineNumbers::Relative {
                        self.line_numbers = LineNumbers::On;
                        self.apply_view_prefs();
                    }
                }
                "wrap" => {
                    if !self.editor.wrap_enabled() {
                        self.editor.toggle_wrap();
                    }
                }
                "nowrap" => {
                    if self.editor.wrap_enabled() {
                        self.editor.toggle_wrap();
                    }
                }
                "wrap!" => self.editor.toggle_wrap(),
                "nohls" | "nohlsearch" => self.vim_clear_search_highlight_command(),
                "clipboard=unnamed" | "clipboard=unnamedplus" => {
                    self.applied_settings.vim.use_system_clipboard = true;
                }
                "clipboard=" => {
                    self.applied_settings.vim.use_system_clipboard = false;
                }
                other => {
                    self.status = format!("Unknown option: {other}");
                    return;
                }
            }
        }
    }
}

/// Target location of a global Vim mark (`m{A-Z}`).
#[derive(Clone, Debug)]
pub(super) struct VimMarkLoc {
    pub path: Option<std::path::PathBuf>,
    pub untitled: Option<usize>,
    pub row: usize,
    pub col: usize,
}

/// Where a half-typed Vim command was typed: the focused editor group, its
/// active tab and that tab's file.
#[derive(PartialEq, Eq)]
pub(super) struct VimCommandEditor {
    group: (usize, usize),
    tab: usize,
    path: Option<std::path::PathBuf>,
    untitled: Option<usize>,
}

/// `i`/`a`/`I`/`A` repeat typed keys with a count, `o`/`O` open fresh lines,
/// while `cw`/`cc`/`ciw` use the count only for the deleted span.
fn vim_repeat_insert_kind(at: crate::vim::InsertAt) -> VimRepeatInsert {
    match at {
        crate::vim::InsertAt::Below | crate::vim::InsertAt::Above => VimRepeatInsert::Lines,
        _ => VimRepeatInsert::Keys,
    }
}

/// The action inside an optional `"{reg}` wrapper.
fn vim_inner_action(action: &crate::vim::VimAction) -> &crate::vim::VimAction {
    match action {
        crate::vim::VimAction::Register { action, .. } => action,
        other => other,
    }
}

/// 该 Vim 动作是否修改缓冲区（或进入会修改缓冲区的 Insert/Replace 状态）。
/// 只读视图允许导航、选择、yank、搜索、分屏与 Ex 导航命令，其余修改动作
/// 在 [`App::apply_vim_action`] 入口统一拒绝。
pub(super) fn vim_action_is_edit(action: &crate::vim::VimAction) -> bool {
    use crate::vim::{Op, VimAction};
    match action {
        VimAction::Register { action, .. } => vim_action_is_edit(action),
        VimAction::Operate { op, .. } => *op != Op::Yank,
        VimAction::Search { op, .. } | VimAction::SearchWord { op, .. } => {
            matches!(op, Some(op) if *op != Op::Yank)
        }
        VimAction::VisualOperate(op) => *op != Op::Yank,
        VimAction::CaseOperate { .. }
        | VimAction::CommentOperate { .. }
        | VimAction::IndentOperate { .. }
        | VimAction::VisualIndent { .. }
        | VimAction::VisualCase(_)
        | VimAction::VisualComment
        | VimAction::VisualPaste(_)
        | VimAction::VisualInsert { .. }
        | VimAction::VisualReplaceChar(_)
        | VimAction::DeleteChar(_)
        | VimAction::ReplaceChar(_, _)
        | VimAction::ToggleCase(_)
        | VimAction::JoinLines { .. }
        | VimAction::Insert(_)
        | VimAction::InsertCounted(_, _)
        | VimAction::InsertLiteral(_)
        | VimAction::EnterReplace
        | VimAction::RepeatInsert { .. }
        | VimAction::Paste(_, _)
        | VimAction::PasteCursorAfter(_, _)
        | VimAction::ResumeInsert
        | VimAction::InsertBackspace
        | VimAction::InsertDeleteWordLeft
        | VimAction::InsertDeleteToLineStart
        | VimAction::InsertRegister(_)
        | VimAction::OneShot(_)
        | VimAction::Repeat(_)
        | VimAction::Undo
        | VimAction::Redo
        | VimAction::UndoCount(_)
        | VimAction::RedoCount(_)
        | VimAction::BumpNumber(_)
        | VimAction::MacroReplay(_, _) => true,
        _ => false,
    }
}

/// Put a rebuilt inner action back under the original register wrapper.
fn vim_rewrap_register(
    original: &crate::vim::VimAction,
    inner: crate::vim::VimAction,
) -> crate::vim::VimAction {
    match original {
        crate::vim::VimAction::Register { reg, .. } => crate::vim::VimAction::Register {
            reg: *reg,
            action: Box::new(inner),
        },
        _ => inner,
    }
}

/// Whether an Insert session did something worth remembering for `.`: typed
/// keys, a change operator's deletion, or an `o`/`O` line (even if left empty).
fn vim_insert_change_promotes(session: &VimInsertChange) -> bool {
    if !session.keys.is_empty() {
        return true;
    }
    session.enter.iter().any(|action| {
        matches!(
            vim_inner_action(action),
            crate::vim::VimAction::Operate {
                op: crate::vim::Op::Change,
                ..
            } | crate::vim::VimAction::Search {
                op: Some(crate::vim::Op::Change),
                ..
            } | crate::vim::VimAction::SearchWord {
                op: Some(crate::vim::Op::Change),
                ..
            } | crate::vim::VimAction::Insert(
                crate::vim::InsertAt::Below | crate::vim::InsertAt::Above
            ) | crate::vim::VimAction::InsertCounted(
                crate::vim::InsertAt::Below | crate::vim::InsertAt::Above,
                _
            )
        )
    })
}

/// Rebuild a modifying action with a fresh count for `{count}.`; `None` when
/// the action carries no replaceable count.
fn vim_action_with_count(
    action: &crate::vim::VimAction,
    count: usize,
) -> Option<crate::vim::VimAction> {
    use crate::vim::VimAction;
    let n = count.max(1);
    if let VimAction::Register { .. } = action {
        let inner = vim_action_with_count(vim_inner_action(action), count)?;
        return Some(vim_rewrap_register(action, inner));
    }
    Some(match action {
        VimAction::DeleteChar(_) => VimAction::DeleteChar(n),
        VimAction::ReplaceChar(c, _) => VimAction::ReplaceChar(*c, n),
        VimAction::ToggleCase(_) => VimAction::ToggleCase(n),
        VimAction::JoinLines { with_space, .. } => VimAction::JoinLines {
            count: n,
            with_space: *with_space,
        },
        VimAction::Paste(at, _) => VimAction::Paste(*at, n),
        VimAction::PasteCursorAfter(at, _) => VimAction::PasteCursorAfter(*at, n),
        VimAction::BumpNumber(delta) => {
            VimAction::BumpNumber(if *delta >= 0 { n as i64 } else { -(n as i64) })
        }
        VimAction::Operate { op, target, .. } => VimAction::Operate {
            op: *op,
            target: *target,
            count: n,
        },
        VimAction::Search {
            dir,
            pattern,
            op: Some(op),
            ..
        } => VimAction::Search {
            dir: *dir,
            pattern: pattern.clone(),
            count: n,
            op: Some(*op),
        },
        VimAction::SearchWord {
            dir,
            whole,
            op: Some(op),
            ..
        } => VimAction::SearchWord {
            dir: *dir,
            whole: *whole,
            count: n,
            op: Some(*op),
        },
        VimAction::CaseOperate { kind, target, .. } => VimAction::CaseOperate {
            kind: *kind,
            target: *target,
            count: n,
        },
        VimAction::CommentOperate { target, .. } => VimAction::CommentOperate {
            target: *target,
            count: n,
        },
        VimAction::IndentOperate { dedent, target, .. } => VimAction::IndentOperate {
            dedent: *dedent,
            target: *target,
            count: n,
        },
        VimAction::Insert(at) => {
            if n > 1 {
                VimAction::InsertCounted(*at, n)
            } else {
                VimAction::Insert(*at)
            }
        }
        VimAction::InsertCounted(at, _) => {
            if n > 1 {
                VimAction::InsertCounted(*at, n)
            } else {
                VimAction::Insert(*at)
            }
        }
        VimAction::RepeatInsert {
            keys,
            newline,
            above,
            ..
        } => VimAction::RepeatInsert {
            keys: keys.clone(),
            times: n,
            newline: *newline,
            above: *above,
        },
        _ => return None,
    })
}

impl App {
    /// Copy the terminal pane's current selection to the user's clipboard.
    /// Selection stays visible so the user can verify what was copied.
    ///
    /// A copy that finds NOTHING now says so (#538). Inside a program that has
    /// ASKED for mouse tracking — Claude Code and most full-screen TUIs, but
    /// not a program that never requested it — a plain drag is the child's
    /// gesture and croft deliberately holds no selection of its own (#474), so
    /// the old silent return left the user pressing copy with nothing
    /// happening and no way to learn that Shift+drag selects there. The hint
    /// is keyed on `mouse_reporting`, so a pane whose child is not tracking is
    /// told to drag, which is what works there.
    pub(super) fn copy_terminal_selection(&mut self) {
        if !self.terminal().selection().is_some_and(|s| s.has_area()) {
            self.status = String::from(if self.terminal().mouse_reporting() {
                "Nothing selected: Shift+drag selects inside a program that tracks the mouse"
            } else {
                "Nothing selected: drag to select first"
            });
            return;
        }
        let text = self.terminal_text_for_copy(self.terminal().selection_text());
        if text.is_empty() {
            // A real selection, but over blank cells: saying "nothing
            // selected" here would describe the wrong thing to fix.
            self.status = String::from("Selection has no text to copy");
            return;
        }
        self.deliver_copied_text(&text);
    }

    /// Put copied text where the user can actually paste it.
    ///
    /// "The clipboard" is not always this machine's. On a relay session croft
    /// runs on a remote box while the user types at another machine, and it is
    /// THAT clipboard a paste comes from — so the text goes home over the drop
    /// relay, the same road `request_remote_clipboard` uses to fetch it for a
    /// paste, travelled in the other direction (#538). Writing the remote
    /// box's clipboard instead put the text somewhere nothing could reach, and
    /// an SSH session usually has no clipboard tool to write to at all.
    ///
    /// Everywhere else it is this machine's clipboard, with the OSC 52
    /// fallback [`Self::copy_where_pasted`] keeps for a host terminal that
    /// honours it. That fallback is reported HONESTLY: whether the sequence is
    /// acted on is the host terminal's choice, not something croft can see, so
    /// claiming a copy landed would be a claim croft cannot make.
    pub(super) fn deliver_copied_text(&mut self, text: &str) {
        let n = text.chars().count();
        self.status = self.copy_where_pasted(text).status(&format!("{n} chars"));
    }

    /// The copy `deliver_copied_text` makes, without the status line, for a
    /// caller that words its own. Every copy croft makes goes this way, so a
    /// copy command cannot skip the relay by mistake: terminal copies did
    /// (#1667), and so did the editor's, vim's, Copy Path, Copy Commit Hash
    /// and the rest (#2070), all writing the remote box's clipboard on a
    /// relay session, where pasting at home found the old text.
    ///
    /// Off a relay session, the order of attempts:
    ///   1. **This machine's clipboard** — `clipboard::write_string` posts
    ///      directly to `NSPasteboard.generalPasteboard` on macOS (with
    ///      `pbcopy` as a fall-back inside the same helper), the only path
    ///      that survives every iTerm2 configuration seen in the wild. OSC 52
    ///      is, empirically, silently dropped by iTerm2 in some setups even
    ///      with `AllowClipboardAccess` enabled, and writing escape bytes to
    ///      the alt-screen stdout always risks racing the next frame.
    ///   2. **OSC 52** — only if that write failed (a Linux box with no
    ///      clipboard tool, where the only hand-shake with the user's own
    ///      terminal is escape bytes through the SSH PTY). Best-effort, and
    ///      the landing says so.
    ///
    /// On a relay session the local machine's clipboard comes first, over
    /// the relay. When it has no clipboard to write (a Linux box with no
    /// clipboard tool), its pump says so and `drain_relay_copies` sends the
    /// OSC 52 sequence from here instead, which the user's terminal gets
    /// over the SSH session as it did before the copy went home.
    pub(super) fn copy_where_pasted(&mut self, text: &str) -> CopyLanding {
        crate::clipboard::remember_copy(text);
        if self.session.is_relay_session()
            && let Some(request_id) = self.push_clipboard_via_relay(text)
        {
            self.pending_relay_copies.push(PendingRelayCopy {
                request_id,
                text: text.to_owned(),
                started_at: std::time::Instant::now(),
            });
            CopyLanding::Local
        } else if crate::clipboard::write_string(text) {
            CopyLanding::Clipboard
        } else {
            crate::clipboard::send_osc52(text);
            CopyLanding::Osc52
        }
    }

    /// Follow up the relay copies whose answer is due. The pump answers only
    /// a copy it could not put on the local clipboard, with `.err` in the
    /// request's inbox directory; that copy goes by OSC 52 instead, the
    /// fallback a copy off a relay session gets. Silence means it landed,
    /// so a copy with no answer by [`RELAY_COPY_ANSWER_WAIT`] is let go:
    /// that also covers a local croft too old to answer at all.
    pub fn drain_relay_copies(&mut self) -> bool {
        if self.pending_relay_copies.is_empty() {
            return false;
        }
        let Some(inbox) = self.relay_inbox_path() else {
            self.pending_relay_copies.clear();
            return false;
        };
        let mut changed = false;
        for copy in std::mem::take(&mut self.pending_relay_copies) {
            let request_dir = inbox.join(&copy.request_id);
            if request_dir.join(".err").exists() {
                let _ = std::fs::remove_dir_all(&request_dir);
                crate::clipboard::send_osc52(&copy.text);
                let n = copy.text.chars().count();
                self.status = format!(
                    "The local machine has no clipboard to write: sent {n} chars via OSC 52 (the host terminal decides)"
                );
                changed = true;
            } else if copy.started_at.elapsed() < RELAY_COPY_ANSWER_WAIT {
                self.pending_relay_copies.push(copy);
            }
        }
        changed
    }

    /// Push copied text to the LOCAL machine's clipboard over the drop relay.
    /// Returns the request's id when it was queued.
    ///
    /// The payload goes in a file in the relay INBOX rather than into the
    /// request line: a request is one TAB-SEPARATED LINE, while copied text
    /// carries newlines and tabs of its own and can be megabytes of
    /// scrollback. The line names only the request id — the pump derives
    /// `<inbox>/<id>.txt` from the inbox it already owns, so no path from
    /// this side is ever handed to a remote shell.
    ///
    /// An oversized copy is REFUSED here rather than truncated there. The pump
    /// caps what it will read into the local machine's memory and drops
    /// anything past it, and a selection that pastes back half-formed is worse
    /// than falling through to the ordinary clipboard route and saying so.
    pub(super) fn push_clipboard_via_relay(&mut self, text: &str) -> Option<String> {
        if text.len() > crate::remote::MAX_COPY_PAYLOAD_BYTES {
            return None;
        }
        let (Some(log_path), Some(inbox)) = (self.relay_log_path(), self.relay_inbox_path()) else {
            return None;
        };
        self.ensure_relay_dir();
        let request_id = Self::relay_request_id("copy");
        if std::fs::write(inbox.join(format!("{request_id}.txt")), text).is_err() {
            return None;
        }
        append_to_relay_log(&log_path, &format!("copy\t{request_id}\n"))
            .is_ok()
            .then_some(request_id)
    }

    /// Paste the host clipboard into the terminal: the chord (Cmd+V /
    /// Ctrl+Shift+V) and the pane menu's "Paste" both land here, so
    /// bracketed paste, broadcast fan-out and the remote-clipboard fallback
    /// behave identically whichever one the user reached for.
    ///
    /// The messages name the ACTION rather than the chord: the menu route has
    /// no Cmd+V in it, and a status line quoting a key the user never pressed
    /// reads as a bug report about the wrong thing.
    pub(super) fn paste_clipboard_into_terminal(&mut self) {
        if self.session.is_relay_session() {
            self.request_remote_clipboard();
            return;
        }
        // Without a relay, read the host clipboard and fall back to what croft
        // last copied, as for any other paste inside croft (#933).
        match (self.clipboard_reader)().or_else(crate::clipboard::last_copy) {
            Some(text) if !text.is_empty() => {
                self.paste_terminal_input(text.as_bytes());
            }
            Some(_) => {
                self.status = String::from("Paste: clipboard is empty");
            }
            None => {
                self.status =
                    String::from("Paste: clipboard read failed (no pbpaste / NSPasteboard)");
            }
        }
    }

    pub(super) fn copy_editor_selection(&mut self) {
        // The rendered preview hides the source buffer, so its selection
        // is the only one the user can see (#215).
        if let Some(md) = self.editor.markdown_preview.as_ref() {
            let text = md
                .notebook_editing
                .as_ref()
                .and_then(|ed| ed.selection_text())
                .unwrap_or_else(|| md.selection_text());
            if !text.is_empty() {
                self.deliver_copied_text(&text);
            }
            return;
        }
        // A rendered log likewise hides its own text behind a stub buffer,
        // and the return is unconditional: falling through when there is no
        // selection would run the editor's copy over that stub and put its
        // placeholder content on the clipboard, which is worse than copying
        // nothing.
        if self.editor.log.is_some() {
            self.copy_log_selection();
            return;
        }
        if let Some(diff) = self.editor.diff.as_ref() {
            if let Some(text) = diff.selection_text()
                && !text.is_empty()
            {
                self.deliver_copied_text(&text);
            }
            return;
        }
        let Some(sel) = self.editor.selection else {
            return;
        };
        if !sel.has_area() {
            return;
        }
        let text = self.editor.selection_text();
        if text.is_empty() {
            return;
        }
        self.deliver_copied_text(&text);
    }

    /// Whether the active editor view shows a selection for Copy to take,
    /// read as [`Self::copy_editor_selection`] reads it: a rendered preview's
    /// or log's own selection, a diff's, else the buffer's in a text view.
    pub(super) fn editor_view_has_selection(&self) -> bool {
        if let Some(md) = self.editor.markdown_preview.as_ref() {
            return md
                .notebook_editing
                .as_ref()
                .is_some_and(|ed| ed.normalized_selection().is_some())
                || !md.selection_text().is_empty();
        }
        if let Some(log) = self.editor.log.as_ref() {
            return log.has_selection();
        }
        if let Some(diff) = self.editor.diff.as_ref() {
            return diff.selection_text().is_some_and(|t| !t.is_empty());
        }
        self.editor_is_text() && self.editor.selection.is_some_and(|s| s.has_area())
    }

    pub(super) fn cut_editor_selection(&mut self) {
        if self.editor.read_only {
            self.status = String::from("Assembly view is read-only");
            return;
        }
        if self.editor_blocked_by_history() || self.editor_blocked_by_collab() {
            return;
        }
        if let Some(md) = self.editor.markdown_preview.as_mut()
            && md.notebook
        {
            if let Some(text) = md
                .notebook_editing
                .as_mut()
                .and_then(|ed| ed.cut_selection())
            {
                self.deliver_copied_text(&text);
                self.editor.refresh_notebook_edit();
            }
            return;
        }
        let Some(sel) = self.editor.selection else {
            return;
        };
        if !sel.has_area() {
            return;
        }
        let text = self.editor.selection_text();
        if text.is_empty() {
            self.editor.clear_selection();
            return;
        }
        let n = text.chars().count();
        let landing = self.copy_where_pasted(&text);
        self.editor.delete_selection();
        self.status = match landing {
            CopyLanding::Clipboard => format!("Cut {n} chars to clipboard"),
            _ => format!("Cut {n} chars{}", landing.note()),
        };
    }

    pub(super) fn paste_clipboard_into_search(&mut self, text: Option<&str>) {
        let Some(s) = text else {
            self.status = String::from("Cmd+V: clipboard read failed");
            return;
        };
        if s.is_empty() {
            self.status = String::from("Cmd+V: clipboard is empty");
            return;
        }
        self.paste_str_into_search(s);
        self.status = format!(
            "Cmd+V: pasted into {} field",
            search_field_name(self.search.field)
        );
    }

    /// Paste `s` at the caret of the focused Search field, whichever it is,
    /// for the clipboard key and the bracketed-paste event alike.
    pub(super) fn paste_str_into_search(&mut self, s: &str) {
        self.search.insert_str(s);
        // Replace text doesn't change which files match, so only re-run the
        // scan when the paste landed in a search-affecting field.
        if self.search.field != crate::widgets::search::SearchField::Replace {
            self.submit_search_query();
        }
    }

    fn paste_notebook_source(&mut self, s: &str) -> bool {
        if let Some(ed) = self
            .editor
            .markdown_preview
            .as_mut()
            .and_then(|md| md.notebook_editing.as_mut())
        {
            ed.insert_str(s);
            self.editor.refresh_notebook_edit();
            self.status = format!("Pasted {} chars", s.chars().count());
            true
        } else {
            self.status = String::from("Press Enter to edit a notebook cell before pasting");
            false
        }
    }

    pub(super) fn paste_clipboard_into_editor(&mut self, text: Option<&str>) {
        if self.editor.read_only {
            self.status = String::from("Assembly view is read-only");
            return;
        }
        if self.editor_blocked_by_history() || self.editor_blocked_by_collab() {
            return;
        }
        if self.is_notebook_view()
            && let Some(s) = text
        {
            self.paste_notebook_source(s);
            return;
        }
        let Some(s) = text else {
            self.status = String::from("Cmd+V: clipboard read failed");
            return;
        };
        if s.is_empty() {
            self.status = String::from("Cmd+V: clipboard is empty");
            return;
        }
        self.editor.paste_str(s, self.paste_reindent);
        self.status = format!("Pasted {} chars", s.chars().count());
    }

    /// What a paste inside croft inserts: the host clipboard, or what croft
    /// itself last copied when the host clipboard can't be read (#933), as
    /// on a Linux host with no clipboard tool, where copies go out only by
    /// OSC 52.
    ///
    /// On a relay session croft's last copy comes FIRST. Every copy there
    /// goes home to the clipboard of the machine the user types at and
    /// leaves this box's alone (#2070), so this box's clipboard holds
    /// nothing copied in croft: reading it first made a Cut then Paste, or
    /// vim's `d` then `p`, put back whatever was on it before.
    pub(super) fn clipboard_text(&self) -> Option<String> {
        if self.session.is_relay_session() {
            return crate::clipboard::last_copy().or_else(self.clipboard_reader);
        }
        (self.clipboard_reader)().or_else(crate::clipboard::last_copy)
    }

    /// A terminal paste. While a macro records, a paste into the editor is a
    /// step of it, on the same terms `handle_key` records a key: not while
    /// replaying, and only when the editor had focus before and after and
    /// the text went into it (#1464). Before, the replay silently left the pasted text out.
    #[cold]
    #[inline(never)]
    pub(super) fn handle_paste(&mut self, s: &str) {
        if self.shortcut_capture.take().is_some() {
            self.status = String::from("Shortcut unchanged");
            return;
        }
        let _turn = crate::proc::UiTurn::enter();
        if self.screencast.is_on() {
            self.screencast.pasted(std::time::Instant::now());
        }
        let capture =
            self.macro_recording.is_some() && !self.macro_replaying && self.focus == Pane::Editor;
        let into_editor = self.handle_paste_inner(s);
        #[cfg(test)]
        self.assert_one_view_per_tab();
        if self.macro_recording.is_none() || self.macro_replaying {
            return;
        }
        // A paste the palette, a prompt or the find bar took never reached
        // the document, so replaying it there would insert stray text.
        if capture && into_editor && self.focus == Pane::Editor {
            if let Some(rec) = self.macro_recording.as_mut() {
                rec.recorded.push_paste(s);
            }
        } else if !s.is_empty() {
            // Logged as skipped keys are, by size only: a paste into a
            // terminal can be a password.
            crate::output::push(
                "Macros",
                crate::output::OutputLevel::Info,
                &format!(
                    "skipped a paste of {} chars: recording captures the editor pane only",
                    s.chars().count()
                ),
            );
        }
    }

    /// Route a paste to whatever owns it; true only when it went into the
    /// editor's text, the one place a recording macro can replay it.
    pub(super) fn handle_paste_inner(&mut self, s: &str) -> bool {
        // Pop-ups own a paste entirely while open: it lands in the pop-up's
        // own field, never in the editor, tree or terminal behind it. Without
        // this, hitting Cmd+V right after Cmd+P pastes into whatever pane was
        // last focused instead of into the finder query, which makes the
        // "open + paste a filename" path that the VS Code Quick Open is meant
        // to support unusable.
        if self.paste_into_popup(s) {
            return false;
        }
        // A Debug Console paste is input for the adapter, even when it
        // happens to look like a path. Enter is still required to run it.
        if self.focus == Pane::Tree
            && self.sidebar_view == SidebarView::RunDebug
            && self.run_debug.debug_active
        {
            self.run_debug.insert_repl(s);
            return false;
        }
        // A focused comment-box reply field owns the paste while the editor
        // is focused: it is an input line, and the text must not reach the
        // buffer behind it.
        if self.focus == Pane::Editor && self.editor.comment_focus.is_some() {
            self.comment_reply_insert(s);
            return false;
        }
        // The in-file find bar is a pane-scoped widget, not a modal: it only
        // owns the paste while the editor itself is focused. Without the focus
        // guard, an open find bar would swallow a paste meant for the terminal
        // (or tree) the user has since clicked into — the keystroke path is
        // already focus-gated via `match self.focus`, so paste must match it.
        if self.focus == Pane::Editor && self.editor_find.is_some() {
            // Pasted at the caret (#1729), like typing: the bar is an input
            // line, and a middle-of-query paste must not jump to the end.
            let text = s.to_string();
            self.editor_find_edit_at_caret(|t, c| {
                crate::widgets::editor_find::insert_at(t, c, &text)
            });
            return false;
        }
        // Finder drag-and-drop into croft arrives via the host terminal as
        // a bracketed paste containing absolute filesystem path(s). The
        // drop in iTerm2 does NOT shift mouse focus, so we cannot require
        // `self.focus == Pane::Tree` for the gesture: the user can have
        // last clicked into the editor or the embedded terminal and still
        // expect the drop on the sidebar to import.
        //
        //   * Remote view: any path-shaped paste is an scp upload. There
        //     is no other reasonable thing the user could want, since the
        //     visible UI is a host list.
        //   * Explorer view: a path-shaped paste is an import only when
        //     focus is on the tree, otherwise we keep the current
        //     behaviour (typing a path string into the focused editor or
        //     terminal command line) because that is a legitimate use.
        // iTerm2's inline-image drag artefact ALWAYS short-circuits the
        // paste pipeline: a stray click-and-microdrag on an OSC-1337 cell
        // (activity-bar icon, welcome wordmark, no-repo / run-debug / SSH
        // hero) makes iTerm2 write the decoded PNG to $TMPDIR/iTerm2.<rand>.png
        // and re-inject the path as a bracketed paste. parse_dropped_paths
        // already filters those paths out of the import list, but without
        // an early-return here the fallthrough would still paste the raw
        // path string into the editor body (the user reported this as
        // "Pasted 67 chars" appearing in a freshly-opened CLAUDE.local.md
        // tab while they were trying to resize the sidebar near the
        // Explorer icon). Detect the artefact at the payload level and
        // silently drop the entire paste — no text, no import, no status.
        if parsed_drop_tokens(s)
            .iter()
            .any(|p| p.is_absolute() && is_iterm2_inline_image_drop(p))
        {
            return false;
        }
        let dropped = parse_dropped_paths(s);
        if !dropped.is_empty() {
            match self.sidebar_view {
                SidebarView::Remote if self.focus == Pane::Tree => {
                    self.import_paths_into_remote(&dropped);
                    return false;
                }
                SidebarView::Explorer if self.focus == Pane::Tree => {
                    self.import_paths_into_explorer(&dropped);
                    return false;
                }
                _ => {}
            }
        }
        // Remote-launched croft case: the path the user dragged from
        // their local Finder doesn't exist on this remote box, so the
        // strict parser above returned nothing. If the drop-relay env
        // is plumbed (set by the local-croft parent over the SSH
        // session) and the paste shape is path-like, request a reverse
        // pull through the relay.
        //
        // Two triggers gate the relay pull. Tree focus is the explicit one,
        // matching the strict branch above. The second, `is_pure_path_payload`,
        // recovers a genuine Finder drag: a drop arrives as a bracketed paste
        // and does NOT move keyboard focus to the tree, so a focus-only gate
        // silently dropped every drag where the user had last clicked the
        // terminal or editor. A real drop is nothing but absolute-path tokens,
        // whereas the text pastes the focus guard protects — a shell command or
        // code snippet that merely contains a `/...` token — always carry a
        // non-path token, so they still fall through to a normal paste rather
        // than being hijacked into a relay pull with no local file to fetch
        // (the regression seen on remote sessions opened from Termux).
        if self.drop_relay_active()
            && self.sidebar_view == SidebarView::Explorer
            && (self.focus == Pane::Tree || is_pure_path_payload(s))
        {
            let foreign = parse_foreign_dropped_paths(s);
            if !foreign.is_empty() {
                self.request_remote_pulls(&foreign);
                return false;
            }
        }
        if self.sidebar_view == SidebarView::Search && self.focus == Pane::Tree {
            // The panel can sit out of editing (Ctrl+Alt+F): a bracketed
            // paste is swallowed there instead of silently rewriting the
            // query the user is navigating away from.
            if self.search.editing {
                self.paste_str_into_search(s);
                self.status = format!("Pasted {} chars", s.chars().count());
            }
            return false;
        }
        // Source Control commit message box: bracketed paste must
        // populate it the same way Cmd+V via the key path does
        // (`handle_source_control_key` -> `source_control.insert_str`).
        // Without this branch, in the production setup where iTerm2
        // emits Cmd+V as a bracketed paste rather than a key event,
        // the payload silently vanishes when the user has the SC
        // sidebar focused.
        if self.sidebar_view == SidebarView::SourceControl
            && self.focus != Pane::Editor
            && self.focus != Pane::Terminal
        {
            self.source_control.insert_str(s);
            self.status = format!("Pasted {} chars", s.chars().count());
            return false;
        }
        match self.focus {
            Pane::Editor if self.is_notebook_view() => return self.paste_notebook_source(s),
            Pane::Editor => {
                if self.editor.diff.is_some() {
                    self.paste_diff_text(s);
                    return false;
                }
                self.editor.paste_str(s, self.paste_reindent);
                self.status = format!("Pasted {} chars", s.chars().count());
                return true;
            }
            Pane::Terminal => {
                if self.bottom_panel_tab == BottomPanelTab::DebugConsole {
                    // The DEBUG CONSOLE tab's REPL owns the paste; the hidden
                    // shell must not receive it.
                    self.run_debug.insert_repl(s);
                } else if self.terminal_find.is_some() {
                    // At the caret, like the clipboard key (#1729).
                    self.terminal_find_edit_at_caret(|t, at| {
                        crate::widgets::line_edit::insert_at(t, at, s)
                    });
                } else {
                    self.paste_terminal_input(s.as_bytes());
                }
            }
            Pane::Tree => {}
        }
        false
    }

    /// Ask the local-croft drop pump to fetch the user's macOS clipboard
    /// and stage it on this remote box. The drained pull resolves to a
    /// `paste_input` call on the embedded terminal — see `drain_remote_pulls`.
    pub(super) fn request_remote_clipboard(&mut self) {
        let Some(log_path) = self.relay_log_path() else {
            self.status = String::from("Cmd+V: drop relay vanished");
            return;
        };
        self.ensure_relay_dir();
        let request_id = Self::relay_request_id("clip");
        let mut line = String::from("clipboard\t");
        line.push_str(&request_id);
        line.push('\n');
        let terminal_uid = self.terminals.get(self.active_terminal).map(|t| t.uid());
        match append_to_relay_log(&log_path, &line) {
            Ok(()) => {
                self.pending_remote_pulls.push(PendingRemotePull {
                    request_id,
                    src_display: String::from("clipboard"),
                    basename: String::from("clipboard.txt"),
                    dest_dir: PathBuf::new(),
                    started_at: std::time::Instant::now(),
                    kind: RemotePullKind::Clipboard { terminal_uid },
                    open_after_forward: None,
                    remote_ipv6: false,
                });
                self.status = String::from("Cmd+V: fetching local Mac clipboard via croft relay");
            }
            Err(e) => {
                self.status = format!("Cmd+V: relay write failed: {e}");
            }
        }
    }

    /// Capture one key into the live recording. Recording control keys are
    /// excluded by the callers that own them (vim's `q`, the palette
    /// commands), so a macro can never contain the gesture that ends it.
    pub(super) fn record_macro_key(&mut self, key: crossterm::event::KeyEvent) {
        if let Some(rec) = self.macro_recording.as_mut() {
            rec.recorded.push_key(key);
        }
    }

    /// Hold back a recorded key that opened or went into the Command Palette
    /// (#952) until the palette closes: it then joins the macro with the rest
    /// of that palette session, so a palette command replays whole. The
    /// session that runs Macro: Start/Stop Recording never gets here with
    /// its Enter, because stopping drops the recording and what it held.
    /// One the palette was opened for without a key (a click) is dropped:
    /// replayed without the chord, its query would be typed into the file.
    /// So is one whose command took focus out of the editor, such as
    /// Terminal: Focus Terminal: the click that brings it back is not
    /// recorded, so a replay would type the keys after it into the shell.
    pub(super) fn hold_palette_macro_key(
        &mut self,
        key: crossterm::event::KeyEvent,
        palette_before: bool,
    ) {
        let open_now = self.command_palette.is_some();
        let in_editor = self.focus == Pane::Editor;
        let Some(rec) = self.macro_recording.as_mut() else {
            return;
        };
        if !palette_before {
            // The key that opened the palette starts a session that
            // replays; whatever an earlier one held was never closed by a
            // key, so it has nothing to replay.
            rec.palette_keys.clear();
            rec.palette_keys.push(key);
        } else if !rec.palette_keys.is_empty() {
            rec.palette_keys.push(key);
        } else {
            crate::output::push(
                "Macros",
                crate::output::OutputLevel::Info,
                &format!("skipped {key:?}: the palette was not opened from the keyboard"),
            );
        }
        if open_now {
            return;
        }
        let held = std::mem::take(&mut rec.palette_keys);
        if in_editor {
            for k in held {
                rec.recorded.push_key(k);
            }
        } else if !held.is_empty() {
            crate::output::push(
                "Macros",
                crate::output::OutputLevel::Info,
                "skipped a palette command that left the editor: recording captures the editor pane only",
            );
        }
    }

    /// Drop what a palette session held for the macro once the palette has
    /// closed without a key, as a click outside it or on a row does (#952):
    /// a session that is never closed from the keyboard has nothing that
    /// replays, and a later session must not pick its keys up.
    pub(super) fn drop_unkeyed_palette_macro_keys(&mut self) {
        if self.command_palette.is_none()
            && let Some(rec) = self.macro_recording.as_mut()
        {
            rec.palette_keys.clear();
        }
    }

    /// Start recording into `register` (vim `q{a-z}`) or into the unnamed
    /// last-recording slot (the palette command). Starting while already
    /// recording stops instead, so one gesture toggles.
    pub(super) fn start_macro_recording(&mut self, register: Option<char>) {
        if self.macro_recording.is_some() {
            self.stop_macro_recording();
            return;
        }
        self.macro_recording = Some(crate::macros::Recording {
            register,
            recorded: crate::macros::Macro::default(),
            palette_keys: Vec::new(),
        });
        // One source of truth: vim's `q` branches on this, and a copy the
        // machine kept for itself drifted whenever the palette was used.
        self.vim.set_recording(true);
        self.status = match register {
            Some(r) => format!("Recording macro into @{r}"),
            None => String::from("Recording macro"),
        };
    }

    /// Finish the live recording: it becomes the last macro either way, and
    /// a named register is also persisted. An empty recording is discarded
    /// rather than replacing a useful macro with a no-op.
    pub(super) fn stop_macro_recording(&mut self) {
        let Some(rec) = self.macro_recording.take() else {
            return;
        };
        self.vim.set_recording(false);
        if rec.recorded.is_empty() {
            self.status = String::from("Macro discarded (nothing recorded)");
            return;
        }
        let len = rec.recorded.len();
        if let Some(r) = rec.register {
            let name = r.to_string();
            self.macro_registers
                .insert(name.clone(), rec.recorded.clone());
            if let Err(e) =
                crate::macros::save_register(&self.macros_path, &name, rec.recorded.clone())
            {
                crate::output::push("Macros", crate::output::OutputLevel::Warn, &e);
            }
            // Written by croft itself: nothing for the config watch to reload.
            self.config_watch.note(&self.macros_path.clone());
            self.status = format!("Recorded {len} keys into @{r}");
        } else {
            self.status = format!("Recorded {len} keys");
        }
        self.macro_last = Some(rec.recorded);
    }

    /// Replay `mac` `count` times by feeding its keys back through
    /// `handle_key`. Guarded three ways: a re-entrancy flag (a macro cannot
    /// invoke itself), a total-key budget (a pathological count cannot spin
    /// the UI), and an abort on the first key that errors, which leaves the
    /// buffer at the abort point with earlier iterations intact.
    pub(super) fn replay_macro(&mut self, mac: crate::macros::Macro, count: usize) {
        const MAX_REPLAY_KEYS: usize = 100_000;
        if self.macro_replaying {
            self.status = String::from("Macro is already replaying");
            return;
        }
        if mac.is_empty() {
            self.status = String::from("Macro is empty");
            return;
        }
        let count = count.max(1);
        // Budget the steps actually fed, not the recorded step count:
        // `replay_steps` drops steps this build cannot replay, so `len()` is
        // an upper bound rather than the real total.
        let keys = mac.replay_steps();
        if keys.is_empty() {
            // Every step was one this build cannot replay (a macro from a
            // newer croft). Say so rather than reporting a successful run
            // of nothing.
            self.status = String::from("Macro has no steps this version can replay");
            return;
        }
        // A paste is one step but inserts all of its text, so its characters
        // count against the budget like typed ones.
        let per_run: usize = keys
            .iter()
            .map(|step| match step {
                crate::macros::Replay::Key(_) => 1,
                crate::macros::Replay::Paste(text) => text.chars().count().max(1),
            })
            .sum();
        let total = per_run.saturating_mul(count);
        if total > MAX_REPLAY_KEYS {
            self.status =
                format!("Macro would run {total} keys (limit {MAX_REPLAY_KEYS}) — refused");
            return;
        }
        self.macro_replaying = true;
        let mut done = 0usize;
        let mut aborted = None;
        'outer: for iteration in 0..count {
            // Break coalescing so a new iteration's opening keystrokes never
            // merge into the previous iteration's typing run. This bounds
            // iterations apart; it does NOT make one iteration one undo step
            // — `push_undo` coalesces only a typing run, so a macro
            // holding a delete plus an insert still undoes in two. Wrapping
            // the iteration in `Editor::begin_undo_group` would not do it
            // either: every vim command the macro runs ends that group (#934).
            self.editor.break_undo_coalescing();
            for step in &keys {
                match step {
                    crate::macros::Replay::Key(k) => {
                        if let Err(e) = self.handle_key(*k) {
                            aborted = Some((iteration + 1, e.to_string()));
                            break 'outer;
                        }
                    }
                    // Pasted, not typed, as it was recorded (#1464).
                    crate::macros::Replay::Paste(text) => self.handle_paste(text),
                }
            }
            done = iteration + 1;
        }
        self.macro_replaying = false;
        self.status = match aborted {
            Some((at, e)) => format!("Macro aborted on iteration {at}: {e}"),
            None if done == 1 => String::from("Macro replayed"),
            None => format!("Macro replayed {done}×"),
        };
    }

    /// Replay the last recording (palette "Macro: Replay Last", vim `@@`).
    pub(super) fn replay_last_macro(&mut self, count: usize) {
        match self.macro_last.clone() {
            Some(m) => self.replay_macro(m, count),
            None => self.status = String::from("No macro recorded yet"),
        }
    }

    /// Replay a named register (vim `@{a-z}`).
    pub(super) fn replay_macro_register(&mut self, register: char, count: usize) {
        match self.macro_registers.get(&register.to_string()).cloned() {
            Some(m) => {
                self.macro_last = Some(m.clone());
                self.replay_macro(m, count);
            }
            None => self.status = format!("Register @{register} is empty"),
        }
    }

    /// Add a cursor or copy/move every selected line block. Column
    /// selection gets first refusal on configurable Shift chords.
    fn handle_vertical_line_key(&mut self, key: KeyEvent) -> bool {
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let cmd = key
            .modifiers
            .intersects(KeyModifiers::SUPER | KeyModifiers::CONTROL);
        let copy = match self.column_select_mode {
            crate::prefs::ColumnSelectMode::VsCode => shift && alt,
            crate::prefs::ColumnSelectMode::ShiftAlt => shift && cmd && !alt,
        };
        match key.code {
            KeyCode::Up if cmd && alt && !shift => self.editor.add_cursor_above(),
            KeyCode::Down if cmd && alt && !shift => self.editor.add_cursor_below(),
            KeyCode::Up if copy => self.editor.duplicate_lines_up(),
            KeyCode::Down if copy => self.editor.duplicate_lines_down(),
            KeyCode::Up if alt && !shift && !cmd => self.editor.move_lines_up(),
            KeyCode::Down if alt && !shift && !cmd => self.editor.move_lines_down(),
            _ => return false,
        }
        true
    }

    /// The `(rows, cols)` a column-select key moves the box head (#1560): an
    /// arrow moves one row or column and PageUp/PageDown one screen, on
    /// Cmd/Ctrl+Shift+Alt (`column_select_mode` `vscode`, the default) or on
    /// Shift+Alt (`shift_alt`), whose Cmd/Ctrl+Shift+Alt Up/Down and
    /// PageUp/PageDown keep working while its Left/Right are Expand / Shrink
    /// Selection. While Column Selection Mode is on, plain Shift does the
    /// same. `None` for every other key.
    pub(super) fn column_select_key(&self, key: KeyEvent) -> Option<(isize, isize)> {
        let m = key.modifiers;
        let shift = m.contains(KeyModifiers::SHIFT);
        let alt = m.contains(KeyModifiers::ALT);
        let cmd = m.contains(KeyModifiers::SUPER) || m.contains(KeyModifiers::CONTROL);
        let shift_alt = self.column_select_mode == crate::prefs::ColumnSelectMode::ShiftAlt;
        let plain = shift_alt && shift && alt && !cmd;
        let chord = cmd && shift && alt;
        let mode = self.editor.column_selection_mode && shift && !cmd && !alt;
        if !plain && !chord && !mode {
            return None;
        }
        if shift_alt && chord && matches!(key.code, KeyCode::Left | KeyCode::Right) {
            return None;
        }
        let page = self.editor.column_select_page();
        Some(match key.code {
            KeyCode::Up => (-1, 0),
            KeyCode::Down => (1, 0),
            KeyCode::Left => (0, -1),
            KeyCode::Right => (0, 1),
            KeyCode::PageUp => (-page, 0),
            KeyCode::PageDown => (page, 0),
            _ => return None,
        })
    }

    /// View: Toggle Column Selection Mode (#1560): while on, Shift+arrows
    /// grow a column selection.
    pub(super) fn toggle_column_selection_mode(&mut self) {
        self.editor.column_selection_mode = !self.editor.column_selection_mode;
        self.status = format!(
            "Column Selection Mode {}",
            if self.editor.column_selection_mode {
                "on"
            } else {
                "off"
            }
        );
    }

    /// Type `c` into the active editor in the app's typing mode. The mode is
    /// copied first: a tab switched to in the same input batch has not had
    /// its `overwrite` flag synced by the draw yet.
    pub(super) fn type_char_in_editor(&mut self, c: char) {
        if self.editor.read_only {
            self.status = String::from("Assembly view is read-only");
            return;
        }
        self.editor.overwrite = self.overwrite_mode;
        self.editor.insert_char(c);
    }

    /// Flip Insert/Overwrite typing (the Insert key).
    pub(super) fn toggle_overwrite_mode(&mut self) {
        self.overwrite_mode = !self.overwrite_mode;
        self.editor.overwrite = self.overwrite_mode;
        // Text typed before and after the switch undo as separate steps.
        self.editor.break_undo_coalescing();
        self.status = format!(
            "{} mode",
            if self.overwrite_mode {
                "Overwrite"
            } else {
                "Insert"
            }
        );
    }

    /// Make the terminal's caret match the typing mode: in Vim mode a block
    /// in Normal/Visual, an underline while an operator is pending or in
    /// Replace mode, and a bar in Insert/Command/Search; outside Vim a block
    /// while the editor has focus in overwrite mode and a bar otherwise. The
    /// caret blinks unless croft blinks it itself (`software_cursor_blink`)
    /// or a screen reader wants it steady. Emitted only on a shape change.
    pub(super) fn sync_caret_style_to(&mut self, out: &mut impl std::io::Write) {
        const BAR: u8 = 0;
        const BLOCK: u8 = 1;
        const UNDERLINE: u8 = 2;
        let shape = if self.focus != Pane::Editor {
            BAR
        } else if self.vim.enabled {
            match self.vim.mode() {
                crate::vim::VimMode::Insert
                | crate::vim::VimMode::Command
                | crate::vim::VimMode::Search => BAR,
                crate::vim::VimMode::Replace => UNDERLINE,
                crate::vim::VimMode::Normal if self.vim.has_pending_operator() => UNDERLINE,
                _ => BLOCK,
            }
        } else if self.overwrite_mode {
            BLOCK
        } else {
            BAR
        };
        let blinking = !self.software_cursor_blink && !self.screen_reader;
        if (shape, blinking) == self.caret_style_sent {
            return;
        }
        self.caret_style_sent = (shape, blinking);
        let seq: &[u8] = match (shape, blinking) {
            (BLOCK, true) => b"\x1b[1 q",
            (BLOCK, false) => b"\x1b[2 q",
            (UNDERLINE, true) => b"\x1b[3 q",
            (UNDERLINE, false) => b"\x1b[4 q",
            (_, true) => b"\x1b[5 q",
            (_, false) => b"\x1b[6 q",
        };
        let _ = out.write_all(seq);
    }

    /// Step the gutter's line numbers through on, relative, interval and
    /// off (#1576), on every editor, and save the choice.
    pub(super) fn cycle_line_numbers(&mut self) {
        self.line_numbers = self.line_numbers.next();
        self.apply_view_prefs();
        self.status = format!("Line Numbers: {}", self.line_numbers.pref_id());
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_line_numbers(
                self.line_numbers.pref_id(),
            ));
        }
    }

    /// Give every open editor, in every split group, the current line
    /// number mode (#1576). A split beside the active one is on screen
    /// too, and nothing else resyncs it until focus next moves.
    pub(super) fn toggle_render_whitespace(&mut self) {
        self.whitespace_mode = self.whitespace_mode.next();
        self.apply_view_prefs();
        self.status = format!("Render Whitespace: {}", self.whitespace_mode.label());
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_render_whitespace(
                self.whitespace_mode.pref_id(),
            ));
        }
    }

    pub(super) fn toggle_bracket_colors(&mut self) {
        self.bracket_colors_enabled = !self.bracket_colors_enabled;
        self.apply_view_prefs();
        self.status = format!(
            "Bracket Pair Colorization: {}",
            if self.bracket_colors_enabled {
                "on"
            } else {
                "off"
            }
        );
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_bracket_colors(
                self.bracket_colors_enabled,
            ));
        }
    }

    pub(super) fn toggle_indent_guides(&mut self) {
        self.indent_guides = self.indent_guides.next();
        self.apply_view_prefs();
        self.status = format!("Indent Guides: {}", self.indent_guides.label());
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_indent_guides(
                self.indent_guides.pref_id(),
            ));
        }
    }

    pub(super) fn toggle_auto_close_pairs(&mut self) {
        self.auto_close_pairs = !self.auto_close_pairs;
        self.editor.auto_close_pairs = self.auto_close_pairs;
        self.status = format!(
            "Auto Closing Pairs: {}",
            if self.auto_close_pairs { "on" } else { "off" }
        );
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_auto_close_pairs(self.auto_close_pairs));
        }
    }

    /// VS Code's `editor.formatOnType` toggle (#254), persisted like the
    /// other editor preferences.
    pub(super) fn toggle_format_on_type(&mut self) {
        self.format_on_type = !self.format_on_type;
        self.status = if self.format_on_type {
            String::from("Format on Type: on")
        } else {
            String::from("Format on Type: off")
        };
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_format_on_type(self.format_on_type));
        }
    }

    /// Flip `editor.formatOnSave`, persist it, and report the new state.
    /// Persistence is skipped under test so the suite never writes the
    /// developer's `~/.config/croft/config.json` (mirrors the layout prefs).
    pub(super) fn toggle_format_on_save(&mut self) {
        self.format_on_save = !self.format_on_save;
        self.status = if self.format_on_save {
            String::from("Format on Save: on")
        } else {
            String::from("Format on Save: off")
        };
        if !cfg!(test) {
            self.report_unsaved_setting(crate::prefs::save_format_on_save(self.format_on_save));
        }
    }
}

/// Read the system clipboard. Used by the search input when Cmd+V arrives as
/// a key event rather than bracketed paste content.
pub(super) fn read_system_clipboard() -> Option<String> {
    crate::clipboard::read_string()
}

/// VS Code "Copy Relative Path" text: `path` relative to the workspace `root`,
/// or the absolute `path` when it lives outside the root (never a `../` walk).
/// Pure so the relativization is unit-tested without touching the clipboard.
pub(super) fn relative_clipboard_text(path: &Path, root: &Path) -> String {
    if path == root {
        return ".".to_owned();
    }
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// How long a relay copy waits for the pump to say the local machine had no
/// clipboard to write. The pump gives up reading a payload after 15 s, and
/// claims and answers each take one more SSH round trip.
pub(super) const RELAY_COPY_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// A copy sent home over the relay, kept until the pump's answer is due so
/// it can still go by OSC 52 if the local machine had no clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PendingRelayCopy {
    pub(super) request_id: String,
    pub(super) text: String,
    pub(super) started_at: std::time::Instant,
}

/// Where `App::copy_where_pasted` put a copy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CopyLanding {
    /// Queued home over the drop relay, to the machine the user types at.
    /// The relay sends no word back on whether that clipboard took it, so
    /// the status says it was sent, not that it landed.
    Local,
    /// This machine's clipboard.
    Clipboard,
    /// Only an OSC 52 sequence, which the host terminal may ignore.
    Osc52,
}

impl CopyLanding {
    /// What to add to a status line that already says the text was taken
    /// (`Deleted 3 lines`, `Cut 5 chars`) when it did not simply land on
    /// this machine's clipboard: nothing for that, where it went otherwise.
    pub(super) fn note(self) -> &'static str {
        match self {
            CopyLanding::Local => "; sent to the local clipboard",
            CopyLanding::Clipboard => "",
            CopyLanding::Osc52 => "; copied via OSC 52 (the host terminal decides)",
        }
    }

    /// The status line for copying `what`, saying honestly where it went.
    pub(super) fn status(self, what: &str) -> String {
        match self {
            CopyLanding::Local => format!("Sent {what} to the local clipboard"),
            CopyLanding::Clipboard => format!("Copied {what} to clipboard"),
            CopyLanding::Osc52 => format!("Copied {what} via OSC 52 (the host terminal decides)"),
        }
    }
}

pub(super) fn chord_status_text(op: char, count: usize) -> String {
    if count > 0 {
        format!("Pending: {op} (count {count})")
    } else {
        format!("Pending: {op}")
    }
}

pub(super) fn is_vim_chord_letter(key: KeyEvent, letter: char) -> bool {
    let KeyCode::Char(c) = key.code else {
        return false;
    };
    if c != letter {
        return false;
    }
    if key.modifiers.contains(KeyModifiers::SHIFT) || key.modifiers.contains(KeyModifiers::ALT) {
        return false;
    }
    key.modifiers.contains(KeyModifiers::SUPER) || key.modifiers.contains(KeyModifiers::CONTROL)
}

pub(super) fn is_vim_chord_g(key: KeyEvent) -> bool {
    is_vim_chord_letter(key, 'g')
}

pub(super) fn is_vim_chord_y(key: KeyEvent) -> bool {
    is_vim_chord_letter(key, 'y') && !is_editor_redo_key(key)
}

/// `Cmd+Shift+G` / `Ctrl+Shift+G`: the bottom of the file, or the line a
/// pending count names. Opt is rejected: `Cmd+Opt+Shift+G` is Debug: Switch
/// Session, which leaves the caret alone when no session runs (#2647).
pub(super) fn is_vim_goto_bottom(key: KeyEvent) -> bool {
    let KeyCode::Char(c) = key.code else {
        return false;
    };
    if !c.eq_ignore_ascii_case(&'g') {
        return false;
    }
    if !key.modifiers.contains(KeyModifiers::SHIFT) || key.modifiers.contains(KeyModifiers::ALT) {
        return false;
    }
    key.modifiers.contains(KeyModifiers::SUPER) || key.modifiers.contains(KeyModifiers::CONTROL)
}

pub(super) fn chord_digit_value(key: KeyEvent) -> Option<usize> {
    let KeyCode::Char(c) = key.code else {
        return None;
    };
    let d = c.to_digit(10)? as usize;
    if key.modifiers.contains(KeyModifiers::ALT) || key.modifiers.contains(KeyModifiers::SHIFT) {
        return None;
    }
    Some(d)
}

pub(super) fn cmd_only_digit_value(key: KeyEvent) -> Option<usize> {
    let d = chord_digit_value(key)?;
    if !key.modifiers.contains(KeyModifiers::SUPER) {
        return None;
    }
    Some(d)
}

pub(super) fn reverse_find(kind: crate::vim::FindKind) -> crate::vim::FindKind {
    use crate::vim::FindKind;
    match kind {
        FindKind::CharForward => FindKind::CharBackward,
        FindKind::CharBackward => FindKind::CharForward,
        FindKind::TillForward => FindKind::TillBackward,
        FindKind::TillBackward => FindKind::TillForward,
    }
}

/// Vertical / whole-file motions operate linewise under an operator (`dj`,
/// `dG`), unlike the charwise horizontal and word motions.
pub(super) fn vim_motion_is_linewise(motion: crate::vim::Motion) -> bool {
    use crate::vim::Motion;
    matches!(
        motion,
        Motion::Up
            | Motion::Down
            | Motion::FileStart
            | Motion::FileEnd
            | Motion::GotoLine(_)
            | Motion::DownFirstNonBlank
            | Motion::UpFirstNonBlank
            | Motion::LineUnderline
            | Motion::BufferPercent(_)
            | Motion::ViewportTop
            | Motion::ViewportMiddle
            | Motion::ViewportBottom
    )
}

/// A character or whole-line span an operator or text object resolves to.
/// Character spans are half-open `(row, char_col)` positions; line spans
/// are inclusive row ranges.
#[derive(Clone, Copy, Debug)]
pub(super) enum VimSpan {
    Chars {
        start: (usize, usize),
        end: (usize, usize),
    },
    Lines {
        first: usize,
        last: usize,
    },
}

/// Split an ex command into its first whitespace-delimited word and the
/// trimmed rest of the line.
/// Where a `/` / `?` search started, so incsearch can preview from there and
/// Esc can restore the cursor, selection and visual endpoint.
#[derive(Clone, Copy)]
pub(super) struct VimIncSearchOrigin {
    row: usize,
    col: usize,
    visual_cursor: Option<(usize, usize)>,
    selection: Option<((usize, usize), (usize, usize))>,
}

/// Parsed `:s/{pattern}/{replacement}/{flags}` command.
struct ExSubstitute {
    pattern: String,
    replacement: String,
    global: bool,
    ignore_case: bool,
    confirm: bool,
}

/// One line's precomputed matches for an interactive `:s///c`.
pub(super) struct VimSubstituteRow {
    row: usize,
    original: String,
    /// Byte ranges in `original` plus each match's expanded replacement.
    matches: Vec<(usize, usize, String)>,
}

/// Interactive `:s///c` confirmation state.
pub(super) struct VimSubstituteConfirm {
    rows: Vec<VimSubstituteRow>,
    row: usize,
    next_match: usize,
    output: String,
    copied_to: usize,
    done: Vec<(usize, String)>,
    replaced: usize,
    lines_changed: usize,
}

/// Parse `:s/pat/repl/flags` or `:substitute#pat#repl#flags`. Returns `None`
/// for any other Ex command (`:set`, `:sort`, `:split`, ...).
fn parse_ex_substitute(body: &str) -> Option<ExSubstitute> {
    let trimmed = body.trim_start();
    let rest = if let Some(rest) = trimmed.strip_prefix("substitute") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix('s') {
        rest
    } else {
        return None;
    };
    let sep = rest.chars().next()?;
    if sep.is_alphanumeric() || sep.is_whitespace() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in rest.chars().skip(1) {
        if escaped {
            if ch == sep {
                current.push(sep);
            } else {
                current.push('\\');
                current.push(ch);
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == sep && parts.len() < 2 {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    let (pattern, replacement, flags) = match parts.len() {
        0 => (std::mem::take(&mut current), String::new(), String::new()),
        1 => (parts.remove(0), std::mem::take(&mut current), String::new()),
        _ => (
            parts.remove(0),
            parts.remove(0),
            std::mem::take(&mut current),
        ),
    };
    let mut global = false;
    let mut ignore_case = false;
    let mut confirm = false;
    for flag in flags.chars() {
        match flag {
            'g' => global = true,
            'i' => ignore_case = true,
            'c' => confirm = true,
            _ => {}
        }
    }
    Some(ExSubstitute {
        pattern,
        replacement,
        global,
        ignore_case,
        confirm,
    })
}

/// Expand a Vim substitute replacement (`&`, `\0`–`\9`, `\\`, `\&`, `\n`).
fn expand_substitute_replacement(replacement: &str, caps: &regex::Captures<'_>) -> String {
    let mut out = String::new();
    let mut chars = replacement.chars();
    while let Some(c) = chars.next() {
        match c {
            '&' => {
                if let Some(m) = caps.get(0) {
                    out.push_str(m.as_str());
                }
            }
            '\\' => match chars.next() {
                Some('&') => out.push('&'),
                Some('\\') => out.push('\\'),
                Some('n') | Some('r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(d @ '0'..='9') => {
                    if let Some(m) = caps.get((d as u8 - b'0') as usize) {
                        out.push_str(m.as_str());
                    }
                }
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    out
}

/// Apply every precomputed match on one line.
fn substitute_line_all(original: &str, matches: &[(usize, usize, String)]) -> String {
    let mut out = String::with_capacity(original.len());
    let mut copied = 0usize;
    for (start, end, replacement) in matches {
        if *start < copied || *end > original.len() {
            continue;
        }
        out.push_str(&original[copied..*start]);
        out.push_str(replacement);
        copied = *end;
    }
    out.push_str(&original[copied..]);
    out
}

fn confirm_status_text(state: &VimSubstituteConfirm) -> String {
    let Some(row) = state.rows.get(state.row) else {
        return String::new();
    };
    let Some((_, _, replacement)) = row.matches.get(state.next_match) else {
        return String::new();
    };
    format!(
        "replace with {} (y/n/a/q/l)",
        replacement.replace('\n', "\\n")
    )
}

fn confirm_accept_match(state: &mut VimSubstituteConfirm) {
    let row_len = state.rows[state.row].matches.len();
    if state.next_match >= row_len {
        return;
    }
    let (start, end, replacement) = {
        let (s, e, r) = &state.rows[state.row].matches[state.next_match];
        (*s, *e, r.clone())
    };
    if start >= state.copied_to {
        state
            .output
            .push_str(&state.rows[state.row].original[state.copied_to..start]);
    }
    state.output.push_str(&replacement);
    state.copied_to = end;
    state.replaced += 1;
    state.next_match += 1;
}

/// Finalize the current row and move to the next. Returns true when the
/// current row was the last.
fn confirm_advance(state: &mut VimSubstituteConfirm) -> bool {
    let row = state.rows[state.row].row;
    let original = state.rows[state.row].original.clone();
    if state.copied_to <= original.len() {
        state.output.push_str(&original[state.copied_to..]);
    }
    if state.output != original {
        state.done.push((row, state.output.clone()));
        state.lines_changed += 1;
    }
    state.output.clear();
    state.copied_to = 0;
    state.next_match = 0;
    state.row += 1;
    state.row >= state.rows.len()
}

fn confirm_skip_match(state: &mut VimSubstituteConfirm) -> bool {
    if state.next_match < state.rows[state.row].matches.len() {
        state.next_match += 1;
    }
    if state.next_match >= state.rows[state.row].matches.len() {
        confirm_advance(state)
    } else {
        false
    }
}

fn confirm_accept_all(state: &mut VimSubstituteConfirm) -> bool {
    loop {
        while state.next_match < state.rows[state.row].matches.len() {
            confirm_accept_match(state);
        }
        if confirm_advance(state) {
            return true;
        }
    }
}

/// Stop confirming: keep what was already accepted in the current row; the
/// rest of that row and later rows stay original.
fn confirm_stop(state: &mut VimSubstituteConfirm) {
    let row = state.rows[state.row].row;
    let original = state.rows[state.row].original.clone();
    let mut finished = std::mem::take(&mut state.output);
    if state.copied_to <= original.len() {
        finished.push_str(&original[state.copied_to..]);
    }
    if finished != original {
        state.done.push((row, finished));
        state.lines_changed += 1;
    }
    state.copied_to = 0;
    state.next_match = 0;
    state.row = state.rows.len();
}

/// Complete `token` against `candidates`: the unique match, or the longest
/// common prefix of several matches (`None` when nothing matches).
fn complete_prefix(token: &str, candidates: &[&str]) -> Option<String> {
    let matches: Vec<String> = candidates
        .iter()
        .filter(|c| c.starts_with(token))
        .map(|c| (*c).to_string())
        .collect();
    match matches.len() {
        0 => None,
        1 => Some(matches[0].clone()),
        _ => Some(common_prefix(&matches)),
    }
}

/// The longest common character prefix of `items`.
fn common_prefix(items: &[String]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let first_chars: Vec<char> = first.chars().collect();
    let mut shared = first_chars.len();
    for item in &items[1..] {
        shared = shared.min(
            first_chars
                .iter()
                .zip(item.chars())
                .take_while(|(a, b)| **a == *b)
                .count(),
        );
    }
    first_chars.into_iter().take(shared).collect()
}

fn split_ex_verb(text: &str) -> (&str, &str) {
    let trimmed = text.trim_start();
    match trimmed.find(char::is_whitespace) {
        Some(i) => (&trimmed[..i], trimmed[i..].trim()),
        None => (trimmed, ""),
    }
}

/// Whether `verb` is one of Vim's Ex abbreviations for `full` (`:vs[plit]`
/// accepts `vs`, `vsp`, `vspl`, `vspli` and `vsplit`). Two letters is the
/// shortest abbreviation Vim allows for these commands; this keeps `:s`
/// (substitute) and one-letter typos out of the split branches.
fn is_ex_abbrev(verb: &str, full: &str) -> bool {
    verb.len() >= 2 && full.starts_with(verb)
}

/// Parse an ex range like `1,5`, `.,$`, `2,$` from the front of `text`,
/// leaving the rest of the command in the returned slice. Endpoints are
/// 1-based line numbers, `.` (the cursor line) or `$` (the last line).
fn parse_ex_line_range<'a>(
    text: &'a str,
    last_row: usize,
    cursor_row: usize,
) -> Option<((usize, usize), &'a str)> {
    fn endpoint<'b>(s: &'b str, last_row: usize, cursor_row: usize) -> Option<(usize, &'b str)> {
        if let Some(rest) = s.strip_prefix('.') {
            return Some((cursor_row, rest));
        }
        if let Some(rest) = s.strip_prefix('$') {
            return Some((last_row, rest));
        }
        let digits: &str = {
            let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            &s[..end]
        };
        if digits.is_empty() {
            return None;
        }
        let n: usize = digits.parse().ok()?;
        Some((n.saturating_sub(1).min(last_row), &s[digits.len()..]))
    }
    let comma = {
        // Only look before the first whitespace or command letter.
        let head = text.find(|c: char| c.is_whitespace()).unwrap_or(text.len());
        text[..head].find(',')?
    };
    let (a, _) = endpoint(&text[..comma], last_row, cursor_row)?;
    let (b, rest) = endpoint(&text[comma + 1..], last_row, cursor_row)?;
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    Some(((lo, hi), rest))
}

/// Parse `:y` / `:yank` / `:d` / `:delete` with an optional register target
/// (`:%y+`, `:%y a`, `:1,3d_`). Returns `Some((is_yank, optional_reg))`.
fn parse_ex_yank_or_delete(verb: &str, arg: &str) -> Option<(bool, Option<char>)> {
    let (is_yank, tail) = if matches!(verb, "y" | "yank") {
        (true, arg)
    } else if matches!(verb, "d" | "delete") {
        (false, arg)
    } else if let Some(r) = verb.strip_prefix('y')
        && r.chars().count() == 1
        && r.chars()
            .next()
            .is_some_and(|c| matches!(c, '+' | '*' | '_' | '"' | '-'))
        && arg.is_empty()
    {
        (true, r)
    } else if let Some(r) = verb.strip_prefix('d')
        && r.chars().count() == 1
        && r.chars()
            .next()
            .is_some_and(|c| matches!(c, '+' | '*' | '_' | '"' | '-'))
        && arg.is_empty()
    {
        (false, r)
    } else {
        return None;
    };
    let reg = if tail.is_empty() {
        None
    } else {
        let mut chars = tail.chars();
        let c = chars.next()?;
        if chars.next().is_none()
            && matches!(c, '"' | '-' | '+' | '*' | '_' | '0'..='9' | 'a'..='z' | 'A'..='Z')
        {
            Some(c)
        } else {
            return None;
        }
    };
    Some((is_yank, reg))
}

/// `f`/`t`/`e`/`$`/`%` land on a char that the operator should include, so
/// the deletion range needs to extend one past the landing column (#1041).
/// Backward `F`/`T` are exclusive in standard Vim and handled by
/// `vim_char_span_for_motion`.
pub(super) fn vim_motion_is_forward_inclusive(motion: crate::vim::Motion) -> bool {
    use crate::vim::{FindKind, Motion};
    matches!(
        motion,
        Motion::WordEnd
            | Motion::WordEndBig
            | Motion::WordEndBackward
            | Motion::WordEndBackwardBig
            | Motion::LineEnd
            | Motion::LastNonBlank
            | Motion::MatchingBracket
            | Motion::Find(FindKind::CharForward | FindKind::TillForward, _)
    )
}

pub(super) fn is_plain_letter(key: KeyEvent, letter: char) -> bool {
    let KeyCode::Char(c) = key.code else {
        return false;
    };
    if c != letter {
        return false;
    }
    !(key.modifiers.contains(KeyModifiers::CONTROL)
        || key.modifiers.contains(KeyModifiers::SUPER)
        || key.modifiers.contains(KeyModifiers::ALT))
}

/// Option on macOS or Ctrl without Cmd on Linux (#909). Single and
/// multi-caret word deletion use the same modifier.
fn is_word_modifier(modifiers: KeyModifiers) -> bool {
    modifiers.contains(KeyModifiers::ALT)
        || modifiers.contains(KeyModifiers::CONTROL) && !modifiers.contains(KeyModifiers::SUPER)
}

/// The multi-caret motion `key` asks for when `multi_cursor_persist` is on,
/// and whether Shift extends the selection: arrows, PageUp/PageDown,
/// Alt/Ctrl+Left/Right word-wise (Alt is the word modifier on macOS and Linux,
/// as in the single-caret path), Home and End. Chords that mean something else
/// on the way in — Alt+Up/Down moves a line, Cmd+Alt adds a caret,
/// Shift+Alt+Left/Right grows a selection, Cmd+Home/End jumps to the file's
/// ends — are left to their own handlers, so the preference only ever takes
/// plain movement.
fn multi_caret_motion(key: KeyEvent) -> Option<(crate::widgets::editor::CaretMotion, bool)> {
    use crate::widgets::editor::CaretMotion;
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if key.modifiers.contains(KeyModifiers::SUPER) {
        return None;
    }
    match key.code {
        KeyCode::Up if !ctrl && !alt => Some((CaretMotion::Up, shift)),
        KeyCode::Down if !ctrl && !alt => Some((CaretMotion::Down, shift)),
        KeyCode::PageUp if !ctrl && !alt => Some((CaretMotion::PageUp, shift)),
        KeyCode::PageDown if !ctrl && !alt => Some((CaretMotion::PageDown, shift)),
        KeyCode::Left if !(alt && shift) => Some((
            if alt || ctrl {
                CaretMotion::WordLeft
            } else {
                CaretMotion::Left
            },
            shift,
        )),
        KeyCode::Right if !(alt && shift) => Some((
            if alt || ctrl {
                CaretMotion::WordRight
            } else {
                CaretMotion::Right
            },
            shift,
        )),
        KeyCode::Home if !ctrl && !alt => Some((CaretMotion::Home, shift)),
        KeyCode::End if !ctrl && !alt => Some((CaretMotion::End, shift)),
        _ => None,
    }
}
