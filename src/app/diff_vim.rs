//! Read-only Vim support for the diff view.
//!
//! The diff pane is not an editable buffer, so it cannot reuse the text
//! editor's action application. It shares the same [`crate::vim::VimState`]
//! key parser (counts, motions, operators, Visual modes, search, Ex and
//! window prefixes) and maps only safe read-only intents onto [`DiffData`]'s
//! cursor and selection. Any editing intent is refused with a status message
//! and the mode machine is forced back to Normal so it can never leak a key
//! into the hidden text buffer behind the diff tab.

use super::editor_input::{reverse_find, vim_motion_is_forward_inclusive, vim_motion_is_linewise};
use super::*;
use crate::search::SearchOpts;
use crate::vim::{
    FindKind, Motion, Op, PageMove, SearchDir, Target, VimAction, VimKeyResult, VimMode,
};
use crate::widgets::diff::{DiffCursor, DiffFindState, DiffMatch, DiffSide};

/// The largest number of diff hunk overwrite/revert edits kept for `u` /
/// `Ctrl+U`; older entries fall off the bottom of the undo stack.
const DIFF_EDIT_HISTORY_LIMIT: usize = 32;

/// One diff-view hunk edit that rewrote a file on disk, with the exact bytes
/// before and after so undo/redo restores the file without re-deriving a
/// patch (works for Source Control reverts and two-file overwrites alike).
pub(super) struct DiffEdit {
    path: std::path::PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
    label: String,
}

/// What identifies the diff view an undo/redo stack belongs to. Only the
/// views whose hunk actions rewrite a file on disk (`TwoFiles`, Source
/// Control's `HeadVsWorking`, and the fixed-left working compare view) have
/// a key. Keeping this small matters: `diff_history_status` runs every frame,
/// while other sources — notably `FixedLeft`, which embeds the whole left
/// snapshot — may hold large text and must never be cloned into a key or
/// stack comparison.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum DiffHistoryKey {
    TwoFiles {
        left_path: std::path::PathBuf,
        right_path: std::path::PathBuf,
    },
    HeadVsWorking {
        root: std::path::PathBuf,
        rel: String,
        left_path: std::path::PathBuf,
        right_path: std::path::PathBuf,
    },
    WorkingCompare {
        left_path: std::path::PathBuf,
        right_path: std::path::PathBuf,
    },
}

/// Build the lightweight history key for a diff view that can record hunk
/// edits, or `None` for views whose hunks never rewrite disk (`Static`,
/// `FixedLeft`, `GitCommand`).
fn diff_history_key(diff: &crate::widgets::diff::DiffData) -> Option<DiffHistoryKey> {
    use crate::widgets::diff::DiffSource;
    // 交换左右后方向敏感的 hunk 写回关闭，undo/redo 栈也不属于当前方向。
    if diff.swapped && !matches!(diff.source, DiffSource::TwoFiles) {
        return None;
    }
    match &diff.source {
        DiffSource::TwoFiles => Some(DiffHistoryKey::TwoFiles {
            left_path: diff.left_path.clone(),
            right_path: diff.right_path.clone(),
        }),
        DiffSource::HeadVsWorking { root, rel } => Some(DiffHistoryKey::HeadVsWorking {
            root: root.clone(),
            rel: rel.clone(),
            left_path: diff.left_path.clone(),
            right_path: diff.right_path.clone(),
        }),
        DiffSource::WorkingCompare { .. } => Some(DiffHistoryKey::WorkingCompare {
            left_path: diff.left_path.clone(),
            right_path: diff.right_path.clone(),
        }),
        DiffSource::Static | DiffSource::FixedLeft { .. } | DiffSource::GitCommand { .. } => None,
    }
}

/// Whether `diff` is the view `key` was recorded for, compared by reference
/// so the per-frame status check allocates nothing and never clones a
/// `FixedLeft` snapshot.
fn diff_history_key_matches(diff: &crate::widgets::diff::DiffData, key: &DiffHistoryKey) -> bool {
    use crate::widgets::diff::DiffSource;
    if diff.swapped && !matches!(diff.source, DiffSource::TwoFiles) {
        return false;
    }
    match (key, &diff.source) {
        (
            DiffHistoryKey::TwoFiles {
                left_path,
                right_path,
            },
            DiffSource::TwoFiles,
        ) => {
            // 两文件 diff 交换左右后只是显示方向互换，写回与 undo 记录按
            // 绝对路径还原文件内容，同一对文件（左右互换亦算）共享同一个
            // undo/redo 栈，避免交换后突然不能撤销或丢失已有历史。
            (*left_path == diff.left_path && *right_path == diff.right_path)
                || (*left_path == diff.right_path && *right_path == diff.left_path)
        }
        (
            DiffHistoryKey::HeadVsWorking {
                root: key_root,
                rel,
                left_path,
                right_path,
            },
            DiffSource::HeadVsWorking {
                root,
                rel: diff_rel,
            },
        ) => {
            key_root == root
                && rel == diff_rel
                && *left_path == diff.left_path
                && *right_path == diff.right_path
        }
        (
            DiffHistoryKey::WorkingCompare {
                left_path,
                right_path,
            },
            DiffSource::WorkingCompare { .. },
        ) => *left_path == diff.left_path && *right_path == diff.right_path,
        _ => false,
    }
}

/// Put a refused edit back at the head of the stack it came from.
fn keep_diff_edit(history: &mut DiffEditHistory, edit: DiffEdit, undo: bool) {
    if undo {
        history.undo.push(edit);
    } else {
        history.redo.push(edit);
    }
}

/// Undo/redo stacks for diff-view hunk overwrites/reverts (`u` / `Ctrl+U`
/// and the header buttons). Kept on `App` so a view rebuild after the file
/// write does not lose it.
#[derive(Default)]
pub(super) struct DiffEditHistory {
    key: Option<DiffHistoryKey>,
    undo: Vec<DiffEdit>,
    redo: Vec<DiffEdit>,
}

/// Where an in-progress `/` / `?` or `:` command in a diff started, so
/// incsearch can preview from there and Esc can restore the cursor,
/// selection and Visual endpoint.
pub(super) struct DiffIncSearchOrigin {
    cursor: Option<DiffCursor>,
    selection: Option<crate::widgets::diff::DiffSelection>,
    visual_anchor: Option<(usize, usize)>,
    visual_cursor: Option<(usize, usize)>,
}

/// Whether `key` is the diff view's jump-between-changes chord: Alt+Up
/// (previous hunk) or Alt+Down (next hunk). Diff views own these chords
/// regardless of Vim mode: there is no Vim on/off distinction.
pub(super) fn is_diff_change_jump_key(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Up | KeyCode::Down) && key.modifiers == KeyModifiers::ALT
}

/// Whether `key` is the diff view's overwrite-hunk chord: Alt+Right (left
/// overwrites right) or Alt+Left (right overwrites left). Diff views own
/// these chords regardless of Vim mode.
pub(super) fn is_diff_overwrite_hunk_key(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Left | KeyCode::Right) && key.modifiers == KeyModifiers::ALT
}

/// Whether `key` is the diff view's undo-hunk-edit chord: bare `u` (or
/// `Shift+U`), matching the lowercase hunk shortcuts. It does not fire while
/// Vim is taking text input or a pending prefix, where `u` must type.
pub(super) fn is_diff_undo_key(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&'u'))
        && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
}

/// Whether `key` is the diff view's redo-hunk-edit chord: `Ctrl+U`.
pub(super) fn is_diff_redo_key(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&'u'))
        && key.modifiers == KeyModifiers::CONTROL
}

fn diff_action_is_search(action: &VimAction) -> bool {
    match action {
        VimAction::Search { .. } | VimAction::SearchWord { .. } => true,
        VimAction::Register { action, .. } => diff_action_is_search(action),
        _ => false,
    }
}

impl App {
    /// Drop Vim state that belongs to a different kind of editor view.
    ///
    /// Diff tabs are read-only: Insert / Replace / Visual Block left over
    /// from another tab must not reach the hidden buffer, and a Visual mode
    /// whose diff selection no longer exists is stale. Conversely, when
    /// leaving a diff Visual selection for an editable tab, clear the
    /// leftover mode before any key can act on the text buffer.
    /// 非文本只读视图（diff 的无效模式、COMMITS）接管时，把文本标签遗留的
    /// 全部 Vim 临态收口清理：挂起的 remap / 窗口前缀、Insert / Replace 记录、
    /// Visual Block 多光标与块插入标记、incsearch 预览、`:s///c` 交互确认、
    /// overwrite 模式，并回到 Normal。先 drop block editor：Visual Block 与
    /// 块插入所属的旧标签身份记入 `vim_block_dirty`，切回该标签时只折叠它
    /// 留下的多光标，不误清其它后台文本标签有意保留的普通选区/多光标。
    fn vim_drop_text_view_mode(&mut self) {
        self.vim_drop_block_editor();
        self.vim_clear_transient_state(true);
        if self.vim.mode() != crate::vim::VimMode::Normal || self.vim.has_pending() {
            self.vim.force_normal();
        }
        // 文本标签的 Vim 变更到此结束：关闭所有分组/标签仍打开的撤销组，
        // 避免切回后跳过 Vim 的编辑（如鼠标粘贴）并入旧的 Insert 撤销步。
        self.end_vim_undo_groups();
    }

