//! Right-click menus (#2739): what a right-click lands on, and the menu
//! each of those things opens. [`App::right_click_target`] names the item
//! under the pointer; [`App::open_context_menu`] builds that item's menu at
//! a spot and gives its pane the keys. Kept apart so the keyboard can name
//! the item another way and open the very same menu:
//! [`App::show_context_menu`] (Alt+M, Shift+F10, the Menu key) names what
//! has the keys.

use super::*;
use crate::widgets::source_control::KeyStop;

/// The item a right-click opens a menu for, with what its menu is built
/// from.
pub(super) enum MenuTarget {
    /// The minimap strip: the Minimap toggle and its Side submenu.
    Minimap,
    /// A COMMITS graph row (#1627): the commit's actions.
    Commit(crate::git::GraphCommit),
    /// 右键落在 COMMITS 图某条分支连线上：在提交菜单基础上追加“只显示
    /// 该分支”，并保持这条线原来的颜色。
    CommitRail {
        commit: crate::git::GraphCommit,
        branch: String,
        color_lane: usize,
        /// 分支线上的分支节点提交（通常是该分支 tip），用作只显示该分支后
        /// 的选中/回退目标，不能用可能属于其它分支的鼠标行提交。
        target_hash: String,
    },
    /// A PROBLEMS diagnostic row: Fix with Navigator (#374).
    Problem {
        path: PathBuf,
        item: crate::widgets::problems::ProblemItem,
    },
    /// A Run and Debug row, by its index (#1546). A row with no actions (a
    /// header, a scope) opens no menu, and nothing else is tried.
    DebugRow(usize),
    /// Run and Debug 的 DEBUG CONSOLE 输出区：Copy 当前选区 / Select All。
    DebugConsole,
    /// 底部 OUTPUT 面板日志正文：Copy 当前选区 / Select All 当前通道。
    Output,
    /// An OUTLINE row (#369): where its symbol is, and the symbol's name
    /// and first and last lines for its own tab.
    OutlineSymbol {
        path: PathBuf,
        line: u32,
        col: u32,
        name: String,
        first: usize,
        last: usize,
    },
    /// A CAPTURES row, by its index (#372).
    Capture(usize),
    /// An editor tab, by its index.
    Tab(usize),
    /// A terminal pane, or a folded pane's strip, by its index.
    Terminal(usize),
    /// The Explorer: a row's node (the sticky band's pinned folder where
    /// the band covers a row, #117), or `None` for the space below the rows.
    Explorer(Option<usize>),
    /// The editor gutter at a 0-based line: bookmarks and breakpoints.
    Gutter(usize),
    /// The editor's text at a buffer position: the symbol's actions, then
    /// the clipboard and the palette.
    Text { row: usize, col: usize },
}

impl App {
    /// 从连线识别出的候选分支名中选一个用于 “Show Only This Branch”：
    /// 本地分支优先，其次任意已知分支（远端分支），分支列表尚未加载时回退
    /// 第一个候选。
    pub(super) fn pick_commit_graph_rail_branch(&self, candidates: &[String]) -> Option<String> {
        for name in candidates {
            if self
                .commit_graph_branches
                .iter()
                .any(|branch| branch.name.as_str() == name.as_str() && !branch.is_remote)
            {
                return Some(name.clone());
            }
        }
        for name in candidates {
            if self.commit_graph_branches.iter().any(|branch| {
                branch.name.as_str() == name.as_str()
                    && (!branch.is_remote || self.commit_graph_options.show_remote_branches)
            }) {
                return Some(name.clone());
            }
        }
        // 分支列表已加载时只接受列表里的真实分支，避免把 tag/reflog 等
        // 其它装饰误当成分支；列表尚未加载时才回退第一个候选。
        if self.commit_graph_branches.is_empty() {
            candidates.first().cloned()
        } else {
            None
        }
    }

    /// 键盘打开 COMMITS 当前选中提交的菜单时，若该提交所在节点 lane 能识别
    /// 出分支线，则返回与右键分支连线相同的菜单目标，保证新增的 “Show Only
    /// This Branch” 也有键盘入口；否则保持普通提交菜单。
    fn commit_graph_menu_target(&self, commit: crate::git::GraphCommit) -> MenuTarget {
        if let Some(hit) = self.commit_graph.selected_rail_branch()
            && let Some(branch) = self.pick_commit_graph_rail_branch(&hit.candidates)
        {
            return MenuTarget::CommitRail {
                commit,
                branch,
                color_lane: hit.color_lane,
                target_hash: hit.commit_hash,
            };
        }
        MenuTarget::Commit(commit)
    }

