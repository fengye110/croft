//! What a click lands on: the header pills, the branch name, a row's stage, unstage and
//! discard icons, the Commit and Initialize buttons, and a nested repository's Open button.

use super::*;

impl SourceControlPanel {
    /// True when (x, y) lands on the "⋯" header pill, so the App can open
    /// the Source Control actions menu.
    pub fn click_more(&self, x: u16, y: u16) -> bool {
        rect_hit(self.header_more_btn, x, y)
    }

    /// Returns the entry index when (x, y) lands inside the Discard icon
    /// of the currently-selected row. The widget only paints this icon on
    /// the selected unstaged row, so a hit implies that row is the action
    /// target.
    pub fn click_discard_action(&self, x: u16, y: u16) -> Option<usize> {
        let a = self.last_row_actions?;
        rect_hit(a.discard, x, y).then_some(a.entry_idx)
    }

    /// Returns the entry index when (x, y) lands inside the Stage icon of
    /// the currently-selected row. Mirrors `click_discard_action`.
    pub fn click_stage_action(&self, x: u16, y: u16) -> Option<usize> {
        let a = self.last_row_actions?;
        rect_hit(a.stage, x, y).then_some(a.entry_idx)
    }

    /// Returns the entry index when (x, y) lands inside the Unstage icon
    /// of the currently-selected *staged* row. The widget only paints this
    /// icon on a selected staged row, so a hit implies that row.
    pub fn click_unstage_action(&self, x: u16, y: u16) -> Option<usize> {
        let a = self.last_row_actions?;
        rect_hit(a.unstage, x, y).then_some(a.entry_idx)
    }

    /// True when (x, y) lands on the branch name, so the App can open the
    /// Checkout / Create Branch picker.
    pub fn click_branch(&self, x: u16, y: u16) -> bool {
        rect_hit(self.last_branch_area, x, y)
    }

    /// True when (x, y) lands on the commit section header, so the App can
    /// fold or unfold the message box and Commit button (or, in history
    /// detail, the read-only message box).
    pub fn click_commit_header(&self, x: u16, y: u16) -> bool {
        rect_hit(self.commit_header_area, x, y)
    }

    /// True when (x, y) lands on the close button of the history detail's
    /// COMMIT header, so the App can return to the working changes.
    pub fn click_detail_close(&self, x: u16, y: u16) -> bool {
        rect_hit(self.detail_close_area, x, y)
    }

    /// Fold or unfold the commit composer (message box and Commit button).
    pub fn toggle_commit_collapsed(&mut self) {
        self.commit_collapsed = !self.commit_collapsed;
    }

    /// True when (x, y) lands on the header refresh pill, so the App can
    /// force an immediate git re-scan.
    pub fn click_header_refresh(&self, x: u16, y: u16) -> bool {
        rect_hit(self.header_refresh_btn, x, y)
    }

    /// True when (x, y) lands on the CHANGES header's `↑` previous-file
    /// arrow (F2 does the same from the keyboard).
    pub fn click_changes_prev(&self, x: u16, y: u16) -> bool {
        rect_hit(self.changes_prev_btn, x, y)
    }

    /// True when (x, y) lands on the CHANGES header's `↓` next-file arrow
    /// (F3 does the same from the keyboard).
    pub fn click_changes_next(&self, x: u16, y: u16) -> bool {
        rect_hit(self.changes_next_btn, x, y)
    }

    /// True when (x, y) lands on the CHANGES header's view-mode toggle icon
    /// (flat / tree; the list's `t` key does the same).
    pub fn click_changes_view_toggle(&self, x: u16, y: u16) -> bool {
        rect_hit(self.changes_view_btn, x, y)
    }

    pub fn click_button(&self, x: u16, y: u16) -> bool {
        rect_hit(self.last_button_area, x, y)
    }

    pub fn click_init_repo_button(&self, x: u16, y: u16) -> bool {
        rect_hit(self.last_init_repo_button_area, x, y)
    }

    /// The subfolder repo whose Open button (x, y) lands on (#1227).
    pub fn click_nested_repo(&self, x: u16, y: u16) -> Option<std::path::PathBuf> {
        self.nested_repo_button_areas
            .iter()
            .find(|(r, _)| rect_hit(*r, x, y))
            .map(|(_, path)| path.clone())
    }
}

/// Whether the cell at (x, y) lies inside `rect`: the left and top edges
/// count, the right and bottom edges do not, and an empty rect is never hit.
pub(super) fn rect_hit(rect: Rect, x: u16, y: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && x >= rect.x
        && x < rect.x + rect.width
        && y >= rect.y
        && y < rect.y + rect.height
}
