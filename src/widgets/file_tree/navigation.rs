//! Moving through the tree: the arrow, page, Home and End keys with and without
//! Shift, scrolling, expanding and collapsing, Collapse All, revealing a path, and
//! type-to-find.

use super::listing::sort_entries;
use super::*;

impl FileTree {
    pub(super) fn collapse(&mut self, idx: usize) {
        let depth = self.nodes[idx].depth;
        self.nodes[idx].expanded = false;
        let mut end = idx + 1;
        while end < self.nodes.len() && self.nodes[end].depth > depth {
            end += 1;
        }
        self.nodes.drain((idx + 1)..end);
        self.nodes[idx].loaded = false;
        if self.selected >= self.nodes.len() {
            self.selected = self.nodes.len().saturating_sub(1);
        }
        if self.anchor >= self.nodes.len() {
            self.anchor = self.nodes.len().saturating_sub(1);
        }
    }

    pub fn move_up(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
        self.anchor = self.selected;
        self.marked.clear();
    }

    pub fn move_down(&mut self) {
        if self.selected + 1 < self.nodes.len() {
            self.selected += 1;
        }
        self.anchor = self.selected;
        self.marked.clear();
    }

    pub fn page_up(&mut self, page: usize) {
        self.selected = self.selected.saturating_sub(page);
        self.anchor = self.selected;
        self.marked.clear();
    }

    pub fn page_down(&mut self, page: usize) {
        self.selected = (self.selected + page).min(self.nodes.len().saturating_sub(1));
        self.anchor = self.selected;
        self.marked.clear();
    }

    pub fn move_up_extend(&mut self) {
        if self.selected > 0 {
            let new_idx = self.selected - 1;
            self.extend_to(new_idx);
        }
    }

    pub fn move_down_extend(&mut self) {
        if self.selected + 1 < self.nodes.len() {
            let new_idx = self.selected + 1;
            self.extend_to(new_idx);
        }
    }

    pub fn page_up_extend(&mut self, page: usize) {
        let new_idx = self.selected.saturating_sub(page);
        self.extend_to(new_idx);
    }

    pub fn page_down_extend(&mut self, page: usize) {
        let new_idx = (self.selected + page).min(self.nodes.len().saturating_sub(1));
        self.extend_to(new_idx);
    }

    pub fn scroll_up(&mut self, rows: usize) {
        self.scroll_to(self.scroll.saturating_sub(rows));
    }

    pub fn scroll_down(&mut self, rows: usize) {
        self.scroll_to(self.scroll.saturating_add(rows));
    }

    pub fn scroll_to_bar_y(&mut self, y: u16) -> bool {
        let Some(metrics) = scrollbar::vertical_metrics(
            self.last_scrollbar,
            self.nodes.len(),
            self.last_inner.height as usize,
            self.scroll,
        ) else {
            return false;
        };
        self.scroll_to(scrollbar::scroll_for_y(metrics, y));
        true
    }

    pub(super) fn scroll_to(&mut self, top: usize) {
        let viewport = self.last_inner.height as usize;
        if viewport == 0 || self.nodes.is_empty() {
            self.scroll = 0;
            self.selected = 0;
            return;
        }
        self.scroll = top.min(self.nodes.len().saturating_sub(viewport));
        let last_visible = (self.scroll + viewport - 1).min(self.nodes.len().saturating_sub(1));
        if self.selected < self.scroll {
            self.selected = self.scroll;
        } else if self.selected > last_visible {
            self.selected = last_visible;
        }
    }

    pub fn home(&mut self) {
        self.selected = 0;
        self.anchor = 0;
        self.marked.clear();
    }

    pub fn end(&mut self) {
        self.selected = self.nodes.len().saturating_sub(1);
        self.anchor = self.selected;
        self.marked.clear();
    }

    pub fn home_extend(&mut self) {
        self.extend_to(0);
    }

    pub fn end_extend(&mut self) {
        let last = self.nodes.len().saturating_sub(1);
        self.extend_to(last);
    }

    /// Activate the selected node. Returns Some(path) if a file should be opened.
    pub fn activate(&mut self) -> Option<PathBuf> {
        let idx = self.selected;
        if idx >= self.nodes.len() {
            return None;
        }
        if self.nodes[idx].is_dir {
            if self.nodes[idx].expanded {
                self.collapse(idx);
            } else {
                self.nodes[idx].expanded = true;
                self.load_children(idx);
            }
            None
        } else {
            Some(self.nodes[idx].path.clone())
        }
    }