    /// What a right-click at `(col, row)` opens a menu for, trying the
    /// spots in an order that lets the one drawn on top win. `in_tree`,
    /// `in_editor` and `terminal_hit` are the mouse handler's own reading
    /// of the spot.
    pub(super) fn right_click_target(
        &self,
        col: u16,
        row: u16,
        in_tree: bool,
        in_editor: bool,
        terminal_hit: Option<usize>,
    ) -> Option<MenuTarget> {
        // Minimap strip right-click: the VS Code-style options menu
        // (Minimap toggle + Side submenu). Checked first so the strip
        // wins over the editor pane it sits beside.
        if rect_contains(self.minimap.img_rect, col, row) {
            return Some(MenuTarget::Minimap);
        }
        // A COMMITS graph row (#1627): the commit's actions. COMMITS 可能在
        // Source Control 侧栏，也可能在编辑器标签页中。
        if (self.commit_graph_in_editor()
            || (self.show_tree && self.sidebar_view == SidebarView::SourceControl))
            && rect_contains(self.commit_graph.last_area, col, row)
            && !rect_contains(self.commit_graph.last_scrollbar, col, row)
            && let Some(commit) = self.commit_graph.commit_at(row)
        {
            if let Some(hit) = self.commit_graph.rail_branch_at(col, row)
                && let Some(branch) = self.pick_commit_graph_rail_branch(&hit.candidates)
            {
                return Some(MenuTarget::CommitRail {
                    commit: commit.clone(),
                    branch,
                    color_lane: hit.color_lane,
                    target_hash: hit.commit_hash,
                });
            }
            return Some(MenuTarget::Commit(commit.clone()));
        }
        // A PROBLEMS diagnostic row: Fix with Navigator (#374).
        if self.bottom_panel_tab == BottomPanelTab::Problems
            && rect_contains(self.problems.last_area, col, row)
            && let Some((path, item)) = self.problems.diagnostic_at(row)
        {
            return Some(MenuTarget::Problem { path, item });
        }
        // OUTPUT 面板日志正文（底部宽面板）：所有通道都支持复制选区或
        // 全选当前过滤后的输出；工具栏、下拉列表与滚动条不弹日志菜单。
        if self.show_terminal
            && self.bottom_panel_tab == BottomPanelTab::Output
            && !self.output.dropdown_open()
            && self.output.has_visible_lines()
            && rect_contains(self.output.body_area(), col, row)
            && !rect_contains(self.output.last_scrollbar, col, row)
        {
            return Some(MenuTarget::Output);
        }
        // DEBUG CONSOLE 输出区（底部宽面板）：复制选区或全选日志；
        // 滚动条列不弹菜单。
        if self.show_terminal
            && self.bottom_panel_tab == BottomPanelTab::DebugConsole
            && rect_contains(self.run_debug.last_console_area, col, row)
            && !rect_contains(self.run_debug.last_console_scrollbar, col, row)
            && !self.run_debug.console_tail.is_empty()
        {
            return Some(MenuTarget::DebugConsole);
        }
        // A Run and Debug row: copy a variable's value or
        // expression, watch it, or copy the call stack (#1546).
        if in_tree
            && self.sidebar_view == SidebarView::RunDebug
            && !rect_contains(self.run_debug.last_scrollbar, col, row)
            && let Some(idx) = self.run_debug.debug_row_at(row)
        {
            return Some(MenuTarget::DebugRow(idx));
        }
        // An OUTLINE row: go to the symbol, or open it as its own
        // tab (#369).
        if rect_contains(self.outline.last_area, col, row)
            && let Some(idx) = self.outline.row_at(row)
            && let Some((path, line, col)) = self.outline.jump_target(idx)
            && let Some(sym) = self.outline.symbols().get(idx)
        {
            return Some(MenuTarget::OutlineSymbol {
                path,
                line,
                col,
                name: sym.name.clone(),
                first: sym.range_start_line as usize,
                last: sym.range_end_line as usize,
            });
        }
        // A CAPTURES row (#372).
        if self.bottom_panel_tab == BottomPanelTab::Captures
            && rect_contains(self.captures.last_area, col, row)
            && let Some(idx) = self.captures.row_at(col, row)
        {
            return Some(MenuTarget::Capture(idx));
        }
        // Editor tab strip: right-click on a tab opens the
        // Close / Close Others / Close to the Right / Close All
        // menu. Routed here BEFORE the explorer branch so the
        // hit-test wins even when the editor pane shares its
        // column with the sidebar.
        if let Some(tab_idx) = self.editor.tab_at(col, row) {
            return Some(MenuTarget::Tab(tab_idx));
        }
        // A folded pane clears its `last_area`, so `terminal_at_pos`
        // can never name one and the menu's "Expand Terminal" branch
        // was unreachable while KEYBINDINGS.md advertised it (#313).
        // Fall back to the strips so a folded pane has a second
        // gesture rather than left-click alone.
        let terminal_hit = terminal_hit.or_else(|| {
            self.panel_hits
                .collapsed_strips
                .iter()
                .position(|r| rect_contains(*r, col, row))
        });
        if self.bottom_panel_tab == BottomPanelTab::Terminal
            && let Some(idx) = terminal_hit
        {
            return Some(MenuTarget::Terminal(idx));
        }
        if in_tree && self.sidebar_view == SidebarView::Explorer {
            // A right-click on the sticky band context-menus the
            // PINNED directory, not the covered row (#117): the band
            // hit wins the row resolution and the menu flow proceeds
            // for that node.
            let node_idx = self
                .tree
                .sticky_row_at(row)
                .or_else(|| self.tree.node_at_y(row));
            return Some(MenuTarget::Explorer(node_idx));
        }
        // Editor gutter: right-click in the glyph margin / line-number
        // column opens the breakpoint menu (Add / Remove Breakpoint,
        // Add Conditional / Edit Condition), mirroring VS Code's
        // glyph-margin context menu. Routed before the body branch so a
        // gutter click never falls through to the symbol menu. Diff /
        // sheet / image tabs have no debuggable source lines.
        if in_editor
            && self.editor.diff.is_none()
            && self.editor.sheet.is_none()
            && self.editor.image.is_none()
            && !self.editor.commit_graph_view
            && let Some(line0) = self.editor.gutter_line_at(col, row)
        {
            return Some(MenuTarget::Gutter(line0));
        }
        // Editor body: right-click over a text buffer opens the symbol
        // menu (Go to Definition / Rename Symbol / Change All
        // Occurrences). Read-only diff / sheet / image tabs have no
        // symbols, so they're excluded.
        if in_editor
            && self.editor.diff.is_none()
            && self.editor.sheet.is_none()
            && self.editor.image.is_none()
            && !self.editor.commit_graph_view
            && let Some((row, col)) = self.editor.buffer_pos_at(col, row)
        {
            return Some(MenuTarget::Text { row, col });
        }
        None
    }

