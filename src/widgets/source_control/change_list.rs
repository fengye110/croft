//! The change list: taking in git's status, selecting rows (one, several or all), moving the
//! selection in the order rows are drawn, scrolling, and laying the list out as section
//! headers and entry rows.

use super::*;

impl SourceControlPanel {
    pub fn set_status(&mut self, status: GitStatus, entries: Vec<ChangeEntry>) {
        self.status = status;
        self.seed_prepared_message();
        let row_of = |i: usize| {
            self.entries
                .get(i)
                .map(|e| (e.path.clone(), e.kind.section()))
        };
        let selected = self.selected_change.and_then(row_of);
        let multi: Vec<_> = self
            .multi_selection
            .iter()
            .filter_map(|&i| row_of(i))
            .collect();
        self.entries = entries;
        // A change set refresh can re-order entries (staging an untracked
        // file moves it up): the selection follows its file, so the next
        // key acts on the row the user picked (#871), and on a partly
        // staged file's row in the same section while it has one. A file
        // that left the list hands its slot to the row that took its
        // place, and a slot past the end clears.
        let rows = &self.entries;
        let follow = |(path, section): &(String, crate::git::ChangeSection)| {
            let same_row = |e: &ChangeEntry| &e.path == path && e.kind.section() == *section;
            rows.iter()
                .position(same_row)
                .or_else(|| rows.iter().position(|e| &e.path == path))
        };
        // The multi-selection follows its files the same way, so Ctrl+S
        // stages what is highlighted; a file that left the list leaves it.
        let multi_selection = multi.iter().filter_map(follow).collect();
        if let Some(idx) = selected.as_ref().and_then(follow) {
            self.selected_change = Some(idx);
        } else if let Some(idx) = self.selected_change
            && idx >= self.entries.len()
        {
            self.selected_change = None;
        }
        self.multi_selection = multi_selection;
        self.settle_keys();
    }

    /// Click-to-select: returns the entry index now selected, if the
    /// click landed on an entry row. Resets the multi-selection to just
    /// this row — Cmd+A is the way to opt into multi.
    #[cfg(test)]
    pub fn select_change_at(&mut self, y: u16) -> Option<usize> {
        let idx = self.entry_at_y(y)?;
        self.selected_change = Some(idx);
        self.multi_selection.clear();
        self.multi_selection.insert(idx);
        Some(idx)
    }

    /// Cmd+A in the SC pane: every entry row is now in `multi_selection`,
    /// so the Stage shortcut acts on all of them at once. Leaves
    /// `selected_change` alone so the diff editor keeps showing the same
    /// file. Returns the new selection count.
    pub fn select_all_changes(&mut self) -> usize {
        if self.detail.is_some() {
            return 0;
        }
        self.multi_selection = (0..self.entries.len()).collect();
        if self.selected_change.is_none() && !self.entries.is_empty() {
            self.selected_change = Some(0);
        }
        self.multi_selection.len()
    }

    #[cfg(test)]
    pub fn changes_count(&self) -> usize {
        self.entries.len()
    }

    /// Hand the keyboard to the change list (#871), selecting its first
    /// visible row when no row is selected. False, leaving the keys where
    /// they were, when the list is empty. Every section may be folded: the
    /// list still takes the keys so a folded section can be unfolded again.
    pub fn focus_list(&mut self) -> bool {
        if self.detail.is_some() {
            return self.detail_focus_list();
        }
        if self.entries.is_empty() {
            return false;
        }
        self.keys = KeyStop::List;
        if self.selected_change.is_none()
            && let Some(&first) = self.entry_order().first()
        {
            self.select_only(first);
        }
        self.reveal_selected();
        true
    }

