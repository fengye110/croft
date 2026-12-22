//! File → Open Recent: the submenu's rows, reopening a stored workspace,
//! clearing the store, and recording the workspaces this app opens.

use super::*;
use crate::recent::RecentTarget;

impl App {
    /// Remember `target` as opened now. Best-effort: a store write failure
    /// must never disturb the workspace change that triggered it.
    pub(super) fn note_recent(&self, target: RecentTarget) {
        let _ = crate::recent::record(&self.recent_path, target);
    }

    /// Record the workspace just opened by a re-root. `open_workspace_file`
    /// marks the pending `.code-workspace` first, so that open records one
    /// `WorkspaceFile` row instead of its primary folder. The guided tour's
    /// `without_terminal_sync` re-root records nothing.
    pub(super) fn note_workspace_recent(&mut self, sync_terminals: bool) {
        let pending_file = self.pending_recent_workspace_file.take();
        if !sync_terminals {
            return;
        }
        let target = match pending_file {
            Some(path) => RecentTarget::WorkspaceFile { path },
            None => {
                let primary = self.roots.primary().to_path_buf();
                RecentTarget::Folder {
                    path: primary.canonicalize().unwrap_or(primary),
                }
            }
        };
        self.note_recent(target);
    }

    /// Rows of the File menu's Open Recent submenu: Reopen Closed Editor,
    /// then the stored workspaces newest first (or an empty-state header),
    /// then Clear Recently Opened when there is something to clear.
    pub(super) fn recent_submenu_items(&self) -> Vec<MenuEntry> {
        let mut items = vec![
            MenuEntry::item(
                "Reopen Closed Editor",
                MenuAction::RunCommand(
                    crate::widgets::command_palette::Command::ReopenClosedEditor,
                ),
            ),
            MenuEntry::Separator,
        ];
        let entries = crate::recent::load(&self.recent_path);
        if entries.is_empty() {
            items.push(MenuEntry::header("No Recent Workspaces"));
            return items;
        }
        let home = crate::recent::home_dir();
        let max_cells = crate::recent::label_cells_for_terminal(self.last_frame_area.width);
        for entry in entries {
            let label = crate::recent::label_within(&entry, home.as_deref(), max_cells);
            items.push(MenuEntry::item(label, MenuAction::OpenRecent(entry.target)));
        }
        items.push(MenuEntry::Separator);
        items.push(MenuEntry::item(
            "Clear Recently Opened",
            MenuAction::ClearRecent,
        ));
        items
    }

    /// Open a row chosen from Open Recent.
    pub(super) fn open_recent_target(&mut self, target: RecentTarget) {
        match target {
            RecentTarget::Folder { path } => {
                if !path.is_dir() {
                    self.status = if path.exists() {
                        format!("Recent path is not a folder: {}", path.display())
                    } else {
                        format!("Recent folder no longer exists: {}", path.display())
                    };
                    return;
                }
                let folder = path.canonicalize().unwrap_or(path);
                let current = self.workspace_root().to_path_buf();
                let current = current.canonicalize().unwrap_or(current);
                if folder == current {
                    self.note_recent(RecentTarget::Folder {
                        path: folder.clone(),
                    });
                    self.status = format!(
                        "Already in {}",
                        crate::widgets::zoxide_jump::display_path(&folder)
                    );
                    return;
                }
                self.change_workspace_root(folder);
            }
            RecentTarget::WorkspaceFile { path } => {
                let workspace_file = path.canonicalize().unwrap_or(path);
                if !workspace_file.is_file() {
                    self.status = if workspace_file.exists() {
                        format!(
                            "Recent workspace path is not a file: {}",
                            workspace_file.display()
                        )
                    } else {
                        format!(
                            "Recent workspace file no longer exists: {}",
                            workspace_file.display()
                        )
                    };
                    return;
                }
                self.open_workspace_file(&workspace_file);
            }
            RecentTarget::Ssh { host, path } => {
                self.request_remote_launch(host, path);
            }
        }
    }

    /// Clear the recent-workspace store from the submenu's last row.
    pub(super) fn clear_recent_workspaces(&mut self) {
        match crate::recent::clear(&self.recent_path) {
            Ok(()) => self.status = String::from("Cleared recently opened workspaces"),
            Err(e) => {
                self.status = format!("Could not clear recently opened workspaces: {e}");
            }
        }
    }
}