    /// Open `target`'s menu with its top-left at `at`, giving the keys to
    /// the pane it is in and picking the item where a right-click picks it
    /// (an Explorer row, a capture, a terminal pane).
    pub(super) fn open_context_menu(&mut self, target: MenuTarget, at: (u16, u16)) {
        self.context_menu_editor_owner = None;
        match target {
            MenuTarget::Minimap => self.open_minimap_menu(at.0, at.1),
            MenuTarget::Commit(commit) => {
                let menu = self.commit_graph_menu(at, &commit, None);
                if self.commit_graph_in_editor() {
                    self.focus_pane(Pane::Editor);
                } else {
                    self.focus_pane(Pane::Tree);
                }
                self.context_menu = Some(menu);
            }
            MenuTarget::CommitRail {
                commit,
                branch,
                color_lane,
                target_hash,
            } => {
                let menu =
                    self.commit_graph_menu(at, &commit, Some((&branch, color_lane, &target_hash)));
                if self.commit_graph_in_editor() {
                    self.focus_pane(Pane::Editor);
                } else {
                    self.focus_pane(Pane::Tree);
                }
                self.context_menu = Some(menu);
            }
            // Offered whether or not a navigator is seated, like the
            // CAPTURES ask: the menu model has no disabled state, and a
            // refusal that says why beats a greyed entry.
            MenuTarget::Problem { path, item } => {
                self.context_menu = Some(ContextMenu::flat(
                    at,
                    vec![
                        (
                            String::from("Copy"),
                            MenuAction::CopyProblem {
                                path: path.clone(),
                                item: item.clone(),
                            },
                        ),
                        (
                            String::from("Copy Message"),
                            MenuAction::CopyProblemMessage(item.message.clone()),
                        ),
                        (
                            String::from("Fix with Navigator"),
                            MenuAction::FixProblemWithNavigator { path, item },
                        ),
                    ],
                    self.tree.root.clone(),
                ));
            }
            MenuTarget::DebugRow(idx) => {
                self.run_debug.put_row_cursor(idx);
                let items = self.debug_row_menu(idx);
                if !items.is_empty() {
                    self.context_menu = Some(ContextMenu::flat(at, items, self.tree.root.clone()));
                }
            }
            MenuTarget::DebugConsole => {
                self.focus_pane(Pane::Terminal);
                let mut items = Vec::new();
                if self.run_debug.has_console_selection() {
                    items.push((String::from("Copy"), MenuAction::DebugConsoleCopy));
                }
                if !self.run_debug.console_tail.is_empty() {
                    items.push((
                        String::from("Select All"),
                        MenuAction::DebugConsoleSelectAll,
                    ));
                }
                if !items.is_empty() {
                    self.context_menu = Some(ContextMenu::flat(at, items, self.tree.root.clone()));
                }
            }
            MenuTarget::Output => {
                self.focus_pane(Pane::Terminal);
                let mut items = Vec::new();
                if self.output.has_selection() {
                    items.push((String::from("Copy"), MenuAction::OutputCopy));
                }
                if self.output.has_visible_lines() {
                    items.push((String::from("Select All"), MenuAction::OutputSelectAll));
                }
                if !items.is_empty() {
                    self.context_menu = Some(ContextMenu::flat(at, items, self.tree.root.clone()));
                }
            }
            MenuTarget::OutlineSymbol {
                path,
                line,
                col,
                name,
                first,
                last,
            } => {
                self.context_menu = Some(ContextMenu::flat(
                    at,
                    vec![
                        (
                            String::from("Go to Symbol"),
                            MenuAction::GoToOutlineSymbol {
                                path: path.clone(),
                                line,
                                col,
                            },
                        ),
                        (
                            String::from("Open Symbol in Its Own Tab"),
                            MenuAction::OpenSymbolTab {
                                path,
                                name,
                                first,
                                last,
                            },
                        ),
                    ],
                    self.tree.root.clone(),
                ));
            }
            // The ask is offered whether or not a navigator is seated, and
            // says so if none is (#372).
            MenuTarget::Capture(idx) => {
                self.captures.select_index(idx);
                self.context_menu = Some(ContextMenu::flat(
                    at,
                    vec![(
                        String::from("Ask Navigator About This Line"),
                        MenuAction::AskNavigatorAboutCapture,
                    )],
                    self.tree.root.clone(),
                ));
            }
            MenuTarget::Tab(tab_idx) => {
                self.focus_pane(Pane::Editor);
                let tab_path = self.editor.tab_path(tab_idx);
                let items = build_tab_context_menu_items(
                    tab_idx,
                    self.editor.tab_count(),
                    self.editor_layout.is_split(),
                    tab_path.as_deref(),
                    !self.session.is_remote && cfg!(target_os = "macos"),
                    self.editor.is_preview(tab_idx),
                    self.editor.is_pinned(tab_idx),
                );
                self.context_menu = Some(ContextMenu {
                    crumb: None,
                    scroll: Default::default(),
                    submenu_scroll: Default::default(),
                    look: MenuLook::Panel,
                    keyed: true,
                    origin: at,
                    items,
                    selected: 0,
                    open_submenu: None,
                    submenu_selected: 0,
                    target_dir: self.tree.root.clone(),
                    context_shortcut: false,
                });
            }
            MenuTarget::Terminal(idx) => self.open_terminal_menu(idx, at),
            MenuTarget::Explorer(node_idx) => self.open_explorer_menu(node_idx, at),
            MenuTarget::Gutter(line0) => self.open_gutter_menu(line0, at),
            MenuTarget::Text { row, col } => self.open_text_menu(row, col, at),
        }
        // Every menu opened here is a right-click menu (or the same menu
        // shown for the keyboard), so its bottom edge names Alt+M.
        if let Some(menu) = self.context_menu.as_mut() {
            menu.context_shortcut = true;
        }
    }

    /// Show Context Menu (Alt+M, Shift+F10, the Menu key; #2739): the
    /// right-click menu of what has the keys, opened just below it, as in
    /// VS Code. Where what has the keys has no right-click menu, nothing
    /// opens.
    pub(super) fn show_context_menu(&mut self) {
        if let Some((target, at)) = self.keyboard_menu_target() {
            self.open_context_menu(target, at);
        }
    }

    /// What the keys are on, named as a right-click names it, and where its
    /// menu opens: below the caret, the selected Explorer row, the picked
    /// COMMITS row or the selected capture; at the active terminal pane's
    /// cursor; under the first problem shown.
    fn keyboard_menu_target(&mut self) -> Option<(MenuTarget, (u16, u16))> {
        match self.focus {
            Pane::Editor => self.caret_menu_target(),
            Pane::Tree => self.sidebar_menu_target(),
            Pane::Terminal => self.panel_menu_target(),
        }
    }