    pub(super) fn vim_normalize_for_current_view(&mut self) {
        use VimMode::*;
        // A block dropped while another editor was active leaves its
        // `vim_block_select` selection and extra carets behind on the old
        // editor. Clear them as soon as that editor is active again, before
        // a key like `i` can type into every row of the stale block.
        if let Some(current) = self.vim_editor_identity()
            && let Some(pos) = self
                .vim_block_dirty
                .iter()
                .position(|owner| owner == &current)
        {
            self.vim_block_dirty.swap_remove(pos);
            self.editor.collapse_carets();
            self.editor.clear_selection();
        }
        if self.editor.diff.is_some() {
            let invalid = match self.vim.mode() {
                Normal | Command | Search => false,
                Visual | VisualLine => self
                    .editor
                    .diff
                    .as_ref()
                    .is_some_and(|d| d.selection.is_none()),
                Insert | Replace | VisualBlock => true,
            };
            if invalid {
                self.vim_drop_text_view_mode();
                if let Some(diff) = self.editor.diff.as_mut() {
                    diff.clear_selection();
                }
            }
        } else if self.editor.read_only
            && matches!(self.vim.mode(), Insert | Replace | VisualBlock)
        {
            // 只读文本视图（生成的汇编）：从其他标签带过来的 Insert /
            // Replace / Visual Block 临态不能写进只读缓冲区，切到该视图时
            // 回到 Normal。普通 Visual 仍可用于选择与复制。
            self.vim_drop_text_view_mode();
        } else if self.editor.commit_graph_view {
            // COMMITS 是非文本视图：关闭文本标签或切换标签使它成为活动页
            // 时，无条件清掉文本标签遗留的全部 Vim 临态（含 `:s///c` 确认、
            // 块插入、incsearch、remap 等与 mode 无关的状态），并回到 Normal。
            self.vim_drop_text_view_mode();
        } else {
            let stale = !self.vim_block_insert
                && match self.vim.mode() {
                    Visual | VisualLine => self.editor.selection.is_none(),
                    // `vim_block_select` leaves `editor.selection` empty when
                    // the block starts or ends on an empty line, so a block
                    // is stale only when its own anchor/head are gone too.
                    // The anchor/head live on App, not the editor, so a
                    // tab switch without `leave_editor_tab` (mouse tab click,
                    // Cmd+number, quick open) leaves them pointing at the
                    // old buffer: drop the block when its editor identity no
                    // longer matches the active one.
                    VisualBlock => {
                        self.vim_block_editor != self.vim_editor_identity()
                            || (self.editor.selection.is_none()
                                && self.vim_block_anchor.is_none()
                                && self.vim_block_head.is_none())
                    }
                    _ => false,
                };
            if stale {
                self.vim_drop_block_editor();
                self.vim.force_normal();
                self.vim_visual_line = false;
                self.vim_visual_block = false;
                self.vim_block_anchor = None;
                self.vim_block_head = None;
                self.editor.collapse_carets();
                self.status.clear();
            }
        }
    }

    /// Forget the Visual Block owner and clear its selection and extra
    /// carets from the active editor. When the block belonged to another
    /// editor, remember its identity so the cleanup runs when the reader
    /// returns there.
    fn vim_drop_block_editor(&mut self) {
        let Some(owner) = self.vim_block_editor.take() else {
            return;
        };
        if self.vim_editor_identity().as_ref() == Some(&owner) {
            self.editor.collapse_carets();
            self.editor.clear_selection();
        } else if !self.vim_block_dirty.contains(&owner) {
            self.vim_block_dirty.push(owner);
        }
    }

