//! Moving through the tree: the arrow, page, Home and End keys with and without
//! Shift, scrolling, expanding and collapsing, Collapse All, revealing a path, and
//! `/` name search.

use super::listing::{DirEntryInfo, FoldedChain, sort_entries};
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
        if self.nodes[idx].symlink == Some(LinkState::Pending) {
            self.resolve_pending_symlink(idx);
        }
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
        if idx >= self.nodes.len() {
            return;
        }
        if self.nodes[idx].symlink == Some(LinkState::Pending) {
            self.resolve_pending_symlink(idx);
        }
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
        self.center_pending = false;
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

    /// Expand every ancestor of `target` and select its row as
    /// [`Self::reveal_path`] does, then center that row in the tree
    /// viewport. When the tree has not been painted yet the centering is
    /// deferred until the next draw supplies the viewport height.
    pub fn reveal_path_centered(&mut self, target: &Path) -> bool {
        if !self.reveal_path(target) {
            return false;
        }
        self.center_selected();
        true
    }

    /// A nested creation or move may have added several directories.
    /// Refresh the nearest listed ancestor before walking down to the leaf.
    pub fn refresh_and_reveal(&mut self, path: &Path) {
        if let Some(idx) = path
            .ancestors()
            .skip(1)
            .find_map(|dir| self.index_of_dir(dir))
        {
            self.refresh_children(idx);
        }
        self.reveal_path(path);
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

    /// Locate the next visible node whose filename starts with `prefix`
    /// (ASCII case-insensitive). The search begins at `start` and wraps
    /// to 0 so a prefix that exists earlier in the list is still found
    /// when the caller is partway down. Returns `None` for an empty
    /// prefix, an empty tree, or no match.
    pub fn find_prefix(&self, prefix: &str, start: usize) -> Option<usize> {
        if prefix.is_empty() || self.nodes.is_empty() {
            return None;
        }
        let needle = prefix.to_ascii_lowercase();
        let n = self.nodes.len();
        let start = start.min(n - 1);
        for off in 0..n {
            let idx = (start + off) % n;
            let name = self.nodes[idx].label().to_ascii_lowercase();
            if name.starts_with(&needle) {
                return Some(idx);
            }
        }
        None
    }

    /// Start (or restart) the `/` name search: resets the query and enters
    /// input mode, where printable keys edit the query.
    pub fn begin_search(&mut self) {
        self.search = Some(TreeSearch {
            query: String::new(),
            input: true,
        });
    }

    /// Whether `/` search is still taking typed characters.
    pub fn search_input_active(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.input)
    }

    /// Whether a `/` search is open, either still being typed or confirmed
    /// with Enter and waiting for `n` / `p` / Esc.
    pub fn search_active(&self) -> bool {
        self.search.is_some()
    }

    /// Leave search mode and hide its query from the EXPLORER header.
    pub fn cancel_search(&mut self) {
        self.search = None;
    }

    /// Finish typing: an empty query closes search mode; otherwise the query
    /// stays active for `n` / `p` until Esc.
    pub fn confirm_search(&mut self) {
        if self.search.as_ref().is_some_and(|s| s.query.is_empty()) {
            self.search = None;
        } else if let Some(search) = &mut self.search {
            search.input = false;
        }
    }

    /// Append a character to the search query and jump to the first match.
    pub fn search_push(&mut self, c: char) {
        let Some(search) = &mut self.search else {
            return;
        };
        if !search.input {
            return;
        }
        search.query.push(c);
        self.search_apply_query();
    }

    /// Remove the last character from the search query and re-run it.
    pub fn search_backspace(&mut self) {
        let Some(search) = &mut self.search else {
            return;
        };
        if !search.input || search.query.pop().is_none() {
            return;
        }
        self.search_apply_query();
    }

    /// Recompute the query's matches in display order, select the first one,
    /// reveal it and center it in the viewport.
    fn search_apply_query(&mut self) {
        let Some(query) = self.search.as_ref().map(|s| s.query.clone()) else {
            return;
        };
        if query.is_empty() {
            return;
        }
        let matches = self.search_matches(&query);
        let Some(first) = matches.first().cloned() else {
            return;
        };
        self.reveal_path_centered(&first);
    }

    /// Cycle to the next (`forward`) or previous match after Enter, wrapping
    /// around at the ends. Matches are re-derived from the current tree on
    /// every step, and the selected row is identified with `row_of` (which
    /// understands compact folded rows) rather than a stale cached path.
    pub fn search_step(&mut self, forward: bool) {
        let Some(query) = self
            .search
            .as_ref()
            .filter(|s| !s.input && !s.query.is_empty())
            .map(|s| s.query.clone())
        else {
            return;
        };
        let matches = self.search_matches(&query);
        if matches.is_empty() {
            return;
        }
        let current = self.selected;
        let pos = matches
            .iter()
            .position(|target| self.row_of(target) == Some(current));
        let idx = match pos {
            Some(i) if forward => (i + 1) % matches.len(),
            Some(i) => (i + matches.len() - 1) % matches.len(),
            None if forward => 0,
            None => matches.len() - 1,
        };
        let target = matches[idx].clone();
        self.reveal_path_centered(&target);
    }

    /// Put the selected row in the middle of the visible viewport when
    /// possible, clamped at the top and bottom of the tree. If the tree has
    /// not been painted yet (`last_inner.height == 0`), the next draw does
    /// the centering once it knows the viewport.
    pub fn center_selected(&mut self) {
        let viewport = self.last_inner.height as usize;
        if viewport == 0 {
            self.center_pending = true;
            return;
        }
        self.center_pending = false;
        let max_scroll = self.nodes.len().saturating_sub(viewport);
        self.scroll = self.selected.saturating_sub(viewport / 2).min(max_scroll);
    }

    /// All rows whose display name contains `query` (case-insensitive), in
    /// display order, including entries hidden under collapsed folders without
    /// expanding anything yet. A collapsed directory row is matched by its
    /// whole compact chain (every folded-in folder name and the joined
    /// compact label), so an unopened `outer/inner` row showing just `outer`
    /// still matches `inner`.
    fn search_matches(&self, query: &str) -> Vec<PathBuf> {
        let needle = query.to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        for (idx, node) in self.nodes.iter().enumerate() {
            if node.is_dir && !node.expanded {
                let chain = self.collapsed_chain(idx);
                if let Some(target) = chain_match_target(&chain, &needle) {
                    matches.push(target);
                }
                self.collect_search_matches(&chain.entries, node.depth + 1, &needle, &mut matches);
            } else if contains_case_insensitive(&node.label_cow(), &needle) {
                matches.push(node.path.clone());
            }
        }
        matches
    }

    /// Depth-first collect hidden matches beneath a collapsed folder's sorted
    /// entries, using the same compact-folder chain as [`Self::fold`]. Each
    /// directory is matched by its whole chain (its own name, any folded-in
    /// folders, and their joined compact label).
    fn collect_search_matches(
        &self,
        entries: &[DirEntryInfo],
        depth: usize,
        needle: &str,
        out: &mut Vec<PathBuf>,
    ) {
        for entry in entries {
            if entry.is_dir {
                let mut chain = self.folded_chain(&entry.path, depth);
                if let Some(target) = chain_match_target(&chain, needle) {
                    out.push(target);
                }
                sort_entries(&mut chain.entries);
                self.collect_search_matches(&chain.entries, depth + 1, needle, out);
            } else if path_name_matches(&entry.path, needle) {
                out.push(entry.path.clone());
            }
        }
    }

    /// The sorted compact-folder chain and entries a collapsed directory row
    /// would resolve to once expanded, without changing the tree.
    fn collapsed_chain(&self, idx: usize) -> FoldedChain {
        let node = &self.nodes[idx];
        let top = node.path.ancestors().nth(node.folded).unwrap_or(&node.path);
        let mut chain = self.folded_chain(top, node.depth);
        sort_entries(&mut chain.entries);
        chain
    }
}