    /// The text's menu at the caret, for an open text tab (a diff, sheet or
    /// picture has none, as for a right-click).
    fn caret_menu_target(&mut self) -> Option<(MenuTarget, (u16, u16))> {
        if self.editor.commit_graph_view {
            // 编辑器里的 COMMITS 标签页：菜单键打开当前选中 commit 的菜单。
            let row = self.commit_graph.selected_row()?;
            let commit = self.commit_graph.selected_commit()?.clone();
            let area = self.commit_graph.last_area;
            let y = row_drawn(area, |y| self.commit_graph.row_index_at(y) == Some(row));
            let target = self.commit_graph_menu_target(commit);
            return Some((target, (area.x + 2, y.saturating_add(1))));
        }
        let editor = &mut self.editor;
        if editor.tab_count() == 0
            || editor.diff.is_some()
            || editor.sheet.is_some()
            || editor.image.is_some()
            || editor.commit_graph_view
        {
            return None;
        }
        editor.ensure_cursor_col_visible();
        let inner = editor.last_inner;
        let at = editor
            .cursor_screen_pos()
            .map(|(x, y)| (x, y.saturating_add(1)))
            .unwrap_or((inner.x + editor.last_gutter_width + 1, inner.y));
        let target = MenuTarget::Text {
            row: editor.cursor_row,
            col: editor.cursor_col,
        };
        Some((target, at))
    }

    /// The Explorer's selected row (the workspace's menu in an empty
    /// tree), the picked commit while COMMITS has the keys, or the Run and
    /// Debug row the keyboard is on.
    fn sidebar_menu_target(&self) -> Option<(MenuTarget, (u16, u16))> {
        if !self.show_tree {
            return None;
        }
        match self.sidebar_view {
            SidebarView::Explorer => {
                let area = self.tree.last_area;
                let Some(last) = self.tree.nodes.len().checked_sub(1) else {
                    return Some((MenuTarget::Explorer(None), (area.x + 2, area.y + 1)));
                };
                let idx = self.tree.selected.min(last);
                let y = row_drawn(area, |y| self.tree.node_at_y_next_frame(y) == Some(idx));
                Some((
                    MenuTarget::Explorer(Some(idx)),
                    (area.x + 2, y.saturating_add(1)),
                ))
            }
            // The Run and Debug row the keyboard is on (#2748), when it has
            // a menu: a variable, a watch or a frame.
            SidebarView::RunDebug => {
                let idx = self.run_debug.row_cursor?;
                if self.debug_row_menu(idx).is_empty() {
                    return None;
                }
                let area = self.run_debug.last_area;
                let y = self.run_debug.row_cursor_y().unwrap_or(area.y);
                Some((MenuTarget::DebugRow(idx), (area.x + 2, y.saturating_add(1))))
            }
            SidebarView::SourceControl if self.source_control.keys == KeyStop::Commits => {
                let row = self.commit_graph.selected_row()?;
                let commit = self.commit_graph.selected_commit()?.clone();
                let area = self.commit_graph.last_area;
                let y = row_drawn(area, |y| self.commit_graph.row_index_at(y) == Some(row));
                let target = self.commit_graph_menu_target(commit);
                Some((target, (area.x + 2, y.saturating_add(1))))
            }
            _ => None,
        }
    }

    /// The active terminal pane, the selected capture or the first problem
    /// shown, by the bottom panel's tab.
    fn panel_menu_target(&self) -> Option<(MenuTarget, (u16, u16))> {
        if !self.show_terminal {
            return None;
        }
        match self.bottom_panel_tab {
            BottomPanelTab::Terminal => {
                let idx = self.active_terminal;
                let pane = self.terminals.get(idx)?;
                let inner = pane.last_inner;
                let at = pane
                    .screen_cursor()
                    .map(|(x, y)| (x, y.saturating_add(1)))
                    .unwrap_or((inner.x + 1, inner.y + 1));
                Some((MenuTarget::Terminal(idx), at))
            }
            BottomPanelTab::DebugConsole if !self.run_debug.console_tail.is_empty() => {
                let area = self.run_debug.last_console_area;
                Some((MenuTarget::DebugConsole, (area.x + 1, area.y)))
            }
            BottomPanelTab::Output if self.output.has_visible_lines() => {
                let body = self.output.body_area();
                (body.height > 0).then_some((MenuTarget::Output, (body.x + 1, body.y)))
            }
            BottomPanelTab::Captures => {
                let idx = self.captures.selected_index()?;
                let area = self.captures.last_area;
                let at = self
                    .captures
                    .row_rect(idx)
                    .map_or((area.x + 2, area.y + 1), |r| {
                        (r.x + 2, r.y.saturating_add(1))
                    });
                Some((MenuTarget::Capture(idx), at))
            }
            BottomPanelTab::Problems => {
                let area = self.problems.last_area;
                let (y, (path, item)) = self.problems.first_diagnostic_next_frame()?;
                Some((
                    MenuTarget::Problem { path, item },
                    (area.x + 2, y.saturating_add(1)),
                ))
            }
            _ => None,
        }
    }