    /// Route a key in a diff view: Vim owns it when enabled, else the
    /// view's original scroll/copy/hunk handler keeps working unchanged.
    pub(super) fn route_diff_key(&mut self, key: KeyEvent) {
        // Alt+Down / Alt+Up 和 Alt+Right / Alt+Left 是 Diff 视图自身的 hunk
        // 快捷键，在 Vim 开/关及右栏内联编辑态下均优先生效（避免右栏编辑态
        // 截走后被 handle_diff_edit_key 忽略而静默失效）。执行前先退出右栏
        // 编辑选区与 Vim 临态。
        if is_diff_change_jump_key(key) {
            self.reset_vim_for_diff_chord();
            if let Some(diff) = self.editor.diff.as_mut()
                && diff.is_editing_right()
            {
                diff.clear_selection();
            }
            self.jump_diff_change(key.code == KeyCode::Down);
            self.diff_vim_after_change_jump();
            return;
        }
        if is_diff_overwrite_hunk_key(key) {
            self.reset_vim_for_diff_chord();
            if let Some(diff) = self.editor.diff.as_mut()
                && diff.is_editing_right()
            {
                diff.clear_selection();
            }
            if key.code == KeyCode::Right {
                self.overwrite_hunk_left_to_right();
            } else {
                self.overwrite_hunk_right_to_left();
            }
            return;
        }
        // 右侧编辑中（#1604）：编辑键优先。普通字符（含 u / s / r）由
        // handle_diff_edit_key 插入正文，撤销/重做走编辑器自己的 undo/redo；
        // F7 / Shift+F7 与 main 一致地跳到下一个/上一个变更并结束编辑。
        if !self.vim_diff_active()
            && self
                .editor
                .diff
                .as_ref()
                .is_some_and(|d| d.is_editing_right())
        {
            if matches!(key.code, KeyCode::F(7)) {
                self.reset_vim_for_diff_chord();
                if let Some(diff) = self.editor.diff.as_mut() {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        diff.jump_prev_change();
                    } else {
                        diff.jump_next_change();
                    }
                }
                return;
            }
            self.handle_diff_key(key);
            return;
        }
        // F7 / Shift+F7 were retired from diff views: swallow them so they
        // never fall through to the hidden text buffer or the editor's
        // gutter-change jump. Conflict buffers and the merge editor keep
        // F7 / Shift+F7.
        if matches!(key.code, KeyCode::F(7)) {
            return;
        }
        // u / Ctrl+U undo and redo the last diff hunk overwrite/revert; the
        // header's ↶ / ↷ buttons share these actions. They work with Vim on
        // or off, except while Vim's command/search line or a pending
        // count/prefix/operator owns the keyboard (`:noh`, `/update`, `fu`).
        if is_diff_undo_key(key) || is_diff_redo_key(key) {
            if self.vim_diff_active() && self.vim.has_half_typed_command() {
                self.handle_diff_vim_key(key);
                return;
            }
            self.reset_vim_for_diff_chord();
            if is_diff_undo_key(key) {
                self.undo_diff_hunk_edit();
            } else {
                self.redo_diff_hunk_edit();
            }
            return;
        }
        if self.vim_diff_active() {
            self.handle_diff_vim_key(key);
        } else {
            self.handle_diff_key(key);
        }
    }

    /// `(can_undo, can_redo)` for the active diff view's hunk-edit history.
    /// A stack recorded for another diff view never advertises itself here.
    pub(super) fn diff_history_status(&self) -> (bool, bool) {
        let Some(diff) = self.editor.diff.as_ref() else {
            return (false, false);
        };
        let Some(key) = self.diff_edit_history.key.as_ref() else {
            return (false, false);
        };
        if !diff_history_key_matches(diff, key) {
            return (false, false);
        }
        (
            !self.diff_edit_history.undo.is_empty(),
            !self.diff_edit_history.redo.is_empty(),
        )
    }

    /// Point the history at the active diff view, dropping any entries from
    /// a different view when the active view records an edit of its own.
    /// Returns false when no recordable diff view is open, leaving an
    /// existing history intact so returning to that diff keeps its stack.
    fn sync_diff_edit_history(&mut self) -> bool {
        let Some(diff) = self.editor.diff.as_ref() else {
            return false;
        };
        let Some(key) = diff_history_key(diff) else {
            return false;
        };
        // 用 diff_history_key_matches 判断是否同一视图：TwoFiles 交换左右
        // 后路径顺序相反，但仍属于同一对文件与同一个 undo/redo 栈。
        if !self
            .diff_edit_history
            .key
            .as_ref()
            .is_some_and(|old| diff_history_key_matches(diff, old))
        {
            self.diff_edit_history = DiffEditHistory {
                key: Some(key),
                ..DiffEditHistory::default()
            };
        }
        true
    }

    /// Remember one hunk overwrite/revert that rewrote `path` on disk.
    /// Called after the write succeeded, while the diff view is still open;
    /// edits made from a plain editor tab (no diff view) are not recorded.
    pub(super) fn push_diff_edit(
        &mut self,
        path: std::path::PathBuf,
        before: Vec<u8>,
        after: Vec<u8>,
        label: String,
    ) {
        if before == after || !self.sync_diff_edit_history() {
            return;
        }
        self.diff_edit_history.undo.push(DiffEdit {
            path,
            before,
            after,
            label,
        });
        if self.diff_edit_history.undo.len() > DIFF_EDIT_HISTORY_LIMIT {
            self.diff_edit_history.undo.remove(0);
        }
        self.diff_edit_history.redo.clear();
    }

    pub(super) fn undo_diff_hunk_edit(&mut self) {
        self.diff_history_step(true);
    }

    pub(super) fn redo_diff_hunk_edit(&mut self) {
        self.diff_history_step(false);
    }

    fn diff_history_step(&mut self, undo: bool) {
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        // A stack recorded for another diff view (or for a view that can
        // never record hunk edits) never runs here, and asking this view to
        // undo/redo must not discard that other view's history: only
        // `push_diff_edit` swaps the stack when this view records an edit of
        // its own.
        let matches = self
            .diff_edit_history
            .key
            .as_ref()
            .is_some_and(|key| diff_history_key_matches(diff, key));
        if !matches {
            self.status = String::from(if undo {
                "Nothing to undo"
            } else {
                "Nothing to redo"
            });
            return;
        }
        let popped = if undo {
            self.diff_edit_history.undo.pop()
        } else {
            self.diff_edit_history.redo.pop()
        };
        let Some(edit) = popped else {
            self.status = String::from(if undo {
                "Nothing to undo"
            } else {
                "Nothing to redo"
            });
            return;
        };
        let verb = if undo { "Undo" } else { "Redo" };
        let name = edit
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| edit.path.display().to_string());
        // A dirty text buffer for the target would diverge from the bytes
        // this step writes, and saving it later would clobber the step.
        if self.unsaved_text_in_any_group(&edit.path).is_some() {
            self.status = format!("{verb} blocked: {name} has unsaved changes");
            keep_diff_edit(&mut self.diff_edit_history, edit, undo);
            return;
        }
        // Never follow a symlink (or other non-regular file) swapped in for
        // the edited path: refuse instead of writing through it.
        match std::fs::symlink_metadata(&edit.path) {
            Ok(meta) if !meta.file_type().is_file() => {
                self.status = format!("{verb} blocked: {name} is no longer a regular file");
                keep_diff_edit(&mut self.diff_edit_history, edit, undo);
                return;
            }
            Ok(_) => {}
            Err(err) => {
                self.status = format!("{verb} failed: {err}");
                keep_diff_edit(&mut self.diff_edit_history, edit, undo);
                return;
            }
        }
        let (expected, target) = if undo {
            (&edit.after, &edit.before)
        } else {
            (&edit.before, &edit.after)
        };
        match std::fs::read(&edit.path) {
            Ok(current) if current == *expected => {
                if let Err(err) = std::fs::write(&edit.path, target) {
                    self.status = format!("{verb} failed: {err}");
                    keep_diff_edit(&mut self.diff_edit_history, edit, undo);
                    return;
                }
            }
            Ok(_) => {
                self.status =
                    format!("{verb} blocked: {name} changed on disk since that hunk edit");
                keep_diff_edit(&mut self.diff_edit_history, edit, undo);
                return;
            }
            Err(err) => {
                self.status = format!("{verb} failed: {err}");
                keep_diff_edit(&mut self.diff_edit_history, edit, undo);
                return;
            }
        }
        let path = edit.path.clone();
        let label = edit.label.clone();
        if undo {
            self.diff_edit_history.redo.push(edit);
        } else {
            self.diff_edit_history.undo.push(edit);
        }
        self.refresh_after_diff_hunk_edit(&path);
        self.status = format!("{} {label}", if undo { "Undid:" } else { "Redid:" });
    }

    /// Refresh every view that shows a file restored/rewritten by undo/redo:
    /// a Source Control working-tree diff needs its HEAD-side rebuild and
    /// status refresh, a two-file diff is re-read from the touched path.
    fn refresh_after_diff_hunk_edit(&mut self, path: &std::path::Path) {
        let head_root = self.editor.diff.as_ref().and_then(|d| match &d.source {
            crate::widgets::diff::DiffSource::HeadVsWorking { root, .. } => Some(root.clone()),
            _ => None,
        });
        let touched = std::collections::BTreeSet::from([path.to_path_buf()]);
        if let Some(root) = head_root {
            self.refresh_after_hunk_op();
            self.refresh_open_diff_views(true, std::slice::from_ref(&root), &touched);
        } else {
            self.refresh_open_diff_views(true, &[], &touched);
        }
        if self.editor.diff.is_none() && self.editor.reload_if_clean().is_some() {
            self.sync_open_file_poll_mtime();
        }
    }

    /// Drop Vim's pending/modal input and Visual selection before a diff
    /// chord that is independent of Vim runs.
    fn reset_vim_for_diff_chord(&mut self) {
        if self.vim_diff_active() {
            self.vim.force_normal();
            self.diff_vim_clear_visual_state();
            // A `/` or `?` preview in progress saved its origin for Esc; the
            // chord drops that modal state completely, so forget the origin
            // and any preview highlight (a committed search highlight stays
            // when no search line was open).
            if self.diff_vim_incsearch_origin.take().is_some() {
                self.diff_incsearch_clear_highlight();
            }
            self.status.clear();
        }
    }

    fn handle_diff_vim_key(&mut self, key: KeyEvent) {
        // Clipboard gestures keep their diff selection copy path.
        if is_editor_copy_key(key) {
            self.copy_editor_selection();
            return;
        }
        // Modal command/search input and pending operators/counts/prefixes
        // own every key, including characters that are diff shortcuts when
        // no Vim prefix is active (`fs` must feed `s` to `f`, not Stage).
        if matches!(self.vim.mode(), VimMode::Command | VimMode::Search) || self.vim.has_pending() {
            let _ = self.vim_feed_diff_key(key);
            return;
        }
        // Enter keeps its diff meaning: open the file and line under the
        // caret. Leaving Visual first keeps the diff selection from leaking
        // into the opened text tab; `clear_selection` preserves the cursor,
        // so the jump still targets the Visual cursor's row.
        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            if matches!(
                self.vim.mode(),
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            ) {
                self.vim.force_normal();
                self.diff_vim_clear_visual_state();
            }
            self.jump_to_diff_file_under_caret();
            return;
        }
        // Tab / Shift+Tab switch the active side-by-side column without a
        // mouse. Unified deletion views have only one column.
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            self.diff_vim_switch_side();
            return;
        }
        // Preserve the diff's existing hunk shortcuts. With a pending Vim
        // prefix they went to Vim above; here the key is a bare Normal/Visual
        // key, where the read-only view has no use for Vim's s/r/u editing
        // semantics.
        if matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT)
            && let KeyCode::Char(c) = key.code
            && matches!(c.to_ascii_lowercase(), 's' | 'r')
        {
            // The hunk action reads the active Vim selection (Visual mode
            // stages/reverts only the selected rows), so run it first and
            // then leave Visual mode cleanly. `u` is the diff undo chord
            // above (unstage stays on the palette command/context menu).
            match c.to_ascii_lowercase() {
                's' => self.stage_hunk_at_caret(),
                'r' => self.revert_hunk_at_caret(),
                _ => unreachable!(),
            }
            if matches!(
                self.vim.mode(),
                VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            ) {
                self.vim.force_normal();
                self.diff_vim_clear_visual_state();
            }
            return;
        }
        if self.vim_feed_diff_key(key) {
            return;
        }
        // Modified keys Vim passes through (for example diff scrolling
        // chords) keep their diff handler.
        self.handle_diff_key(key);
    }

    /// Feed one key to the shared Vim state machine while a diff view is
    /// active, applying only read-only diff actions and maintaining diff
    /// incsearch preview. Returns true when Vim consumed the key.
    pub(super) fn vim_feed_diff_key(&mut self, key: KeyEvent) -> bool {
        let ctrl_char = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            && matches!(key.code, KeyCode::Char(_));
        if ctrl_char {
            let mode = self.vim.mode();
            let modal = matches!(
                mode,
                VimMode::Normal | VimMode::Visual | VimMode::VisualLine | VimMode::VisualBlock
            );
            if modal && !self.vim_handle_key_owned(key) && !self.vim.is_pending_window() {
                return false;
            }
        }
        let was_search = self.vim.mode() == VimMode::Search;
        let was_command = self.vim.mode() == VimMode::Command;
        match self.vim.on_key(key) {
            VimKeyResult::Consumed(actions) => {
                let now_search = self.vim.mode() == VimMode::Search;
                if now_search && !was_search {
                    self.diff_incsearch_begin();
                }
                if was_search && now_search {
                    self.diff_incsearch_preview();
                } else if was_search && !now_search && !actions.iter().any(diff_action_is_search) {
                    self.diff_incsearch_revert(true);
                    // Esc/Backspace out of the search line leaves no `/pat`
                    // preview text behind in the status bar.
                    self.status.clear();
                }
                if was_command && self.vim.mode() != VimMode::Command {
                    // Ex commands always leave Visual mode; a cancelled `:`
                    // line opened from Visual (`'<,'>`) must not leave a stale
                    // diff selection and Vim anchors behind.
                    self.vim.force_normal();
                    self.diff_vim_clear_visual_state();
                    self.status.clear();
                }
                for action in actions {
                    self.apply_diff_vim_action(action);
                }
                self.diff_vim_ensure_cursor_visible();
                true
            }
            VimKeyResult::PassThrough => false,
        }
    }

    /// Apply one Vim intent to the read-only diff view. Supported actions
    /// are navigation, Visual selection, read-only yank, search, Ex line
    /// jumps/quit, hunk changes and safe window/tab actions.
    fn apply_diff_vim_action(&mut self, action: VimAction) {
        use VimAction::*;
        match action {
            Register { reg, action } => {
                let previous = self.vim_current_register.replace(reg);
                self.apply_diff_vim_action(*action);
                self.vim_current_register = previous;
            }
            Move(motion, count) => self.diff_vim_move(motion, count),
            Page(motion) => self.diff_vim_page(motion),
            EnterVisual { line } => self.diff_vim_enter_visual(line),
            ExitVisual => self.diff_vim_exit_visual(),
            VisualSwapEnds => self.diff_vim_visual_swap_ends(),
            ClearPending => self.diff_vim_clear_pending(),
            Operate { op, target, count } => {
                if op == Op::Yank {
                    self.diff_vim_yank_target(target, count);
                } else {
                    self.diff_vim_read_only();
                }
            }
            VisualOperate(Op::Yank) => self.diff_vim_yank_visual(),
            VisualOperate(_) => self.diff_vim_read_only(),
            VisualTextObject { .. } => {
                // Text objects in Visual mode are editing selectors; keep
                // the current selection and stay in Visual.
            }
            Search {
                dir,
                pattern,
                count,
                op,
            } => {
                // `n` / `N` repeat with no search line open; a `/` / `?`
                // submission has the incsearch origin and must start from
                // that restored origin instead.
                let repeat = self.diff_vim_incsearch_origin.is_none();
                self.diff_vim_search(dir, &pattern, count, op, repeat);
            }
            SearchWord {
                dir,
                whole,
                count,
                op,
            } => self.diff_vim_search_word(dir, whole, count, op),
            RunEx(cmd) => self.diff_vim_run_ex(&cmd),
            ClearSearchHighlight => self.diff_vim_clear_search(),
            ShowInfo => self.diff_vim_show_info(),
            NextChange => {
                self.jump_diff_change(true);
                self.diff_vim_after_change_jump();
            }
            PrevChange => {
                self.jump_diff_change(false);
                self.diff_vim_after_change_jump();
            }
            ReselectVisual {
                anchor,
                cursor,
                line,
                block,
            } => self.diff_vim_reselect_visual(anchor, cursor, line, block),
            FocusGroupLeft => self.diff_vim_window_action(|app| {
                app.vim_focus_group_dir(crate::app::editor_layout::Dir::Left)
            }),
            FocusGroupRight => self.diff_vim_window_action(|app| {
                app.vim_focus_group_dir(crate::app::editor_layout::Dir::Right)
            }),
            FocusGroupUp => self.diff_vim_window_action(|app| {
                app.vim_focus_group_dir(crate::app::editor_layout::Dir::Up)
            }),
            FocusGroupDown => self.diff_vim_window_action(|app| {
                app.vim_focus_group_dir(crate::app::editor_layout::Dir::Down)
            }),
            FocusNextGroup => self.diff_vim_window_action(|app| app.vim_cycle_group(true)),
            FocusPrevGroup => self.diff_vim_window_action(|app| app.vim_cycle_group(false)),
            NextTab => self.diff_vim_window_action(|app| app.vim_next_tab()),
            PrevTab => self.diff_vim_window_action(|app| app.vim_prev_tab()),
            GotoTab(n) => self.diff_vim_window_action(|app| app.vim_goto_tab(n)),
            CloseCurrentTab => self.diff_vim_window_action(|app| {
                let idx = app.editor.active_index();
                app.request_close_tab(idx);
            }),
            CloseOtherGroups => {
                self.diff_vim_window_action(|app| app.vim_close_other_groups(false))
            }
            SplitEditor => self.diff_vim_window_action(|app| {
                app.split_editor_dir(crate::app::editor_layout::SplitDir::Vertical, true)
            }),
            VsplitEditor => self.diff_vim_window_action(|app| app.split_editor()),
            AlternateFile => self.diff_vim_window_action(|app| app.vim_alternate_file()),
            NavBack => self.diff_vim_window_action(|app| app.nav_back()),
            NavForward => self.diff_vim_window_action(|app| app.nav_forward()),
            DiscardAndClose => self.diff_vim_window_action(|app| {
                let idx = app.editor.active_index();
                app.close_tab_now(idx);
            }),
            // Harmless read-only / view-local commands ignored in a diff.
            ShowHover
            | GoToDefinition
            | GoToReferences
            | OpenLink
            | OpenFileUnderCursor { .. }
            | NextDiagnostic
            | PrevDiagnostic
            | SetMark(_)
            | JumpMark { .. }
            | Fold(_)
            | CompleteCmdline => {}
            // Every editing command (Insert/Replace/Delete/Change/Paste/
            // Undo/Redo/Repeat/Macro/Indent/Case/Comment/Join/Bump/...) is
            // refused without touching the hidden text buffer.
            _ => self.diff_vim_read_only(),
        }
    }

    /// Refuse an editing intent in the read-only diff view and restore a
    /// clean Normal state, dropping any selection or pending Vim prefix.
    fn diff_vim_read_only(&mut self) {
        self.vim.force_normal();
        self.vim.cancel_pending_window();
        self.vim_pane_window = false;
        self.vim_insert_session = None;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.diff_vim_clear_visual_state();
        self.status = String::from("Diff is read-only");
    }

    fn diff_vim_clear_visual_state(&mut self) {
        self.vim_visual_line = false;
        self.vim_visual_block = false;
        self.vim_block_anchor = None;
        self.vim_block_head = None;
        self.vim_drop_block_editor();
        if let Some(diff) = self.editor.diff.as_mut() {
            diff.clear_selection();
        }
    }

    /// Clear transient diff-Vim state after a window/tab action moved focus
    /// or changed the active editor: drop any Visual selection and pending
    /// window prefix so the destination starts in clean Normal mode.
    fn diff_vim_after_navigation(&mut self) {
        self.vim.force_normal();
        self.vim.cancel_pending_window();
        self.vim_pane_window = false;
        self.vim_insert_session = None;
        self.overwrite_mode = false;
        self.editor.overwrite = false;
        self.diff_vim_clear_visual_state();
        self.status.clear();
    }

    fn diff_vim_window_action<F>(&mut self, action: F)
    where
        F: FnOnce(&mut Self),
    {
        // Clear the old view's selection before the action can move focus
        // or close the tab; then run the action and force Normal wherever
        // focus landed (Ctrl+w is a window command, not a modal gesture).
        self.diff_vim_clear_visual_state();
        self.vim.force_normal();
        action(self);
        self.diff_vim_after_navigation();
    }

    fn diff_vim_after_change_jump(&mut self) {
        if matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine) {
            self.diff_vim_sync_visual_selection();
        }
        self.diff_vim_ensure_cursor_visible();
    }

    fn diff_vim_clear_pending(&mut self) {
        self.diff_vim_clear_visual_state();
        self.status.clear();
    }

    // ----- Visual mode -------------------------------------------------

    fn diff_vim_enter_visual(&mut self, line: bool) {
        if self.vim.mode() == VimMode::VisualBlock {
            self.diff_vim_read_only();
            return;
        }
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        let Some(cursor) = diff.ensure_cursor() else {
            return;
        };
        if self.vim.visual_anchor().is_none() {
            self.vim.set_visual_anchor(cursor.row, cursor.col);
        }
        self.vim.set_visual_cursor(cursor.row, cursor.col);
        self.vim_visual_line = line;
        self.vim_visual_block = false;
        let side = cursor.side;
        if line {
            diff.set_visual_line_selection(side, cursor.row, cursor.row);
        } else {
            diff.set_visual_selection(side, (cursor.row, cursor.col), cursor);
        }
        self.status = String::from(if line {
            "-- VISUAL LINE --"
        } else {
            "-- VISUAL --"
        });
    }

    fn diff_vim_exit_visual(&mut self) {
        self.diff_vim_clear_visual_state();
        self.status.clear();
    }

    fn diff_vim_visual_swap_ends(&mut self) {
        let Some(anchor) = self.vim.visual_anchor() else {
            return;
        };
        let Some(cursor) = self
            .editor
            .diff
            .as_ref()
            .and_then(|d| d.ensure_cursor_copy())
        else {
            return;
        };
        let side = cursor.side;
        let old_cursor = (cursor.row, cursor.col);
        self.vim.set_visual_anchor(old_cursor.0, old_cursor.1);
        self.vim.set_visual_cursor(anchor.0, anchor.1);
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        diff.set_cursor(DiffCursor::new(side, anchor.0, anchor.1));
        self.diff_vim_sync_visual_selection();
    }

    fn diff_vim_reselect_visual(
        &mut self,
        anchor: (usize, usize),
        cursor: (usize, usize),
        line: bool,
        block: bool,
    ) {
        if block {
            self.diff_vim_read_only();
            return;
        }
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        if diff.rows.is_empty() {
            return;
        }
        let side = diff.cursor.map(|c| c.side).unwrap_or(if diff.unified {
            DiffSide::Left
        } else {
            DiffSide::Right
        });
        let anchor_row = anchor.0.min(diff.rows.len() - 1);
        let cursor_row = cursor.0.min(diff.rows.len() - 1);
        self.vim_visual_line = line;
        self.vim_visual_block = false;
        self.vim.set_visual_anchor(anchor_row, anchor.1);
        self.vim.set_visual_cursor(cursor_row, cursor.1);
        diff.set_cursor(DiffCursor::new(side, cursor_row, cursor.1));
        self.diff_vim_sync_visual_selection();
        self.status = String::from(if line {
            "-- VISUAL LINE --"
        } else {
            "-- VISUAL --"
        });
    }

    /// Rebuild the visible [`DiffSelection`] from the Vim visual anchor and
    /// the diff cursor. Characterwise selection is inclusive of the
    /// character under the cursor, as Vim's Visual mode is.
    fn diff_vim_sync_visual_selection(&mut self) {
        if !matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine) {
            return;
        }
        let Some(anchor) = self.vim.visual_anchor() else {
            return;
        };
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        let Some(cursor) = diff.ensure_cursor() else {
            return;
        };
        let side = cursor.side;
        self.vim.set_visual_cursor(cursor.row, cursor.col);
        if self.vim_visual_line {
            diff.set_visual_line_selection(side, anchor.0, cursor.row);
        } else {
            diff.set_visual_selection(side, anchor, cursor);
        }
    }

    // ----- Motion helpers ----------------------------------------------

    /// Viewport geometry used by diff Vim motions: body rows, left text
    /// columns, right text columns.
    fn diff_vim_viewport(&self) -> (usize, usize, usize) {
        let inner = self.editor.last_inner;
        let Some(diff) = self.editor.diff.as_ref() else {
            return ((inner.height as usize).saturating_sub(2), 0, 0);
        };
        crate::widgets::editor::diff_viewport(diff, inner)
    }

    /// Keep the diff cursor inside the viewport after a motion, both
    /// vertically and horizontally.
    fn diff_vim_ensure_cursor_visible(&mut self) {
        let (rows, left_cols, right_cols) = self.diff_vim_viewport();
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        let Some(cursor) = diff.ensure_cursor_copy().and_then(|c| diff.clamp_cursor(c)) else {
            return;
        };
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        let rows = rows.max(1);
        if cursor.row < diff.scroll {
            diff.scroll = cursor.row;
        } else if cursor.row >= diff.scroll + rows {
            diff.scroll = cursor.row + 1 - rows;
        }
        let cols = match cursor.side {
            DiffSide::Left => left_cols,
            DiffSide::Right => right_cols,
        };
        if cols > 0 {
            if cursor.col < diff.scroll_x {
                diff.scroll_x = cursor.col;
            } else if cursor.col >= diff.scroll_x + cols {
                diff.scroll_x = cursor.col + 1 - cols;
            }
        }
    }

    fn diff_vim_ensure_cursor_visible_horizontal(&mut self) {
        let (_, left_cols, right_cols) = self.diff_vim_viewport();
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        let Some(cursor) = diff.ensure_cursor() else {
            return;
        };
        let cols = match cursor.side {
            DiffSide::Left => left_cols,
            DiffSide::Right => right_cols,
        };
        if cols > 0 {
            if cursor.col < diff.scroll_x {
                diff.scroll_x = cursor.col;
            } else if cursor.col >= diff.scroll_x + cols {
                diff.scroll_x = cursor.col + 1 - cols;
            }
        }
    }

    fn diff_vim_switch_side(&mut self) {
        let visual = matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine);
        if visual {
            self.vim.force_normal();
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            self.status.clear();
        }
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        if diff.unified {
            return;
        }
        let Some(mut cursor) = diff.ensure_cursor() else {
            return;
        };
        cursor.side = match cursor.side {
            DiffSide::Left => DiffSide::Right,
            DiffSide::Right => DiffSide::Left,
        };
        cursor.goal_col = None;
        diff.set_normal_cursor(cursor);
        self.diff_vim_ensure_cursor_visible();
        self.vim_visual_line = false;
        self.status.clear();
    }

    fn diff_vim_move(&mut self, motion: Motion, count: usize) {
        let (viewport_rows, _, _) = self.diff_vim_viewport();
        let visual = matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine);
        {
            let Some(diff) = self.editor.diff.as_mut() else {
                return;
            };
            let Some(start) = diff.ensure_cursor() else {
                return;
            };
            let next = diff_apply_motion(
                diff,
                start,
                motion,
                count,
                viewport_rows,
                &mut self.vim_last_find,
            );
            if visual {
                diff.set_cursor(next);
            } else {
                diff.set_normal_cursor(next);
            }
        }
        if visual {
            self.diff_vim_sync_visual_selection();
        }
        self.diff_vim_ensure_cursor_visible();
    }

    fn diff_vim_page(&mut self, motion: PageMove) {
        use PageMove::*;
        let (rows, _, _) = self.diff_vim_viewport();
        let page = rows.max(1);
        let visual = matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine);
        {
            let Some(diff) = self.editor.diff.as_mut() else {
                return;
            };
            let Some(mut cursor) = diff.ensure_cursor() else {
                return;
            };
            if diff.rows.is_empty() {
                return;
            }
            let max_row = diff.rows.len() - 1;
            let max_scroll = diff.rows.len().saturating_sub(page);
            let step = page.saturating_sub(2).max(1);
            let half = (page / 2).max(1);
            let mut cursor_moved = false;
            match motion {
                PageUp | HalfPageUp | PageDown | HalfPageDown => {
                    let (delta, up) = match motion {
                        PageUp => (step, true),
                        PageDown => (step, false),
                        HalfPageUp => (half, true),
                        _ => (half, false),
                    };
                    if up {
                        cursor.row = cursor.row.saturating_sub(delta);
                        diff.scroll = diff.scroll.saturating_sub(delta);
                    } else {
                        cursor.row = (cursor.row + delta).min(max_row);
                        diff.scroll = (diff.scroll + delta).min(max_scroll);
                    }
                    // Keep the cursor inside the scrolled viewport, as Vim
                    // does at the top/bottom edges instead of scrolling back.
                    if cursor.row < diff.scroll {
                        cursor.row = diff.scroll;
                    } else if cursor.row >= diff.scroll + page {
                        cursor.row = (diff.scroll + page - 1).min(max_row);
                    }
                    let g = cursor.goal_col.unwrap_or(cursor.col);
                    cursor.col = g.min(diff.side_max_col(cursor.row, cursor.side));
                    cursor.goal_col = Some(g);
                    cursor_moved = true;
                }
                ScrollLineDown => {
                    diff.scroll = (diff.scroll + 1).min(max_scroll);
                    if cursor.row < diff.scroll {
                        cursor.row = diff.scroll;
                        let g = cursor.goal_col.unwrap_or(cursor.col);
                        cursor.col = g.min(diff.side_max_col(cursor.row, cursor.side));
                        cursor_moved = true;
                    }
                }
                ScrollLineUp => {
                    diff.scroll = diff.scroll.saturating_sub(1);
                    if cursor.row >= diff.scroll + page {
                        cursor.row = (diff.scroll + page - 1).min(max_row);
                        let g = cursor.goal_col.unwrap_or(cursor.col);
                        cursor.col = g.min(diff.side_max_col(cursor.row, cursor.side));
                        cursor_moved = true;
                    }
                }
                RevealCenter => {
                    diff.scroll = cursor.row.saturating_sub(page / 2).min(max_scroll);
                }
                RevealTop => {
                    diff.scroll = cursor.row.min(max_scroll);
                }
                RevealBottom => {
                    diff.scroll = cursor
                        .row
                        .saturating_sub(page.saturating_sub(1))
                        .min(max_scroll);
                }
            }
            if cursor_moved {
                if visual {
                    diff.set_cursor(cursor);
                } else {
                    diff.set_normal_cursor(cursor);
                }
            }
        }
        if visual {
            self.diff_vim_sync_visual_selection();
        }
        // Page and reveal motions already positioned the viewport; only
        // horizontal visibility still needs clamping.
        if matches!(
            motion,
            PageUp | PageDown | HalfPageUp | HalfPageDown | ScrollLineDown | ScrollLineUp
        ) {
            self.diff_vim_ensure_cursor_visible_horizontal();
        } else {
            self.diff_vim_ensure_cursor_visible();
        }
    }

    // ----- Search / Ex -------------------------------------------------

    fn diff_incsearch_begin(&mut self) {
        if self.diff_vim_incsearch_origin.is_some() {
            return;
        }
        let Some(diff) = self.editor.diff.as_mut() else {
            return;
        };
        let Some(cursor) = diff.ensure_cursor() else {
            return;
        };
        let selection = diff.selection;
        self.diff_vim_incsearch_origin = Some(DiffIncSearchOrigin {
            cursor: Some(cursor),
            selection,
            visual_anchor: self.vim.visual_anchor(),
            visual_cursor: self.vim.visual_cursor(),
        });
    }

    fn diff_incsearch_apply_origin(&mut self, origin: DiffIncSearchOrigin) {
        if let Some(diff) = self.editor.diff.as_mut() {
            diff.cursor = origin.cursor;
            diff.selection = origin.selection;
        }
        if let Some((row, col)) = origin.visual_anchor {
            self.vim.set_visual_anchor(row, col);
        }
        if let Some((row, col)) = origin.visual_cursor {
            self.vim.set_visual_cursor(row, col);
        }
    }

    fn diff_incsearch_clear_highlight(&mut self) {
        if let Some(diff) = self.editor.diff.as_mut() {
            diff.find.needle = None;
            diff.find.active = None;
        }
    }

    fn diff_incsearch_revert(&mut self, clear_highlight: bool) {
        if let Some(origin) = self.diff_vim_incsearch_origin.take() {
            self.diff_incsearch_apply_origin(origin);
            if clear_highlight {
                self.diff_incsearch_clear_highlight();
            }
            self.diff_vim_ensure_cursor_visible();
        }
    }

    fn diff_incsearch_preview(&mut self) {
        if self.diff_vim_incsearch_origin.is_none() {
            self.diff_incsearch_begin();
        }
        let Some(origin_cursor) = self
            .diff_vim_incsearch_origin
            .as_ref()
            .and_then(|o| o.cursor)
            .or_else(|| {
                self.editor
                    .diff
                    .as_ref()
                    .and_then(|d| d.cursor.or_else(|| d.caret().map(cursor_from_caret)))
            })
        else {
            return;
        };
        let Some((dir, pattern)) = self.vim.search_input() else {
            return;
        };
        let pattern = pattern.to_string();
        if pattern.is_empty() {
            self.diff_incsearch_revert(false);
            self.diff_incsearch_clear_highlight();
            self.status.clear();
            return;
        }
        let compiled = match self.vim_compile_pattern(&pattern, false) {
            Ok(c) => c,
            Err(_) => {
                self.diff_incsearch_revert(false);
                self.diff_incsearch_clear_highlight();
                self.status = format!("Invalid pattern: {pattern}");
                return;
            }
        };
        let opts = diff_search_opts(compiled.case_sensitive);
        let Some(hit) = self.diff_vim_find_hit(origin_cursor, &compiled.regex_source, opts, dir, 1)
        else {
            self.diff_incsearch_revert(false);
            self.diff_incsearch_clear_highlight();
            self.status = format!("Pattern not found: {pattern}");
            return;
        };
        self.diff_vim_apply_search_hit(hit, compiled.regex_source, opts, dir, &pattern);
    }

    /// All matches of `needle` on `side`, in row/column reading order.
    /// Uses [`crate::widgets::diff::DiffData::find_matches_on`] so Vim
    /// search and the painted find highlight share one matcher, with
    /// zero-width hits (`^`, `$`, `\<`, ...) kept the way Vim visits them.
    fn diff_vim_side_matches(
        &self,
        side: DiffSide,
        needle: &str,
        opts: SearchOpts,
    ) -> Vec<(usize, usize, usize)> {
        let Some(diff) = self.editor.diff.as_ref() else {
            return Vec::new();
        };
        diff.find_matches_on(side, needle, opts, true)
            .into_iter()
            .map(|m| (m.row, m.col_chars, m.len_chars))
            .collect()
    }

    fn diff_vim_find_hit(
        &self,
        from: DiffCursor,
        needle: &str,
        opts: SearchOpts,
        dir: SearchDir,
        count: usize,
    ) -> Option<DiffMatch> {
        let matches = self.diff_vim_side_matches(from.side, needle, opts);
        if matches.is_empty() {
            return None;
        }
        let start = (from.row, from.col);
        let count = count.max(1);
        let len = matches.len();
        let first = match dir {
            SearchDir::Forward => matches
                .iter()
                .position(|&(row, col, _)| (row, col) > start)
                .unwrap_or(0),
            SearchDir::Backward => matches
                .iter()
                .rposition(|&(row, col, _)| (row, col) < start)
                .unwrap_or(len - 1),
        };
        let idx = match dir {
            SearchDir::Forward => (first + count - 1) % len,
            SearchDir::Backward => (first + len - ((count - 1) % len)) % len,
        };
        let (row, col_chars, len_chars) = matches[idx];
        Some(DiffMatch {
            row,
            side: from.side,
            col_chars,
            len_chars,
        })
    }

    /// Land a search `hit` on the diff: record the find state, place the
    /// cursor (keeping it at the hit in Visual mode), scroll it into view,
    /// sync a Visual selection, keep the caret visible and show the
    /// `/pattern` or `?pattern` status. Shared by incsearch preview and a
    /// committed `/` / `?` / `n` / `N`.
    fn diff_vim_apply_search_hit(
        &mut self,
        hit: DiffMatch,
        needle: String,
        opts: SearchOpts,
        dir: SearchDir,
        pattern: &str,
    ) {
        let cursor = DiffCursor::new(hit.side, hit.row, hit.col_chars);
        let visual = matches!(self.vim.mode(), VimMode::Visual | VimMode::VisualLine);
        let (viewport_rows, left_cols, right_cols) = self.diff_vim_viewport();
        let cols = if hit.side == DiffSide::Left {
            left_cols
        } else {
            right_cols
        };
        if let Some(diff) = self.editor.diff.as_mut() {
            diff.find = DiffFindState {
                needle: Some(needle),
                opts,
                active: Some(hit),
            };
            if visual {
                diff.set_cursor(cursor);
            } else {
                diff.set_normal_cursor(cursor);
            }
            diff.scroll_to_match(hit, viewport_rows, cols);
        }
        if visual {
            self.diff_vim_sync_visual_selection();
        }
        self.diff_vim_ensure_cursor_visible();
        self.status = match dir {
            SearchDir::Forward => format!("/{pattern}"),
            SearchDir::Backward => format!("?{pattern}"),
        };
    }

    fn diff_vim_search(
        &mut self,
        dir: SearchDir,
        pattern: &str,
        count: usize,
        op: Option<Op>,
        repeat: bool,
    ) {
        if let Some(origin) = self.diff_vim_incsearch_origin.take() {
            self.diff_incsearch_apply_origin(origin);
        }
        if op.is_some() {
            // `d/pat`, `y/pat`, `c/pat` are editing operators: refuse them
            // without moving the cursor off the search origin.
            self.diff_incsearch_clear_highlight();
            self.diff_vim_read_only();
            return;
        }
        let compiled = match self.vim_compile_pattern(pattern, false) {
            Ok(c) => c,
            Err(_) => {
                self.diff_incsearch_clear_highlight();
                self.status = format!("Invalid pattern: {pattern}");
                return;
            }
        };
        let Some(fallback) = self.editor.diff.as_mut().and_then(|d| d.ensure_cursor()) else {
            return;
        };
        let side = fallback.side;
        let opts = diff_search_opts(compiled.case_sensitive);
        // A repeat starts from the exact active match, not the clamped Normal
        // cursor: `/$` lands at the line-end column `len` while the cursor is
        // clamped to `len - 1`, so starting from the cursor would pick the
        // same row-end again and never advance. Only do this when the cursor
        // is still on that active match; after moving elsewhere `n` must
        // search from the caret.
        let start = if repeat {
            self.editor
                .diff
                .as_ref()
                .and_then(|diff| {
                    let active = diff.find.active?;
                    let same_search = diff.find.needle.as_deref()
                        == Some(compiled.regex_source.as_str())
                        && diff.find.opts == opts;
                    (same_search && diff_cursor_on_active_match(fallback, active))
                        .then_some(DiffCursor::new(side, active.row, active.col_chars))
                })
                .unwrap_or(fallback)
        } else {
            fallback
        };
        let Some(hit) = self.diff_vim_find_hit(start, &compiled.regex_source, opts, dir, count)
        else {
            self.diff_incsearch_clear_highlight();
            self.status = format!("Pattern not found: {pattern}");
            return;
        };
        self.diff_vim_apply_search_hit(hit, compiled.regex_source, opts, dir, pattern);
    }

    fn diff_vim_search_word(&mut self, dir: SearchDir, whole: bool, count: usize, op: Option<Op>) {
        let Some(cursor) = self.editor.diff.as_mut().and_then(|d| d.ensure_cursor()) else {
            return;
        };
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        let line = diff.side_line(cursor.row, cursor.side);
        let Some(word) = word_at(line, cursor.col) else {
            self.status = String::from("No word under cursor");
            return;
        };
        if op.is_some() {
            self.diff_vim_read_only();
            return;
        }
        let pattern = if whole { format!("\\<{word}\\>") } else { word };
        self.vim.set_last_search(dir, pattern.clone());
        self.diff_vim_search(dir, &pattern, count, None, false);
    }

    fn diff_vim_clear_search(&mut self) {
        if let Some(diff) = self.editor.diff.as_mut() {
            diff.find.needle = None;
            diff.find.active = None;
        }
        self.status = String::from("Search highlight cleared");
    }

    fn diff_vim_run_ex(&mut self, cmd: &str) {
        // A `:` typed from Visual mode prefills the `'<,'>` range. The
        // read-only diff commands ignore ranges, so strip it before dispatch.
        let mut text = cmd.trim();
        if let Some(rest) = text.strip_prefix("'<,'>") {
            text = rest.trim_start();
        }
        // Running any Ex command leaves Visual mode and drops the selection.
        self.vim.force_normal();
        self.diff_vim_clear_visual_state();
        if text.is_empty() {
            return;
        }
        // Pure line address: `:42` or `:$`.
        let jump = if text == "$" {
            self.editor
                .diff
                .as_ref()
                .map(|d| d.rows.len().saturating_sub(1))
        } else if let Ok(line) = text.parse::<usize>() {
            Some(line.saturating_sub(1))
        } else {
            None
        };
        if let Some(row) = jump {
            let Some(diff) = self.editor.diff.as_mut() else {
                return;
            };
            if diff.rows.is_empty() {
                return;
            }
            let row = row.min(diff.rows.len() - 1);
            let side = diff.cursor.map(|c| c.side).unwrap_or(if diff.unified {
                DiffSide::Left
            } else {
                DiffSide::Right
            });
            let col = first_non_blank(diff, side, row);
            self.vim_visual_line = false;
            self.vim_visual_block = false;
            diff.set_normal_cursor(DiffCursor::new(side, row, col));
            self.vim.set_visual_cursor(row, col);
            self.diff_vim_ensure_cursor_visible();
            self.status.clear();
            return;
        }
        let verb = text.split_whitespace().next().unwrap_or(text);
        match verb {
            "noh" | "nohlsearch" => self.diff_vim_clear_search(),
            "q" | "quit" => self.request_close_tab(self.editor.active_index()),
            "q!" | "quit!" => self.close_tab_now(self.editor.active_index()),
            // Quitting the whole app behaves like `:qa` in a text tab; the
            // read-only diff itself never has unsaved changes to lose, but
            // other tabs might.
            "qa!" | "qall!" | "quitall!" => {
                self.clear_hot_exit();
                self.quit = true;
            }
            "qa" | "qall" | "quitall" => self.guard_unsaved(crate::app::UnsavedExit::Quit),
            _ => {
                self.status = format!("Diff is read-only: :{verb} is not available");
            }
        }
    }

    fn diff_vim_show_info(&mut self) {
        let Some(diff) = self.editor.diff.as_ref() else {
            return;
        };
        let total = diff.rows.len().max(1);
        let row = diff.caret_row().map(|r| (r + 1).min(total)).unwrap_or(1);
        let col = diff.caret().map(|(_, _, c)| c + 1).unwrap_or(1);
        self.status = format!("diff {row}/{total} col {col}");
    }

    // ----- Yank --------------------------------------------------------

    fn diff_vim_store_yank(
        &mut self,
        text: &str,
        kind: crate::vim_registers::RegisterKind,
    ) -> Option<CopyLanding> {
        if text.is_empty() {
            return None;
        }
        if self.vim_current_register == Some('_') {
            // Black-hole register: record nothing and copy nowhere.
            return None;
        }
        // `vim_store_register` updates the Vim registers and mirrors to the
        // system clipboard/relay only when `use_system_clipboard` is on (or
        // when `"+`/`"*` was requested explicitly). Do not bypass that
        // setting: a user who turned it off wants `y` to stay in registers.
        self.vim_store_register(Op::Yank, text, kind)
    }

    fn diff_vim_yank_visual(&mut self) {
        let linewise = self.vim_visual_line;
        let (text, kind) = {
            let Some(diff) = self.editor.diff.as_ref() else {
                return;
            };
            let Some(sel) = diff.selection else {
                return;
            };
            let side = sel.side;
            if linewise {
                let (start, end) = sel.normalized();
                let first = start.0.min(diff.rows.len().saturating_sub(1));
                let last = end.0.min(diff.rows.len().saturating_sub(1));
                let last_len = diff.side_line_len(last, side);
                let Some(body) = diff.side_text_between(side, (first, 0), (last, last_len)) else {
                    return;
                };
                (
                    format!("{body}\n"),
                    crate::vim_registers::RegisterKind::Linewise,
                )
            } else {
                let Some(t) = diff.selection_text() else {
                    return;
                };
                (t, crate::vim_registers::RegisterKind::Charwise)
            }
        };
        let n = if linewise {
            text.lines().count().max(1)
        } else {
            text.chars().count()
        };
        let landing = self.diff_vim_store_yank(&text, kind);
        self.diff_vim_clear_visual_state();
        let note = landing.map(|l| l.note()).unwrap_or("");
        self.status = if linewise {
            format!("Yanked {n} line(s){note}")
        } else {
            format!("Yanked {n} chars{note}")
        };
    }

    fn diff_vim_yank_lines(&mut self, count: usize) {
        let cursor = self.editor.diff.as_mut().and_then(|d| d.ensure_cursor());
        let Some(cursor) = cursor else {
            return;
        };
        let (text, n) = {
            let Some(diff) = self.editor.diff.as_ref() else {
                return;
            };
            let last_row = diff.rows.len().saturating_sub(1);
            let first = cursor.row.min(last_row);
            let last = (cursor.row + count.max(1) - 1).min(last_row);
            let last_len = diff.side_line_len(last, cursor.side);
            let Some(body) = diff.side_text_between(cursor.side, (first, 0), (last, last_len))
            else {
                return;
            };
            (format!("{body}\n"), last + 1 - first)
        };
        let landing = self.diff_vim_store_yank(&text, crate::vim_registers::RegisterKind::Linewise);
        let note = landing.map(|l| l.note()).unwrap_or("");
        self.status = format!("Yanked {n} line(s){note}");
    }

    fn diff_vim_yank_target(&mut self, target: Target, count: usize) {
        match target {
            Target::Lines => self.diff_vim_yank_lines(count),
            Target::Motion(motion) => {
                let Some(start) = self.editor.diff.as_mut().and_then(|d| d.ensure_cursor()) else {
                    return;
                };
                let (viewport_rows, _, _) = self.diff_vim_viewport();
                let (end, linewise, inclusive, is_find) = {
                    let Some(diff) = self.editor.diff.as_ref() else {
                        return;
                    };
                    let end = diff_apply_motion(
                        diff,
                        start,
                        motion,
                        count,
                        viewport_rows,
                        &mut self.vim_last_find,
                    );
                    let linewise = vim_motion_is_linewise(motion);
                    let is_find = matches!(
                        motion,
                        Motion::Find(..)
                            | Motion::RepeatFind
                            | Motion::RepeatFindRev
                            | Motion::MatchingBracket
                    );
                    let inclusive = match motion {
                        Motion::Find(kind, _) => {
                            matches!(kind, FindKind::CharForward | FindKind::TillForward)
                        }
                        Motion::RepeatFind => self.vim_last_find.is_some_and(|(kind, _)| {
                            matches!(kind, FindKind::CharForward | FindKind::TillForward)
                        }),
                        Motion::RepeatFindRev => self.vim_last_find.is_some_and(|(kind, _)| {
                            matches!(kind, FindKind::CharBackward | FindKind::TillBackward)
                        }),
                        Motion::MatchingBracket => true,
                        m => vim_motion_is_forward_inclusive(m),
                    };
                    (end, linewise, inclusive, is_find)
                };
                let side = start.side;
                let (text, kind, lines) = {
                    let Some(diff) = self.editor.diff.as_ref() else {
                        return;
                    };
                    if linewise {
                        let last_row = diff.rows.len().saturating_sub(1);
                        let first = start.row.min(end.row).min(last_row);
                        let last = start.row.max(end.row).min(last_row);
                        let last_len = diff.side_line_len(last, side);
                        let Some(body) = diff.side_text_between(side, (first, 0), (last, last_len))
                        else {
                            return;
                        };
                        (
                            format!("{body}\n"),
                            crate::vim_registers::RegisterKind::Linewise,
                            last + 1 - first,
                        )
                    } else {
                        // Charwise operator span follows Vim's exclusive /
                        // inclusive motion rules.
                        let start_pos = (start.row, start.col);
                        let mut end_pos = (end.row, end.col);
                        if matches!(motion, Motion::WordForward | Motion::WordForwardBig)
                            && start_pos < end_pos
                            && end_pos.1 == 0
                            && end_pos.0 > start_pos.0
                        {
                            end_pos = (end_pos.0 - 1, diff.side_line_len(end_pos.0 - 1, side));
                        }
                        let (lo, hi) = if start_pos <= end_pos {
                            (start_pos, end_pos)
                        } else {
                            (end_pos, start_pos)
                        };
                        let hi_len = diff.side_line_len(hi.0, side);
                        let hi_end = if inclusive && hi.1 < hi_len {
                            hi.1 + 1
                        } else {
                            hi.1
                        };
                        // An inclusive motion that stays put still covers
                        // the character under the caret (`y$` at EOL, `ye`
                        // on a word's last char), unlike a find that failed
                        // to move.
                        if lo == hi && !(inclusive && !is_find && hi.1 < hi_len) {
                            return;
                        }
                        if lo == (hi.0, hi_end) {
                            return;
                        }
                        let Some(text) = diff.side_text_between(side, lo, (hi.0, hi_end)) else {
                            return;
                        };
                        (text, crate::vim_registers::RegisterKind::Charwise, 0)
                    }
                };
                if text.is_empty() {
                    return;
                }
                let landing = self.diff_vim_store_yank(&text, kind);
                let note = landing.map(|l| l.note()).unwrap_or("");
                self.status = if linewise {
                    format!("Yanked {lines} line(s){note}")
                } else {
                    format!("Yanked {} chars{note}", text.chars().count())
                };
            }
            Target::Object(_) => {
                self.diff_vim_read_only();
            }
        }
    }
}