    /// Move the selection one row up or down the list as it is drawn
    /// (sections first, so not `entries` order), scrolling it into view.
    /// False on Up from the first row, where the list ends. A selection
    /// folded inside a collapsed section steps to the nearest visible row
    /// in that direction, keeping its section available to unfold.
    pub fn move_selection(&mut self, up: bool) -> bool {
        if self.detail.is_some() {
            return self.detail_move_selection(up);
        }
        let order = self.entry_order();
        let pos = self
            .selected_change
            .and_then(|s| order.iter().position(|&i| i == s));
        let next = match pos {
            None => {
                let rank = |section: ChangeSection| match section {
                    ChangeSection::Conflicts => 0u8,
                    ChangeSection::Staged => 1,
                    ChangeSection::Changes => 2,
                    ChangeSection::Untracked => 3,
                };
                let rank_of = |i: usize| self.entries.get(i).map(|e| rank(e.kind.section()));
                let current = self.selected_change.and_then(rank_of);
                let nearest = |wanted: &dyn Fn(u8) -> bool| {
                    order
                        .iter()
                        .find(|&&i| rank_of(i).is_some_and(wanted))
                        .copied()
                };
                match current {
                    Some(c) if up => nearest(&|r| r < c).or_else(|| order.first().copied()),
                    Some(c) => nearest(&|r| r > c).or_else(|| order.last().copied()),
                    None => order.first().copied(),
                }
            }
            Some(0) if up => return false,
            Some(p) if up => order.get(p - 1).copied(),
            Some(p) => order.get(p + 1).copied(),
        };
        if let Some(idx) = next {
            self.select_only(idx);
            self.reveal_selected();
        }
        true
    }

    /// Entry indices in the order the list draws them.
    pub(super) fn entry_order(&self) -> Vec<usize> {
        self.list_layout()
            .into_iter()
            .filter_map(|line| match line {
                ListLine::Entry(i) => Some(i),
                ListLine::Header(_) => None,
            })
            .collect()
    }