    /// Terminal pane `idx`'s menu: the `…`-overflow equivalent. Rename and
    /// Clear (the gaps vs VS Code's toolbar); split/close already have
    /// buttons and chords.
    fn open_terminal_menu(&mut self, idx: usize, at: (u16, u16)) {
        self.active_terminal = idx;
        self.focus_pane(Pane::Terminal);
        // A folded pane cannot BE the active one: `focus_pane`
        // runs `sync_focus_flags`, whose invariant walks focus to
        // the nearest expanded neighbour rather than leave it on
        // a pane with nothing painted. Entries carrying `idx` are
        // unaffected, but the ones that read `active_terminal`
        // would act on that neighbour while this menu names THIS
        // pane - and the broadcast entry read its label from
        // `idx` while toggling the neighbour, so it could say
        // "Exclude from Broadcast" and include a different pane.
        // Each of them is also a gesture on a grid the user
        // cannot see while the pane is a strip.
        let folded = self.terminals.get(idx).is_some_and(|t| t.collapsed);
        let mut items: Vec<MenuEntry> = Vec::new();
        // Copy and Paste lead the menu, as they do in VS Code's
        // terminal. Both act on the ACTIVE pane, so a folded one
        // offers neither: focus has already walked to an expanded
        // neighbour, and pasting into a grid the user cannot see
        // is worse than not offering the entry at all.
        if !folded {
            // Copy appears only while there is something to copy.
            // The menu model has no disabled state, and an entry
            // that silently copies nothing is worse than no entry.
            if self.terminals[idx]
                .selection()
                .is_some_and(|s| s.has_area())
            {
                items.push(MenuEntry::Item {
                    label: String::from("Copy"),
                    action: MenuAction::TerminalCopySelection,
                });
            }
            items.push(MenuEntry::Item {
                label: String::from("Paste"),
                action: MenuAction::TerminalPaste,
            });
        }
        items.push(MenuEntry::Item {
            label: String::from("Rename Terminal"),
            action: MenuAction::RenameTerminal(idx),
        });
        items.push(MenuEntry::Item {
            label: String::from("Clear"),
            action: MenuAction::ClearTerminal(idx),
        });
        // Split and Kill, as in VS Code's terminal menu (#1598):
        // GNOME Terminal and Konsole keep Ctrl+Shift+T / W for
        // their own New Tab and Close Tab, so off the kitty
        // protocol this menu is the keyboard-free route. Split
        // opens beside the ACTIVE pane, so a folded one offers
        // only Kill, which carries its own index; a lone pane
        // cannot be closed, so it offers no Kill.
        if !folded {
            items.push(MenuEntry::Item {
                label: String::from("Split Terminal"),
                action: MenuAction::SplitTerminal,
            });
        }
        if self.terminals.len() > 1 {
            items.push(MenuEntry::Item {
                label: String::from("Kill Terminal"),
                action: MenuAction::KillTerminal(idx),
            });
        }
        if !folded {
            items.extend([
                MenuEntry::Item {
                    label: String::from("Quick Select"),
                    action: MenuAction::TerminalQuickSelect,
                },
                MenuEntry::Item {
                    label: String::from("Copy Mode"),
                    action: MenuAction::TerminalCopyMode,
                },
                MenuEntry::Item {
                    label: String::from("Command History"),
                    action: MenuAction::TerminalCommandHistory,
                },
                MenuEntry::Item {
                    label: String::from("Open Scrollback in Editor"),
                    action: MenuAction::OpenScrollbackInEditor,
                },
            ]);
        }
        // Undo close only appears while a parked pane is alive
        // to restore (the grace window).
        if !self.closed_terminals.is_empty() {
            items.push(MenuEntry::Item {
                label: String::from("Reopen Closed Terminal"),
                action: MenuAction::UndoCloseTerminal,
            });
        }
        // Maximize and broadcast both need a second pane, so a
        // lone terminal doesn't offer them.
        if self.terminals.len() > 1 {
            items.push(MenuEntry::Item {
                label: String::from(if self.terminal_pane_maximized {
                    "Restore Terminal Split"
                } else {
                    "Maximize Terminal"
                }),
                action: MenuAction::ToggleMaximizeTerminal(idx),
            });
            // Collapse is meaningless while maximize owns the
            // whole panel and the flags are ignored, so the entry
            // is not offered there.
            if !self.terminal_pane_maximized {
                items.push(MenuEntry::Item {
                    label: String::from(if self.terminals[idx].collapsed {
                        "Expand Terminal"
                    } else {
                        "Collapse Terminal"
                    }),
                    action: MenuAction::ToggleCollapseTerminal(idx),
                });
            }
            items.push(MenuEntry::Item {
                label: String::from(if self.broadcast_input {
                    "Stop Broadcast Input"
                } else {
                    "Broadcast Input"
                }),
                action: MenuAction::ToggleBroadcastInput,
            });
            if self.broadcast_input && !folded {
                items.push(MenuEntry::Item {
                    label: String::from(if self.terminals[idx].broadcast_excluded {
                        "Include in Broadcast"
                    } else {
                        "Exclude from Broadcast"
                    }),
                    action: MenuAction::ToggleBroadcastExclusion,
                });
            }
        }
        self.context_menu = Some(ContextMenu {
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::Panel,
            keyed: true,
            origin: at,
            items,
            selected: 0,
            open_submenu: None,
            submenu_selected: 0,
            target_dir: self.tree.root.clone(),
            context_shortcut: false,
        });
    }

    /// The Explorer's menu for `node_idx`'s row, or the workspace's for
    /// `None`. A right-click on a row that is not marked picks it alone; on
    /// a marked one it keeps the marks, so the menu acts on all of them.
    fn open_explorer_menu(&mut self, node_idx: Option<usize>, at: (u16, u16)) {
        self.focus_pane(Pane::Tree);
        if let Some(idx) = node_idx {
            let path_clicked = self.tree.nodes[idx].path.clone();
            let already_marked = self.tree.marked.contains(&path_clicked);
            if already_marked {
                self.tree.selected = idx;
            } else {
                self.tree.select_replace(idx);
            }
        }
        let node = node_idx.and_then(|i| self.tree.nodes.get(i));
        let target_dir = crate::widgets::file_tree::create_target_dir_for(node, &self.tree.root);
        let selection = self.tree.action_paths();
        let mut items = self.tree_context_menu_items(node, &selection, &target_dir);
        let clicked = node.map(|n| n.path.clone());
        maybe_add_reveal_in_file_manager(
            &mut items,
            clicked.as_deref(),
            !self.session.is_remote,
            cfg!(target_os = "macos"),
            cfg!(target_os = "linux"),
        );
        self.context_menu = Some(ContextMenu::flat(at, items, target_dir));
    }