    pub fn expand_selected(&mut self) {
        let idx = self.selected;
        if idx >= self.nodes.len() || !self.nodes[idx].is_dir || self.nodes[idx].expanded {
            return;
        }
        self.nodes[idx].expanded = true;
        self.load_children(idx);
    }

    pub fn collapse_selected(&mut self) {
        let idx = self.selected;
        if idx >= self.nodes.len() || !self.nodes[idx].is_dir || !self.nodes[idx].expanded {
            return;
        }
        self.collapse(idx);
    }

    /// Collapse the folder containing the selected file and select that
    /// folder row. Folders themselves are left alone here: toggling a folder
    /// is Enter or Ctrl+O. Returns whether a file's folder was collapsed.
    pub fn collapse_selected_file_folder(&mut self) -> bool {
        if self.nodes.get(self.selected).is_none_or(|node| node.is_dir) {
            return false;
        }
        let Some(parent) = self.nodes[self.selected]
            .path
            .parent()
            .map(Path::to_path_buf)
        else {
            return false;
        };
        let Some(parent_idx) = self.row_of(&parent) else {
            return false;
        };
        if !self.nodes[parent_idx].is_dir {
            return false;
        }
        if self.nodes[parent_idx].expanded {
            self.collapse(parent_idx);
        }
        self.selected = parent_idx;
        self.anchor = parent_idx;
        self.marked.clear();
        self.make_selected_visible();
        true
    }

    /// Collapse every expanded directory except the workspace root, so the
    /// tree shows just the root's immediate children (VS Code's "Collapse
    /// Folders in Explorer" title action). Walking from the bottom up keeps
    /// indices valid: `collapse` only drains nodes *after* the collapsed one,
    /// which we have already passed, and never shifts the lower indices we are
    /// still to visit. Resets the cursor and scroll to the root row.
    pub fn collapse_all(&mut self) {
        let mut idx = self.nodes.len();
        while idx > 1 {
            idx -= 1;
            if idx >= self.nodes.len() {
                continue;
            }
            // Every ROOT section row stays expanded — with multiple
            // workspace roots (#145) they are all "the workspace root"
            // the action's name spares, not just index 0.
            if self.nodes[idx].depth > 0 && self.nodes[idx].is_dir && self.nodes[idx].expanded {
                self.collapse(idx);
            }
        }
        self.selected = 0;
        self.anchor = 0;
        self.scroll = 0;
        self.marked.clear();
    }

    /// Expand every ancestor directory of `target` (relative to `self.root`)
    /// so the target row becomes visible in the flattened node list, then
    /// select that row and scroll it into view. No-op when `target` does
    /// not live under the workspace root or does not exist as a node after
    /// the parent walk (e.g. the FS changed underneath the open file). Used
    /// by the Cmd+P Quick Open finder so picking a file matches VS Code's
    /// `explorer.autoReveal` behaviour — picking a deeply-nested file pops
    /// open every parent and parks the cursor on the row.
    pub fn reveal_path(&mut self, target: &Path) -> bool {
        // The OWNING root (longest prefix, #145): a target under a second
        // root walks down from that root, not the primary.
        let Some(owner) = self.owning_root(target).map(Path::to_path_buf) else {
            return false;
        };
        let Ok(rel) = target.strip_prefix(&owner) else {
            return false;
        };
        let mut current_path = owner;
        for component in rel.components() {
            // Open `current_path` before looking up its child. For the first
            // component this opens the owning root row itself, which may have
            // been collapsed (a root file's plain `o` collapses the root).
            if let Some(idx) = self.row_of(&current_path)
                && self.nodes[idx].is_dir
                && !self.nodes[idx].expanded
            {
                self.nodes[idx].expanded = true;
                self.load_children(idx);
            }
            current_path.push(component.as_os_str());
            if self.row_of(&current_path).is_none() {
                return false;
            }
        }
        let Some(final_idx) = self.row_of(target) else {
            return false;
        };
        self.selected = final_idx;
        self.anchor = final_idx;
        self.marked.clear();
        self.make_selected_visible();
        true
    }