/// Recover a [`DiffCursor`] from a legacy caret triple.
fn cursor_from_caret((side, row, col): (DiffSide, usize, usize)) -> DiffCursor {
    DiffCursor::new(side, row, col)
}

fn diff_search_opts(case_sensitive: bool) -> SearchOpts {
    SearchOpts {
        case_sensitive,
        whole_word: false,
        use_regex: true,
        preserve_case: false,
    }
}

/// Whether Normal's clamped diff cursor sits on `active`: inside its span,
/// or — for a zero-width hit (`^`, `$`, `\<`) — at its column or one
/// character before it (Normal clamps a line-end `$` hit from `len` to
/// `len - 1`).
fn diff_cursor_on_active_match(cursor: DiffCursor, active: DiffMatch) -> bool {
    if cursor.side != active.side || cursor.row != active.row {
        return false;
    }
    if active.len_chars == 0 {
        cursor.col == active.col_chars
            || (active.col_chars > 0 && cursor.col + 1 == active.col_chars)
    } else {
        cursor.col >= active.col_chars && cursor.col < active.col_chars + active.len_chars
    }
}

/// The word (alphanumeric or underscore run) whose char column contains
/// `col` on `line`.
fn word_at(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut pivot = None;
    if col < chars.len() && is_word(chars[col]) {
        pivot = Some(col);
    } else if col == chars.len() && col > 0 && is_word(chars[col - 1]) {
        pivot = Some(col - 1);
    }
    let p = pivot?;
    let mut start = p;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = p + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

/// Character-class helper for Vim word motions: 0 blank / past EOL, 1
/// keyword (alnum or underscore), 2 punctuation. `big` treats every
/// non-whitespace run as one class.
fn diff_word_class(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    col: usize,
    big: bool,
) -> u8 {
    match diff.side_line(row, side).chars().nth(col) {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if big || c.is_alphanumeric() || c == '_' => 1,
        Some(_) => 2,
    }
}

fn diff_next_pos(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    col: usize,
) -> Option<(usize, usize)> {
    if col < diff.side_line_len(row, side) {
        Some((row, col + 1))
    } else if row + 1 < diff.rows.len() {
        Some((row + 1, 0))
    } else {
        None
    }
}

fn diff_prev_pos(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    col: usize,
) -> Option<(usize, usize)> {
    if col > 0 {
        Some((row, col - 1))
    } else if row > 0 {
        Some((row - 1, diff.side_line_len(row - 1, side)))
    } else {
        None
    }
}

fn diff_prev_pos_real(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    col: usize,
) -> Option<(usize, usize)> {
    let (r, c) = diff_prev_pos(diff, side, row, col)?;
    let len = diff.side_line_len(r, side);
    Some((r, if len == 0 { 0 } else { c.min(len - 1) }))
}

fn diff_word_forward(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    big: bool,
) -> (usize, usize) {
    let (mut row, mut col) = pos;
    let start_pos = pos;
    let start = diff_word_class(diff, side, row, col, big);
    if start != 0 {
        loop {
            match diff_next_pos(diff, side, row, col) {
                Some((r, c)) => {
                    let class = diff_word_class(diff, side, r, c, big);
                    row = r;
                    col = c;
                    if class != start {
                        break;
                    }
                }
                None => return finish_word_pos(diff, side, row, col),
            }
        }
    }
    loop {
        if diff_word_class(diff, side, row, col, big) != 0 {
            break;
        }
        if diff.side_line_len(row, side) == 0 && (row, col) != start_pos {
            break;
        }
        match diff_next_pos(diff, side, row, col) {
            Some((r, c)) => {
                if diff.side_line_len(r, side) == 0 && c == 0 && (r, c) != start_pos {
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
    finish_word_pos(diff, side, row, col)
}

fn finish_word_pos(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    col: usize,
) -> (usize, usize) {
    let max = diff.side_max_col(row, side);
    (row, col.min(max))
}

fn diff_word_backward(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    big: bool,
) -> (usize, usize) {
    let (mut row, mut col) = pos;
    let Some((r, c)) = diff_prev_pos(diff, side, row, col) else {
        return pos;
    };
    row = r;
    col = c;
    loop {
        if diff.side_line_len(row, side) == 0 {
            return finish_word_pos(diff, side, row, 0);
        }
        if diff_word_class(diff, side, row, col, big) != 0 {
            break;
        }
        match diff_prev_pos(diff, side, row, col) {
            Some((pr, pc)) => {
                if diff.side_line_len(pr, side) == 0 {
                    return finish_word_pos(diff, side, pr, 0);
                }
                row = pr;
                col = pc;
            }
            None => return (0, 0),
        }
    }
    let class = diff_word_class(diff, side, row, col, big);
    while let Some((pr, pc)) = diff_prev_pos(diff, side, row, col) {
        if diff.side_line_len(pr, side) == 0 && pc == 0 {
            break;
        }
        if diff_word_class(diff, side, pr, pc, big) != class {
            break;
        }
        row = pr;
        col = pc;
    }
    finish_word_pos(diff, side, row, col)
}

fn diff_word_end(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    big: bool,
) -> (usize, usize) {
    let (mut row, mut col) = pos;
    let Some((r, c)) = diff_next_pos(diff, side, row, col) else {
        return pos;
    };
    row = r;
    col = c;
    while diff_word_class(diff, side, row, col, big) == 0 {
        match diff_next_pos(diff, side, row, col) {
            Some((nr, nc)) => {
                row = nr;
                col = nc;
            }
            None => return finish_word_pos(diff, side, row, col),
        }
    }
    let class = diff_word_class(diff, side, row, col, big);
    while let Some((nr, nc)) = diff_next_pos(diff, side, row, col) {
        if diff_word_class(diff, side, nr, nc, big) != class {
            break;
        }
        row = nr;
        col = nc;
    }
    finish_word_pos(diff, side, row, col)
}

fn diff_word_end_backward(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    big: bool,
) -> (usize, usize) {
    let (mut row, mut col) = pos;
    if diff_word_class(diff, side, row, col, big) != 0 {
        let class = diff_word_class(diff, side, row, col, big);
        while let Some((pr, pc)) = diff_prev_pos_real(diff, side, row, col) {
            if diff_word_class(diff, side, pr, pc, big) != class {
                break;
            }
            row = pr;
            col = pc;
        }
    }
    let Some((r, c)) = diff_prev_pos_real(diff, side, row, col) else {
        return pos;
    };
    row = r;
    col = c;
    loop {
        if diff.side_line_len(row, side) == 0 {
            let Some((pr, pc)) = diff_prev_pos_real(diff, side, row, col) else {
                return (0, 0);
            };
            row = pr;
            col = pc;
            continue;
        }
        if diff_word_class(diff, side, row, col, big) != 0 {
            break;
        }
        match diff_prev_pos_real(diff, side, row, col) {
            Some((pr, pc)) => {
                row = pr;
                col = pc;
            }
            None => return (0, 0),
        }
    }
    finish_word_pos(diff, side, row, col)
}

fn first_non_blank(diff: &crate::widgets::diff::DiffData, side: DiffSide, row: usize) -> usize {
    diff.side_line(row, side)
        .chars()
        .position(|c| !c.is_whitespace())
        .unwrap_or(0)
}

fn is_blank_row(diff: &crate::widgets::diff::DiffData, side: DiffSide, row: usize) -> bool {
    diff.side_line(row, side).trim().is_empty()
}

fn diff_paragraph(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    forward: bool,
) -> (usize, usize) {
    let total = diff.rows.len();
    if total == 0 {
        return pos;
    }
    let row = pos.0.min(total - 1);
    if forward {
        let mut r = row + 1;
        if is_blank_row(diff, side, row) {
            while r < total && is_blank_row(diff, side, r) {
                r += 1;
            }
        }
        while r < total && !is_blank_row(diff, side, r) {
            r += 1;
        }
        if r < total {
            (r, 0)
        } else {
            let last = total - 1;
            (last, diff.side_max_col(last, side))
        }
    } else {
        if row == 0 {
            return (0, 0);
        }
        let mut r = row - 1;
        if is_blank_row(diff, side, row) {
            while r > 0 && is_blank_row(diff, side, r) {
                r -= 1;
            }
        }
        while r > 0 && !is_blank_row(diff, side, r) {
            r -= 1;
        }
        (r, 0)
    }
}

fn diff_sentence_bounds(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
) -> Vec<(usize, usize)> {
    let total = diff.rows.len();
    if total == 0 {
        return Vec::new();
    }
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    let mut row = 0;
    let mut saw_text = false;
    while row < total {
        if is_blank_row(diff, side, row) {
            let block_start = row;
            while row < total && is_blank_row(diff, side, row) {
                row += 1;
            }
            if saw_text && row < total {
                bounds.push((block_start, 0));
            }
            continue;
        }
        let col = first_non_blank(diff, side, row);
        let len = diff.side_line_len(row, side);
        if col < len && (!saw_text || is_blank_row(diff, side, row - 1)) {
            bounds.push((row, col));
        }
        saw_text = true;
        row += 1;
    }
    let mut flat: Vec<(usize, usize, char)> = Vec::new();
    for r in 0..total {
        let line = diff.side_line(r, side);
        for (c, ch) in line.chars().enumerate() {
            flat.push((r, c, ch));
        }
        flat.push((r, diff.side_line_len(r, side), '\n'));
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
    let last_row = total - 1;
    let last_col = diff.side_line_len(last_row, side).saturating_sub(1);
    bounds.push((last_row, last_col));
    bounds.sort_unstable();
    bounds.dedup();
    bounds
}

fn diff_sentence(
    pos: (usize, usize),
    forward: bool,
    bounds: &[(usize, usize)],
) -> Option<(usize, usize)> {
    if forward {
        bounds.iter().copied().find(|&p| p > pos)
    } else {
        bounds.iter().rev().copied().find(|&p| p < pos)
    }
}

fn diff_find_char(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
    kind: FindKind,
    ch: char,
    count: usize,
) -> (usize, usize, bool) {
    let row = pos.0;
    let chars: Vec<char> = diff.side_line(row, side).chars().collect();
    let start_col = pos.1;
    let mut col = start_col;
    for _ in 0..count.max(1) {
        match kind {
            FindKind::CharForward => match (col + 1..chars.len()).find(|&i| chars[i] == ch) {
                Some(idx) => col = idx,
                None => return (row, start_col, false),
            },
            FindKind::TillForward => {
                let mut from = col + 1;
                let mut found = None;
                while from < chars.len() {
                    match (from..chars.len()).find(|&i| chars[i] == ch) {
                        Some(idx) if idx == col + 1 => from = idx + 1,
                        Some(idx) => {
                            found = Some(idx - 1);
                            break;
                        }
                        None => break,
                    }
                }
                match found {
                    Some(idx) => col = idx,
                    None => return (row, start_col, false),
                }
            }
            FindKind::CharBackward => match (0..col).rev().find(|&i| chars[i] == ch) {
                Some(idx) => col = idx,
                None => return (row, start_col, false),
            },
            FindKind::TillBackward => {
                let mut from = col;
                let mut found = None;
                while from > 0 {
                    match (0..from).rev().find(|&i| chars[i] == ch) {
                        Some(idx) if idx + 1 == col => from = idx,
                        Some(idx) => {
                            found = Some(idx + 1);
                            break;
                        }
                        None => break,
                    }
                }
                match found {
                    Some(idx) => col = idx,
                    None => return (row, start_col, false),
                }
            }
        }
    }
    (row, col, col != start_col)
}

/// Bracket characters and their match direction on a side's text.
fn diff_matching_bracket(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    pos: (usize, usize),
) -> Option<(usize, usize)> {
    let row = pos.0;
    let line: Vec<char> = diff.side_line(row, side).chars().collect();
    let start_col = pos.1;
    let (found_col, open, close, on_open) = {
        let mut found = None;
        for col in start_col..line.len() {
            match line[col] {
                '(' => {
                    found = Some((col, '(', ')', true));
                    break;
                }
                ')' => {
                    found = Some((col, '(', ')', false));
                    break;
                }
                '[' => {
                    found = Some((col, '[', ']', true));
                    break;
                }
                ']' => {
                    found = Some((col, '[', ']', false));
                    break;
                }
                '{' => {
                    found = Some((col, '{', '}', true));
                    break;
                }
                '}' => {
                    found = Some((col, '{', '}', false));
                    break;
                }
                _ => {}
            }
        }
        found?
    };
    let start = (row, found_col);
    let mut depth = 1i32;
    let dir = if on_open { 1 } else { -1 };
    let mut cur = start;
    while let Some(next) = if dir > 0 {
        diff_next_pos(diff, side, cur.0, cur.1)
    } else {
        diff_prev_pos(diff, side, cur.0, cur.1)
    } {
        let ch = diff.side_line(next.0, side).chars().nth(next.1);
        if let Some(c) = ch {
            if on_open {
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                }
            } else if c == close {
                depth += 1;
            } else if c == open {
                depth -= 1;
            }
            if depth == 0 {
                return Some(finish_word_pos(diff, side, next.0, next.1));
            }
        }
        cur = next;
    }
    None
}

fn diff_section_jump(
    diff: &crate::widgets::diff::DiffData,
    side: DiffSide,
    row: usize,
    forward: bool,
) -> Option<usize> {
    let total = diff.rows.len();
    if total == 0 {
        return None;
    }
    if forward {
        (row + 1..total)
            .find(|&r| diff.side_line(r, side).starts_with('{'))
            .or(Some(total - 1))
    } else {
        (0..row)
            .rev()
            .find(|&r| diff.side_line(r, side).starts_with('{'))
            .or(Some(0))
    }
}

fn diff_apply_motion(
    diff: &crate::widgets::diff::DiffData,
    start: DiffCursor,
    motion: Motion,
    count: usize,
    viewport_rows: usize,
    last_find: &mut Option<(FindKind, char)>,
) -> DiffCursor {
    use Motion::*;
    let total = diff.rows.len();
    if total == 0 {
        return start;
    }
    let side = if diff.unified {
        DiffSide::Left
    } else {
        start.side
    };
    let n = count.max(1);
    let max_row = total - 1;
    let mut row = start.row.min(max_row);
    let mut col = start.col.min(diff.side_max_col(row, side));
    let mut goal = start.goal_col;
    let max_col = |row: usize| diff.side_max_col(row, side);

    match motion {
        Left => {
            col = col.saturating_sub(n);
            goal = None;
        }
        Right => {
            col = col.saturating_add(n).min(max_col(row));
            goal = None;
        }
        Up | VisualUp => {
            row = row.saturating_sub(n);
            let g = goal.unwrap_or(start.col);
            col = g.min(max_col(row));
            goal = Some(g);
        }
        Down | VisualDown => {
            row = row.saturating_add(n).min(max_row);
            let g = goal.unwrap_or(start.col);
            col = g.min(max_col(row));
            goal = Some(g);
        }
        WordForward | WordForwardBig => {
            let big = matches!(motion, WordForwardBig);
            let mut pos = (row, col);
            for _ in 0..n {
                let next = diff_word_forward(diff, side, pos, big);
                if next == pos {
                    break;
                }
                pos = next;
            }
            row = pos.0;
            col = pos.1;
            goal = None;
        }
        WordBackward | WordBackwardBig => {
            let big = matches!(motion, WordBackwardBig);
            let mut pos = (row, col);
            for _ in 0..n {
                let next = diff_word_backward(diff, side, pos, big);
                if next == pos {
                    break;
                }
                pos = next;
            }
            row = pos.0;
            col = pos.1;
            goal = None;
        }
        WordEnd | WordEndBig => {
            let big = matches!(motion, WordEndBig);
            let mut pos = (row, col);
            for _ in 0..n {
                let next = diff_word_end(diff, side, pos, big);
                if next == pos {
                    break;
                }
                pos = next;
            }
            row = pos.0;
            col = pos.1;
            goal = None;
        }
        WordEndBackward | WordEndBackwardBig => {
            let big = matches!(motion, WordEndBackwardBig);
            let mut pos = (row, col);
            for _ in 0..n {
                let next = diff_word_end_backward(diff, side, pos, big);
                if next == pos {
                    break;
                }
                pos = next;
            }
            row = pos.0;
            col = pos.1;
            goal = None;
        }
        LineStart => {
            col = 0;
            goal = None;
        }
        FirstNonBlank => {
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        LineEnd => {
            row = row.saturating_add(n - 1).min(max_row);
            col = max_col(row);
            goal = Some(usize::MAX);
        }
        FileStart => {
            row = 0;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        FileEnd => {
            row = max_row;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        GotoLine(line) => {
            row = line.saturating_sub(1).min(max_row);
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        BufferPercent(pct) => {
            let line = ((total * pct).div_ceil(100)).clamp(1, total);
            row = line - 1;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        Find(kind, ch) => {
            *last_find = Some((kind, ch));
            let mut pos = (row, col);
            for _ in 0..n {
                let (r, c, moved) = diff_find_char(diff, side, pos, kind, ch, 1);
                if !moved {
                    break;
                }
                pos = (r, c);
            }
            row = pos.0.min(max_row);
            col = pos.1.min(max_col(row));
            goal = None;
        }
        RepeatFind | RepeatFindRev => {
            if let Some((kind, ch)) = *last_find {
                let kind = if matches!(motion, RepeatFindRev) {
                    reverse_find(kind)
                } else {
                    kind
                };
                let mut pos = (row, col);
                for _ in 0..n {
                    let (r, c, moved) = diff_find_char(diff, side, pos, kind, ch, 1);
                    if !moved {
                        break;
                    }
                    pos = (r, c);
                }
                row = pos.0.min(max_row);
                col = pos.1.min(max_col(row));
                goal = None;
            }
        }
        DownFirstNonBlank => {
            let mut r = row;
            for _ in 0..n {
                if r == max_row {
                    break;
                }
                r += 1;
            }
            row = r;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        UpFirstNonBlank => {
            let mut r = row;
            for _ in 0..n {
                if r == 0 {
                    break;
                }
                r -= 1;
            }
            row = r;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        ParagraphForward | ParagraphBackward => {
            let mut pos = (row, col);
            for _ in 0..n {
                let next = diff_paragraph(diff, side, pos, matches!(motion, ParagraphForward));
                if next == pos {
                    break;
                }
                pos = next;
            }
            row = pos.0;
            col = pos.1.min(max_col(row));
            goal = None;
        }
        SentenceForward | SentenceBackward => {
            let bounds = diff_sentence_bounds(diff, side);
            let mut pos = (row, col);
            for _ in 0..n {
                match diff_sentence(pos, matches!(motion, SentenceForward), &bounds) {
                    Some(next) => pos = next,
                    None => break,
                }
            }
            row = pos.0.min(max_row);
            col = pos.1.min(max_col(row));
            goal = None;
        }
        ViewportTop | ViewportMiddle | ViewportBottom => {
            let top = diff.scroll.min(max_row);
            let page = viewport_rows.max(1);
            let bottom = (top + page.saturating_sub(1)).min(max_row);
            let target = match motion {
                ViewportTop => (top + n - 1).min(bottom),
                ViewportBottom => bottom.saturating_sub(n - 1).max(top),
                ViewportMiddle => (top + bottom) / 2,
                _ => unreachable!(),
            };
            row = target;
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        LineUnderline => {
            row = row.saturating_add(n - 1).min(max_row);
            col = first_non_blank(diff, side, row);
            goal = None;
        }
        LastNonBlank => {
            let chars: Vec<char> = diff.side_line(row, side).chars().collect();
            let mut c = chars.len();
            while c > 0 && chars[c - 1].is_whitespace() {
                c -= 1;
            }
            col = c.saturating_sub(1).min(max_col(row));
            goal = None;
        }
        MatchingBracket => {
            if let Some((r, c)) = diff_matching_bracket(diff, side, (row, col)) {
                row = r;
                col = c;
            }
            goal = None;
        }
        GotoColumn(c) => {
            col = c.saturating_sub(1).min(max_col(row));
            goal = None;
        }
        SectionForward | SectionBackward => {
            let forward = matches!(motion, SectionForward);
            let mut r = row;
            for _ in 0..n {
                match diff_section_jump(diff, side, r, forward) {
                    Some(next) if next != r => r = next,
                    _ => break,
                }
            }
            row = r;
            col = 0;
            goal = None;
        }
        UnmatchedParenForward
        | UnmatchedParenBackward
        | UnmatchedBraceForward
        | UnmatchedBraceBackward => {
            // Rare delimiter motions are not implemented in the read-only
            // diff; leave the cursor put.
        }
    }

    diff.clamp_cursor(DiffCursor {
        side,
        row,
        col,
        goal_col: goal,
    })
    .unwrap_or(start)
}