    /// The gutter's menu for 0-based line `line0`: bookmarks, then the
    /// line's breakpoint, condition and logpoint, then the navigator's ask.
    fn open_gutter_menu(&mut self, line0: usize, at: (u16, u16)) {
        self.focus_pane(Pane::Editor);
        self.settle_breakpoint_state();
        let line = line0 + 1; // 1-based, as breakpoints are stored
        let (has_bp, has_cond, has_log) = self
            .editor
            .path
            .as_ref()
            .map(|p| {
                let has_bp = self
                    .editor
                    .breakpoints
                    .get(p)
                    .is_some_and(|s| s.contains(&line));
                let has_cond = self
                    .editor
                    .breakpoint_conditions
                    .get(p)
                    .is_some_and(|c| c.contains_key(&line));
                let has_log = self
                    .editor
                    .breakpoint_logs
                    .get(p)
                    .is_some_and(|m| m.contains_key(&line));
                (has_bp, has_cond, has_log)
            })
            .unwrap_or((false, false, false));
        let toggle_label = if has_bp {
            String::from("Remove Breakpoint")
        } else {
            String::from("Add Breakpoint")
        };
        let cond_label = if has_cond {
            String::from("Edit Condition\u{2026}")
        } else {
            String::from("Add Conditional Breakpoint\u{2026}")
        };
        let log_label = if has_log {
            String::from("Edit Logpoint")
        } else {
            String::from("Add Logpoint")
        };
        let mut items = vec![
            // Bookmarks sit above the breakpoint group: same gutter,
            // different tool, and the Bookmarks extension's own
            // labels so the chords read the same as in VS Code.
            (
                String::from("Toggle Bookmark"),
                MenuAction::ToggleBookmarkAt { line },
            ),
            (String::from("Next Bookmark"), MenuAction::NextBookmark),
            (
                String::from("Previous Bookmark"),
                MenuAction::PreviousBookmark,
            ),
            (toggle_label, MenuAction::ToggleBreakpointAt { line }),
            (cond_label, MenuAction::EditBreakpointConditionAt { line }),
            (log_label, MenuAction::EditLogpointAt { line }),
        ];
        // The resident navigator's line-scoped ask, only while
        // one is seated (`line` here is 1-based, the box 0-based).
        if self.pair.host.is_some() {
            items.push((
                String::from("Ask Navigator"),
                MenuAction::AskNavigatorAt {
                    line: line.saturating_sub(1),
                },
            ));
        }
        self.context_menu = Some(ContextMenu::flat(at, items, self.tree.root.clone()));
        self.bind_context_menu_to_active_editor();
    }

    /// 编辑器右键 “Add to Watch” 的表达式：单行选区优先，否则取鼠标下的
    /// 变量或成员访问链（`g_ports[0].valid`、`p->next->field`）。空白处、
    /// 标点或纯数字不提供该菜单项。
    pub(super) fn editor_watch_expression_at(&self, row: usize, col: usize) -> Option<String> {
        let selection = self.editor.selection_text();
        if !selection.is_empty() && !selection.contains('\n') {
            let expr = selection.trim();
            if !expr.is_empty() {
                return Some(expr.to_string());
            }
        }
        watch_path_in_line(self.editor.lines.get(row)?, col)
    }