    /// 逻辑列表顺序的条目索引：按作画 section 顺序排列，不受 section 折叠
    /// 影响。Diff 的跨文件 hunk 导航按它找下一个/上一个差异文件。
    pub fn logical_entry_order(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.entries.len());
        for section in [
            ChangeSection::Conflicts,
            ChangeSection::Staged,
            ChangeSection::Changes,
            ChangeSection::Untracked,
        ] {
            for (i, entry) in self.entries.iter().enumerate() {
                if entry.kind.section() == section {
                    out.push(i);
                }
            }
        }
        out
    }

    /// 选中 `idx` 并滚动到可见区域：工作区列表同时更新多选，历史详情
    /// 列表更新 `detail_selected`。供 F2/F3 与 CHANGES 标题箭头切换文件
    /// 时使用；越界索引被忽略。
    pub fn select_change_reveal(&mut self, idx: usize) {
        if self.detail.is_some() {
            let len = self
                .detail
                .as_ref()
                .map_or(0, |detail| detail.entries.len());
            if idx >= len {
                return;
            }
            self.detail_selected = Some(idx);
            self.detail_reveal_selected();
            return;
        }
        if idx >= self.entries.len() {
            return;
        }
        self.select_only(idx);
        self.reveal_selected();
    }

    pub(super) fn select_only(&mut self, idx: usize) {
        self.selected_change = Some(idx);
        self.multi_selection.clear();
        self.multi_selection.insert(idx);
    }

    /// Scroll so the selected row is on screen, with its section header
    /// when that is the row above it. A row folded out of sight has no
    /// drawn line and leaves the scroll alone.
    pub(super) fn reveal_selected(&mut self) {
        let (lines, _, viewport) = self.visible_list_layout();
        let Some(line) = self
            .selected_change
            .and_then(|s| lines.iter().position(|l| *l == ListLine::Entry(s)))
        else {
            return;
        };
        if viewport == 0 {
            return;
        }
        let top = match line.checked_sub(1).map(|l| lines[l]) {
            Some(ListLine::Header(_)) => line - 1,
            _ => line,
        };
        if top < self.scroll {
            self.scroll = top;
        } else if line >= self.scroll + viewport {
            self.scroll = line + 1 - viewport;
        }
    }

    pub fn entry_at_y(&self, y: u16) -> Option<usize> {
        if self.detail.is_some() {
            return self.detail_entry_at_y(y);
        }
        if y < self.last_list_area.y || y >= self.last_list_area.y + self.last_list_area.height {
            return None;
        }
        let (open, _, open_h) = self.visible_list_layout();
        let row = (y - self.last_list_area.y) as usize;
        if row >= open_h {
            return None; // a header pinned to the bottom is not an entry row
        }
        // The open sections interleave headers with entries; look up the
        // scrolled row by offset.
        let line_idx = self.scroll + row;
        match open.get(line_idx)? {
            ListLine::Entry(idx) => Some(*idx),
            ListLine::Header(_) => None,
        }
    }

    /// The section header drawn at `y`, if any: a click there folds or
    /// unfolds that section. Folded headers are pinned below the scrolling
    /// open rows.
    pub fn section_header_at_y(&self, y: u16) -> Option<ChangeSection> {
        if let Some(detail) = self.detail.as_ref() {
            let area = self.last_list_area;
            if detail.entries.is_empty() || area.height == 0 {
                return None;
            }
            // 展开时标题固定在列表顶部；折叠时与工作区折叠 section 一样
            // 贴底停在 COMMITS 上方。
            let header_y = if self.detail_changes_collapsed {
                area.y + area.height - 1
            } else {
                area.y
            };
            return (y == header_y).then_some(ChangeSection::Changes);
        }
        if y < self.last_list_area.y || y >= self.last_list_area.y + self.last_list_area.height {
            return None;
        }
        let (open, folded, open_h) = self.visible_list_layout();
        let row = (y - self.last_list_area.y) as usize;
        if row >= open_h {
            let visible = folded.len().min(self.last_list_area.height as usize);
            let start = folded.len() - visible;
            let offset = row - open_h;
            return match folded.get(start + offset)? {
                ListLine::Header(section) => Some(*section),
                ListLine::Entry(_) => None,
            };
        }
        let line_idx = self.scroll + row;
        match open.get(line_idx)? {
            ListLine::Header(section) => Some(*section),
            ListLine::Entry(_) => None,
        }
    }

    /// Fold or unfold one change-list section: its rows leave the layout
    /// while its header keeps the count and diffstat.
    pub fn toggle_section(&mut self, section: ChangeSection) {
        if self.detail.is_some() {
            if section == ChangeSection::Changes {
                self.detail_changes_collapsed = !self.detail_changes_collapsed;
                if !self.detail_changes_collapsed {
                    self.detail_reveal_selected();
                }
            }
            return;
        }
        if !self.collapsed_sections.remove(&section) {
            self.collapsed_sections.insert(section);
        }
    }

    pub fn collapse_section(&mut self, section: ChangeSection) {
        if self.detail.is_some() {
            if section == ChangeSection::Changes {
                self.detail_changes_collapsed = true;
            }
            return;
        }
        self.collapsed_sections.insert(section);
    }

    pub fn expand_section(&mut self, section: ChangeSection) {
        if self.detail.is_some() {
            if section == ChangeSection::Changes {
                self.detail_changes_collapsed = false;
                self.detail_reveal_selected();
            }
            return;
        }
        self.collapsed_sections.remove(&section);
    }

    pub fn section_collapsed(&self, section: ChangeSection) -> bool {
        self.collapsed_sections.contains(&section)
    }

    /// Whether entry `idx` is drawn (its section is not folded).
    pub fn entry_visible(&self, idx: usize) -> bool {
        if let Some(detail) = self.detail.as_ref() {
            return !self.detail_changes_collapsed && idx < detail.entries.len();
        }
        self.entry_order().contains(&idx)
    }

    pub fn scroll_up(&mut self, rows: usize) {
        if self.detail.is_some() {
            self.detail_scroll_up(rows);
            return;
        }
        self.scroll = self.scroll.saturating_sub(rows);
    }

    pub fn scroll_down(&mut self, rows: usize) {
        if self.detail.is_some() {
            self.detail_scroll_down(rows);
            return;
        }
        let (open, _, viewport) = self.visible_list_layout();
        let max = open.len().saturating_sub(viewport);
        self.scroll = (self.scroll + rows).min(max);
    }

    pub fn scroll_to_bar_y(&mut self, y: u16) -> bool {
        if self.detail.is_some() {
            return self.detail_scroll_to_bar_y(y);
        }
        let (open, _, viewport) = self.visible_list_layout();
        let Some(metrics) =
            scrollbar::vertical_metrics(self.last_scrollbar, open.len(), viewport, self.scroll)
        else {
            return false;
        };
        self.scroll = scrollbar::scroll_for_y(metrics, y);
        true
    }

    /// Compute the visual layout of the change list as a flat sequence of
    /// rows in section order: section headers and entry rows. Used for
    /// selection order and the panel's natural height.
    pub(super) fn list_layout(&self) -> Vec<ListLine> {
        let mut out = Vec::new();
        for section in [
            ChangeSection::Conflicts,
            ChangeSection::Staged,
            ChangeSection::Changes,
            ChangeSection::Untracked,
        ] {
            let mut any = false;
            let open = !self.collapsed_sections.contains(&section);
            for (i, entry) in self.entries.iter().enumerate() {
                if entry.kind.section() == section {
                    if !any {
                        out.push(ListLine::Header(section));
                        any = true;
                    }
                    if open {
                        out.push(ListLine::Entry(i));
                    }
                }
            }
        }
        out
    }

    /// Folded sections that have rows to show, in section order.
    pub(super) fn folded_sections(&self) -> Vec<ChangeSection> {
        [
            ChangeSection::Conflicts,
            ChangeSection::Staged,
            ChangeSection::Changes,
            ChangeSection::Untracked,
        ]
        .into_iter()
        .filter(|section| {
            self.collapsed_sections.contains(section)
                && self.entries.iter().any(|e| e.kind.section() == *section)
        })
        .collect()
    }

    /// Split the drawn list into open-section rows (scrolling in the upper
    /// region) and folded-section headers (pinned to the list area's bottom,
    /// right above COMMITS), both in section order.
    pub(super) fn split_list_layout(&self) -> (Vec<ListLine>, Vec<ListLine>) {
        let folded = self.folded_sections();
        let mut open = Vec::new();
        let mut pinned = Vec::new();
        for section in [
            ChangeSection::Conflicts,
            ChangeSection::Staged,
            ChangeSection::Changes,
            ChangeSection::Untracked,
        ] {
            let mut any = false;
            let is_folded = folded.contains(&section);
            for (i, entry) in self.entries.iter().enumerate() {
                if entry.kind.section() != section {
                    continue;
                }
                if !any {
                    if is_folded {
                        pinned.push(ListLine::Header(section));
                    } else {
                        open.push(ListLine::Header(section));
                    }
                    any = true;
                }
                if !is_folded {
                    open.push(ListLine::Entry(i));
                }
            }
        }
        (open, pinned)
    }

    /// `(open_rows, folded_headers, open_viewport_height)` for the last
    /// drawn list area: folded headers pinned at the bottom take rows from
    /// the scrolling open region above them.
    pub(super) fn visible_list_layout(&self) -> (Vec<ListLine>, Vec<ListLine>, usize) {
        let (open, folded) = self.split_list_layout();
        let list_h = self.last_list_area.height as usize;
        let open_h = list_h.saturating_sub(folded.len().min(list_h));
        (open, folded, open_h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListLine {
    Header(ChangeSection),
    Entry(usize),
}

pub(super) fn section_label(section: ChangeSection) -> &'static str {
    match section {
        ChangeSection::Conflicts => "MERGE CONFLICTS",
        ChangeSection::Staged => "STAGED CHANGES",
        ChangeSection::Changes => "CHANGES",
        ChangeSection::Untracked => "UNTRACKED",
    }
}