    /// Scroll so the currently-selected row is in view. Caller invokes this
    /// after `selected` is set programmatically (vs. via a keystroke that
    /// already scrolls in `scroll_to`).
    pub fn make_selected_visible(&mut self) {
        let viewport = self.last_inner.height as usize;
        if viewport == 0 {
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + viewport {
            self.scroll = self.selected + 1 - viewport;
        }
        let max_scroll = self.nodes.len().saturating_sub(viewport);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
    }

    /// Jump to the next Explorer row whose display name starts with the
    /// initial `c` (ASCII case-insensitive), starting after the selected
    /// row and wrapping around. Rows hidden inside a collapsed folder take
    /// part in the same display order; a collapsed folder is expanded only
    /// when a match lies inside it, and stays closed otherwise. Returns
    /// whether a match was found.
    pub fn typeahead_select(&mut self, c: char) -> bool {
        let n = self.nodes.len();
        if n == 0 {
            return false;
        }
        let cur = self.selected.min(n - 1);
        // The hidden descendants of the selected collapsed folder come right
        // after it in display order, so look there before the next visible
        // row. The current row itself is only the fallback at the full wrap.
        if self.nodes[cur].is_dir
            && !self.nodes[cur].expanded
            && let Some(target) = self.first_match_in_collapsed_dir(cur, c)
            && self.reveal_path(&target)
        {
            return true;
        }
        for offset in 1..n {
            let idx = (cur + offset) % n;
            if self.typeahead_visit_row(idx, c) {
                return true;
            }
        }
        if initial_matches(&self.nodes[cur].label_cow(), c) {
            self.select_typeahead_row(cur);
            return true;
        }
        false
    }

    fn select_typeahead_row(&mut self, idx: usize) {
        self.selected = idx;
        self.anchor = idx;
        self.marked.clear();
        self.make_selected_visible();
    }

    /// Check one visible row for the typeahead initial: its own display name
    /// first, then any hidden matches inside a collapsed folder beneath it.
    fn typeahead_visit_row(&mut self, idx: usize, c: char) -> bool {
        if idx >= self.nodes.len() {
            return false;
        }
        if initial_matches(&self.nodes[idx].label_cow(), c) {
            self.select_typeahead_row(idx);
            return true;
        }
        if !self.nodes[idx].expanded
            && let Some(target) = self.first_match_in_collapsed_dir(idx, c)
        {
            return self.reveal_path(&target);
        }
        false
    }

    /// The first match beneath the collapsed folder row `idx`, in the order
    /// expanding it would display. Read-only: nothing is expanded unless the
    /// caller then reveals the returned path.
    fn first_match_in_collapsed_dir(&self, idx: usize, c: char) -> Option<PathBuf> {
        let node = self.nodes.get(idx)?;
        if !node.is_dir || node.expanded {
            return None;
        }
        let entries = self.collapsed_children(idx);
        self.first_initial_match_in_entries(&entries, c)
    }

    /// The sorted children a collapsed folder row would load once expanded,
    /// following the same compact-folder chain as [`Self::fold`] without
    /// changing the tree.
    fn collapsed_children(&self, idx: usize) -> Vec<(PathBuf, bool)> {
        let node = &self.nodes[idx];
        let top = node.path.ancestors().nth(node.folded).unwrap_or(&node.path);
        let mut entries = if self.compact_folders && node.depth > 0 {
            self.folded_entries(top)
        } else {
            self.read_entries(&node.path)
        };
        sort_entries(&mut entries);
        entries
    }

    /// `read_entries` of `dir`, following a compact-folder chain of
    /// single-child folders exactly as expanding its row would.
    fn folded_entries(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let mut current = dir.to_path_buf();
        let mut entries = self.read_entries(&current);
        while self.compact_folders
            && let [(only, true)] = entries.as_slice()
        {
            current = only.clone();
            entries = self.read_entries(&current);
        }
        entries
    }

    /// Depth-first first match under already-sorted entries, matching each
    /// row's own initial before descending into its subtree.
    fn first_initial_match_in_entries(
        &self,
        entries: &[(PathBuf, bool)],
        c: char,
    ) -> Option<PathBuf> {
        for (path, is_dir) in entries {
            if path_initial_matches(path, c) {
                return Some(path.clone());
            }
            if *is_dir {
                let mut children = if self.compact_folders {
                    self.folded_entries(path)
                } else {
                    self.read_entries(path)
                };
                sort_entries(&mut children);
                if let Some(hit) = self.first_initial_match_in_entries(&children, c) {
                    return Some(hit);
                }
            }
        }
        None
    }
}

/// Whether `name`'s first character matches the typeahead initial `c`,
/// comparing ASCII case-insensitively.
fn initial_matches(name: &str, c: char) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.to_ascii_lowercase() == c.to_ascii_lowercase())
}

/// [`initial_matches`] on a filesystem entry's file name.
fn path_initial_matches(path: &Path, c: char) -> bool {
    path.file_name()
        .is_some_and(|name| initial_matches(&name.to_string_lossy(), c))
}