    /// The text's menu at buffer position `(row, col)`.
    pub(super) fn open_text_menu(&mut self, row: usize, col: usize, at: (u16, u16)) {
        self.focus_pane(Pane::Editor);
        // Selected text, or the word at the clicked position (the caret's
        // word when Shift+F10 opens the menu), can be searched across the
        // workspace from the first menu row. Show Definition sits second
        // right below it; without Find in Files the menu keeps its original
        // Go to Definition / Show Definition order so Show Definition is
        // always the second row.
        let selection_query = self.editor_selection_search_query().is_some();
        let word_at_click = !selection_query
            && self.editor.selection_text().is_empty()
            && self.editor_word_search_query_at(row, col).is_some();
        let mut items = Vec::new();
        let find_in_files = if selection_query {
            Some(MenuAction::SearchSelection)
        } else if word_at_click {
            Some(MenuAction::SearchWordAt { row, col })
        } else {
            None
        };
        if let Some(action) = find_in_files {
            items.push((String::from("Find in Files"), action));
            items.push((
                String::from("Show Definition"),
                MenuAction::ShowDefinitionAt { row, col },
            ));
            items.push((
                String::from("Go to Definition"),
                MenuAction::GoToDefinitionAt { row, col },
            ));
        } else {
            items.push((
                String::from("Go to Definition"),
                MenuAction::GoToDefinitionAt { row, col },
            ));
            items.push((
                String::from("Show Definition"),
                MenuAction::ShowDefinitionAt { row, col },
            ));
        }
        // Only offer "Go to Declaration" when this file's language
        // server actually implements `textDocument/declaration`.
        // TypeScript's vtsls advertises `declarationProvider: false`,
        // so the row is hidden there, exactly as VS Code does.
        if self.editor_language_supports_declaration() {
            items.push((
                String::from("Go to Declaration"),
                MenuAction::GoToDeclarationAt { row, col },
            ));
        }
        // "Go to Type Definition" is offered only when the server
        // implements `textDocument/typeDefinition` (vtsls,
        // basedpyright, rust-analyzer and gopls all do), mirroring
        // VS Code's ordering right after Go to Declaration.
        if self.editor_language_supports_type_definition() {
            items.push((
                String::from("Go to Type Definition"),
                MenuAction::GoToTypeDefinitionAt { row, col },
            ));
        }
        // "Go to Implementations" is offered only when the server
        // implements `textDocument/implementation` (rust-analyzer,
        // gopls, vtsls do), placed right after Type Definition to
        // mirror VS Code's Go To submenu order.
        if self.editor_language_supports_implementation() {
            items.push((
                String::from("Go to Implementations"),
                MenuAction::GoToImplementationAt { row, col },
            ));
        }
        // "Go to References" is offered only when the server
        // implements `textDocument/references` (every server croft
        // ships does), placed last in the Go To group to mirror VS
        // Code's submenu order.
        if self.editor_language_supports_references() {
            items.push((
                String::from("Go to References"),
                MenuAction::GoToReferencesAt { row, col },
            ));
        }
        // Call hierarchy, one level per invocation: who calls
        // this (incoming) and what does this call (outgoing).
        if self.editor_language_supports_call_hierarchy() {
            items.push((
                String::from("Show Incoming Calls"),
                MenuAction::ShowCallsAt {
                    row,
                    col,
                    incoming: true,
                },
            ));
            items.push((
                String::from("Show Outgoing Calls"),
                MenuAction::ShowCallsAt {
                    row,
                    col,
                    incoming: false,
                },
            ));
        }
        items.push((String::from("Go Back"), MenuAction::NavigateBack));
        items.push((String::from("Go Forward"), MenuAction::NavigateForward));
        items.push((
            String::from("Rename Symbol"),
            MenuAction::RenameSymbolAt { row, col },
        ));
        items.push((
            String::from("Change All Occurrences"),
            MenuAction::ChangeAllOccurrencesAt { row, col },
        ));
        // Sharing the lines (#1610), for a file on disk; why a
        // link cannot be made is said when it is asked for.
        if self.editor.path.is_some() {
            items.push((String::from("Copy Permalink"), MenuAction::CopyPermalink));
            items.push((String::from("Open on Remote"), MenuAction::OpenOnRemote));
        }
        if self.editor_language_supports_code_action() {
            items.push((
                String::from("Quick Fix"),
                MenuAction::QuickFixAt { row, col },
            ));
        }
        // The navigator's selection-scoped ask (GitHub-review
        // style), only while one is seated and lines are selected.
        if self.pair.host.is_some()
            && let Some((start, end)) = self.editor.selection_rows()
        {
            items.push((
                String::from("Ask Navigator About Selection"),
                MenuAction::AskNavigatorSelection { start, end },
            ));
        }
        let mut menu = ContextMenu::flat(at, items, self.tree.root.clone());
        let mut debug_items = Vec::new();
        // C/C++ 源码右键：在 Cortex-M3 调试会话中打开当前文件的汇编标签。
        // 运行中也可生成（适配器只读 ELF 镜像），所以不限于暂停态。
        if self.editor_is_text()
            && self
                .editor
                .path
                .as_ref()
                .is_some_and(|path| is_c_source_file(path))
            && self
                .debug
                .sessions
                .focused()
                .is_some_and(|session| session.is_cortex_m3())
            && let Some(path) = self.editor.path.clone()
        {
            debug_items.push(MenuEntry::item(
                "Open Assembly",
                MenuAction::OpenAssembly { path },
            ));
        }
        // 调试暂停时右键编辑器正文：把鼠标下的变量加入 WATCH，或对鼠标
        // 所在行添加/移除断点（标签与行号槽右键菜单一致）。
        if self.run_debug.debug_paused && self.editor_is_text() {
            self.settle_breakpoint_state();
            if let Some(expr) = self.editor_watch_expression_at(row, col) {
                debug_items.push(MenuEntry::item(
                    "Add to Watch",
                    MenuAction::AddDebugWatch(expr),
                ));
            }
            if let Some(path) = self.editor.path.as_ref() {
                let line = row + 1;
                let has_bp = self
                    .editor
                    .breakpoints
                    .get(path)
                    .is_some_and(|s| s.contains(&line));
                let label = if has_bp {
                    "Remove Breakpoint"
                } else {
                    "Add Breakpoint"
                };
                debug_items.push(MenuEntry::item(
                    label,
                    MenuAction::ToggleBreakpointAt { line },
                ));
            }
        }
        if let Some(session) = self.debug.sessions.focused()
            && let Some(inspection) = session.paused_inspection()
            && let Some(path) = self.editor.path.as_ref()
            && self.editor_is_text()
        {
            let action = |jump| MenuAction::DebugCursorAt {
                path: path.clone(),
                line: row + 1,
                inspection,
                jump,
            };
            debug_items.push(MenuEntry::item("Run to Cursor", action(false)));
            if session.can_jump_to_cursor() {
                debug_items.push(MenuEntry::item("Jump to Cursor", action(true)));
            }
        }
        if !debug_items.is_empty() {
            menu.items.push(MenuEntry::Separator);
            menu.items.extend(debug_items);
        }
        // Then the clipboard and the palette, as VS Code's editor
        // menu ends (#1117): the way to copy where the keys are
        // awkward (Linux terminals, the `croft web` canvas).
        // Cut and Paste edit the buffer, so only an editable text
        // view offers them: a rendered preview hides its source
        // and swallows those keys too. Copy takes the selection
        // the view shows.
        let editable = self.editor_is_text();
        let mut clipboard = Vec::new();
        if editable && self.editor.selection.is_some_and(|s| s.has_area()) {
            clipboard.push(MenuEntry::item("Cut", MenuAction::EditorCut));
        }
        if self.editor_view_has_selection() {
            clipboard.push(MenuEntry::item("Copy", MenuAction::EditorCopy));
        }
        if editable {
            clipboard.push(MenuEntry::item("Paste", MenuAction::EditorPaste));
            clipboard.push(MenuEntry::item(
                "Select All",
                MenuAction::RunCommand(crate::command_registry::Command::SelectAll),
            ));
        }
        if !clipboard.is_empty() {
            menu.items.push(MenuEntry::Separator);
            menu.items.extend(clipboard);
        }
        menu.items.push(MenuEntry::Separator);
        menu.items.push(MenuEntry::item(
            "Command Palette",
            MenuAction::ShowCommandPalette,
        ));
        self.context_menu = Some(menu);
        self.bind_context_menu_to_active_editor();
    }
}

/// C/C++ 源码与头文件扩展名：只有这些文件提供右键 “Open Assembly”。
pub(super) fn is_c_source_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx"
            )
        })
}

/// The first row of `area` where `drawn` holds, or the area's top when none
/// does (an item scrolled off): where a keyboard-opened menu hangs from.
fn row_drawn(area: Rect, drawn: impl Fn(u16) -> bool) -> u16 {
    (area.y..area.y + area.height)
        .find(|&y| drawn(y))
        .unwrap_or(area.y)
}