/// The shallowest folder on `chain` whose name contains `needle` (already
/// lowercased), or the deepest folder when the chain's joined compact label
/// (for example `outer/inner`) matches as a whole. Returning the matching
/// folder lets `reveal_path` expand only the folded rows above it.
fn chain_match_target(chain: &FoldedChain, needle: &str) -> Option<PathBuf> {
    if let Some(folder) = chain
        .folders
        .iter()
        .find(|folder| path_name_matches(folder, needle))
    {
        return Some(folder.clone());
    }
    let mut label = String::new();
    for folder in &chain.folders {
        if !label.is_empty() {
            label.push('/');
        }
        label.push_str(
            &folder
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default(),
        );
    }
    contains_case_insensitive(&label, needle).then(|| chain.path.clone())
}

/// Whether `path`'s file name contains `needle_lower` under Unicode
/// lowercase mapping.
fn path_name_matches(path: &Path, needle_lower: &str) -> bool {
    path.file_name()
        .is_some_and(|name| contains_case_insensitive(&name.to_string_lossy(), needle_lower))
}

/// Whether `name` contains `needle_lower` under Unicode lowercase mapping.
fn contains_case_insensitive(name: &str, needle_lower: &str) -> bool {
    name.to_lowercase().contains(needle_lower)
}