/// 鼠标位置所在的变量访问链：`ident`、`a.b`、`p->next`、`arr[i].field`
/// 及其组合。点击落在链内（包括 `.`、`->`、`[...]`）或紧邻其右的空白时
/// 返回整条表达式；数字字面量、标点或其余空白返回 `None`。
/// 若链是声明中的数组维度（如 `struct lane_port g_ports[2]`），维度属于
/// 声明而不是下标访问，只返回变量名 `g_ports`。
pub(super) fn watch_path_in_line(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let ident_start = |c: char| c.is_alphabetic() || matches!(c, '_' | '$');
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let skip_blanks = |mut i: usize| {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        i
    };
    let mut i = 0;
    while i < chars.len() {
        if !ident_start(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < chars.len() && ident(chars[i]) {
            i += 1;
        }
        loop {
            let dot = skip_blanks(i);
            if dot < chars.len() && chars[dot] == '.' {
                let next = skip_blanks(dot + 1);
                if next < chars.len() && ident_start(chars[next]) {
                    i = next + 1;
                    while i < chars.len() && ident(chars[i]) {
                        i += 1;
                    }
                    continue;
                }
            }
            if dot + 1 < chars.len() && chars[dot] == '-' && chars[dot + 1] == '>' {
                let next = skip_blanks(dot + 2);
                if next < chars.len() && ident_start(chars[next]) {
                    i = next + 1;
                    while i < chars.len() && ident(chars[i]) {
                        i += 1;
                    }
                    continue;
                }
            }
            if dot < chars.len() && chars[dot] == '[' {
                let mut depth = 0usize;
                let mut close = None;
                for (k, &c) in chars.iter().enumerate().skip(dot) {
                    match c {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(k);
                                break;
                            }
                        }
                        _ => (),
                    }
                }
                if let Some(close) = close {
                    i = close + 1;
                    continue;
                }
            }
            break;
        }
        let end = i;
        let trailing_blank = col == end
            && match chars.get(col) {
                Some(c) => c.is_whitespace(),
                None => true,
            };
        if (start..end).contains(&col) || trailing_blank {
            if let Some(name) = array_declaration_name(&chars, start, end) {
                return Some(name);
            }
            return Some(chars[start..end].iter().collect());
        }
    }
    None
}

/// 声明里数组名的维度属于声明而不是下标访问：
/// `struct lane_port g_ports[2]` 右键得到 `g_ports`，而表达式 `arr[0]`
/// 或 `channels[1].field` 仍保留下标。
fn array_declaration_name(chars: &[char], start: usize, end: usize) -> Option<String> {
    let is_ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut ident_end = start;
    while ident_end < end && is_ident(chars[ident_end]) {
        ident_end += 1;
    }
    if ident_end == start {
        return None;
    }
    // 标识符后只能跟空白和 `[...]` 维度（可多维），不能有 `.`/`->` 成员后缀。
    let mut k = ident_end;
    let mut saw_bracket = false;
    while k < end {
        if chars[k].is_whitespace() {
            k += 1;
            continue;
        }
        if chars[k] != '[' {
            return None;
        }
        let mut depth = 0usize;
        while k < end {
            match chars[k] {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        k += 1;
                        break;
                    }
                }
                _ => (),
            }
            k += 1;
        }
        if depth != 0 {
            return None;
        }
        saw_bracket = true;
    }
    if !saw_bracket || !looks_like_declaration_prefix(chars, start) {
        return None;
    }
    Some(chars[start..ident_end].iter().collect())
}

/// 标识符之前（到语句或参数分隔符为止）是否像 C 风格声明前缀，
/// 如 `struct lane_port`、`int`、`static const char *`。括号/逗号后的
/// `Type *name[N]` 若没有已知类型词则保持保守判断，不当作声明。
fn looks_like_declaration_prefix(chars: &[char], ident_start: usize) -> bool {
    let mut begin = ident_start;
    while begin > 0 {
        let c = chars[begin - 1];
        if matches!(c, ';' | '{' | '}' | '(' | ',' | '\n') {
            break;
        }
        begin -= 1;
    }
    let prefix: String = chars[begin..ident_start].iter().collect();
    let prefix = prefix.trim();
    if prefix.is_empty() {
        return false;
    }
    // `default:`、`label:`、`case X:` 等标签以冒号结尾，不是声明前缀。
    if prefix.ends_with(':') {
        return false;
    }
    if !prefix.chars().all(|c| {
        c.is_alphanumeric() || matches!(c, '_' | '$' | ':' | '*' | '&') || c.is_whitespace()
    }) {
        return false;
    }
    let keywords = [
        "return", "if", "while", "for", "switch", "case", "default", "sizeof", "typeof", "defined",
        "offsetof", "alignof", "goto", "else", "do", "break", "continue",
    ];
    let type_words = [
        "struct", "union", "enum", "const", "static", "volatile", "extern", "register", "auto",
        "signed", "unsigned", "long", "short", "int", "char", "void", "float", "double", "_Bool",
        "size_t", "ssize_t", "bool", "u8", "u16", "u32", "u64", "s8", "s16", "s32", "s64",
        "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t",
    ];
    let mut saw_word = false;
    let mut saw_type_word = false;
    for word in prefix.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'))) {
        if word.is_empty() {
            continue;
        }
        if word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return false;
        }
        if keywords.contains(&word) {
            return false;
        }
        if type_words.contains(&word) {
            saw_type_word = true;
        }
        saw_word = true;
    }
    // `a * b[0]` 与 `char *name[2]` 的纯文本形态相同：带 `*`/`&` 时要求
    // 前缀出现已知类型词，或处于语句/行开头（typedef 指针数组声明，如
    // `lane_port *g_ports[2];`）。`(`、`,` 后的表达式位置保守地不剥离，
    // 避免把 `if (x * b[0])`、`foo(x & b[0])` 误判成声明；参数中的 typedef
    // 指针数组仍需带 `struct`/`const` 等类型词才会剥离维度。行首的
    // `x * b[0];` 与 `lane_port *g_ports[2];` 纯文本无法区分，优先支持
    // typedef 指针数组声明。
    let statement_start = begin == 0 || matches!(chars[begin - 1], ';' | '{' | '}' | '\n');
    if (prefix.contains('*') || prefix.contains('&')) && !saw_type_word && !statement_start {
        return false;
    }
    saw_word
}
