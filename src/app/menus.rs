//! Right-click and dropdown menus: shortcut hints, ContextMenu methods, geometry, keys,
//! drawing, `dispatch_menu_action`, and the status-bar click menus.

use super::*;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Return the macOS-style keyboard shortcut hint to display on the right
/// side of a context-menu row, when one exists. Mirrors the bindings in
/// `handle_tree_key` / `handle_explorer_shortcut` so the menu is a
/// discovery surface for the same accelerators the keyboard accepts.
/// [`platform_shortcut_for`] spells it for the platform croft runs on.
/// Every action has an arm, with no catch-all, so a new menu row does not
/// compile until it says which shortcut it shows, or why it shows none.
pub(super) fn shortcut_for(action: &MenuAction) -> Option<&'static str> {
    match action {
        // Source Control's `⋯` actions (#871): the menu itself opens with
        // Cmd+K Shift+A (Git: Show Source Control Actions) and the arrows
        // reach every row; its look draws no hints.
        MenuAction::Scm(_) => None,
        // The Commit button's `▾` dropdown (#871): Cmd+K Shift+C (Git: Show
        // Commit Actions) opens it, and its look draws no hints either.
        MenuAction::Commit(_) => None,
        MenuAction::Create(CreateKind::File) => Some("⌘F"),
        MenuAction::Create(CreateKind::Folder) => Some("⌘⇧N"),
        MenuAction::Cut(_) => Some("⌘X"),
        MenuAction::Copy(_) => Some("⌘C"),
        MenuAction::Paste(_) => Some("⌘V"),
        MenuAction::ExplorerUndo => Some("⌘Z"),
        MenuAction::ExplorerRedo => Some("⌘⇧Z"),
        MenuAction::Rename(_) => Some("⌘R"),
        MenuAction::MakeRoot(_) => Some("⌘/"),
        MenuAction::AddWorkspaceFolder => None,
        MenuAction::RemoveWorkspaceFolder(_) => None,
        MenuAction::RevealInFinder(_) => Some("⌥⌘R"),
        MenuAction::CopyTabPath(_) => Some("⌥⌘C"),
        MenuAction::CopyTabRelativePath(_) => Some("⌥⇧⌘C"),
        MenuAction::CopyExplorerPaths {
            relative: false, ..
        } => Some("⌥⌘C"),
        MenuAction::CopyExplorerPaths { relative: true, .. } => Some("⌥⇧⌘C"),
        MenuAction::FindInFolder(_) => Some("⇧⌥F"),
        MenuAction::OpenToSide(_) => Some("⌃Enter"),
        MenuAction::OpenInTerminal(_) => None,
        MenuAction::RevealInExplorer(_) => Some("⌘K E"),
        MenuAction::Delete { .. } => Some("⌫"),
        MenuAction::CloseTab(_) => Some("⌘W"),
        MenuAction::CloseOtherTabs(_) => Some("⌘K ⇧X"),
        MenuAction::CloseAllTabs => Some("⌘K W"),
        MenuAction::CloseSavedTabs => Some("⌘K U"),
        MenuAction::KeepTabOpen(_) => Some("⌘K ⇧P"),
        MenuAction::ToggleTabPin(_) => Some("⌘K P"),
        MenuAction::SplitEditor => Some("⌘\\"),
        MenuAction::SplitEditorUp => Some("⌘K ⌘\\"),
        MenuAction::SplitInGroup => Some("⌘K ⇧⌘\\"),
        MenuAction::SplitEditorDown => Some("⌘K ⌥↓"),
        MenuAction::SplitEditorLeft => Some("⌘K ⌥←"),
        MenuAction::MoveEditorUp => Some("⌘K ⇧↑"),
        MenuAction::MoveEditorDown => Some("⌘K ⇧↓"),
        MenuAction::MoveEditorLeft => Some("⌘K ⇧←"),
        MenuAction::MoveEditorRight => Some("⌘K ⇧→"),
        MenuAction::FocusGroupLeft => Some("⌥⌘←"),
        MenuAction::FocusGroupRight => Some("⌥⌘→"),
        MenuAction::CopyIntoNewWindow(_) => Some("⌘K O"),
        MenuAction::MoveIntoNewWindow(_) => Some("⌘K ⇧O"),
        MenuAction::RenameSymbolAt { .. } => Some("F2"),
        MenuAction::ChangeAllOccurrencesAt { .. } => Some("⌘F2"),
        MenuAction::GoToDefinitionAt { .. } => Some("F12"),
        MenuAction::ShowDefinitionAt { .. } => Some("⌥D"),
        MenuAction::GoToReferencesAt { .. } => Some("⇧F12"),
        MenuAction::NavigateBack => Some("⌃-"),
        MenuAction::NavigateForward => Some("⌃⇧-"),
        MenuAction::QuickFixAt { .. } => Some("⌘."),
        MenuAction::GoToDeclarationAt { .. } => Some("⌃⇧F12"),
        MenuAction::GoToTypeDefinitionAt { .. } => Some("⌃F12"),
        MenuAction::GoToImplementationAt { .. } => Some("⌘F12"),
        MenuAction::ToggleBreakpointAt { .. } => Some("F9"),
        MenuAction::OpenAssembly { .. } => None,
        MenuAction::DebugCursorAt { jump: false, .. } => Some("⌃F10"),
        MenuAction::DebugCursorAt { jump: true, .. } => Some("⌃⇧F10"),
        MenuAction::EditBreakpointConditionAt { .. } => Some("⇧F9"),
        MenuAction::EditLogpointAt { .. } => Some("⇧⌥F9"),
        MenuAction::ToggleBookmarkAt { .. } => Some("⌃⌥⇧K"),
        MenuAction::NextBookmark => Some("⌃⌥."),
        MenuAction::PreviousBookmark => Some("⌃⌥,"),
        MenuAction::AskNavigatorAt { .. } => Some("⌘K Q"),
        MenuAction::AskNavigatorSelection { .. } => Some("⌘K Q"),
        MenuAction::AskNavigatorAboutCapture => Some("n"),
        MenuAction::CopyProblem { .. }
        | MenuAction::CopyProblemMessage(_)
        | MenuAction::FixProblemWithNavigator { .. } => None,
        MenuAction::SetDebugVariable { .. } => Some("F2"),
        MenuAction::CopyDebugValue { .. }
        | MenuAction::CopyDebugExpression(_)
        | MenuAction::AddDebugWatch(_)
        | MenuAction::EditDebugWatch(_)
        | MenuAction::RemoveDebugWatch(_)
        | MenuAction::CopyCallStack
        | MenuAction::DebugConsoleSelectAll
        | MenuAction::OutputSelectAll => None,
        MenuAction::DebugConsoleCopy | MenuAction::OutputCopy => Some("⌘C"),
        MenuAction::OpenSymbolTab { .. } => Some("⌘K ⇧V"),
        MenuAction::GoToOutlineSymbol { .. } => Some("Enter"),
        MenuAction::ShowCallsAt { incoming: true, .. } => Some("⌘K H"),
        MenuAction::ShowCallsAt {
            incoming: false, ..
        } => Some("⌘K ⇧H"),
        MenuAction::OpenThemePicker => Some("⌘K ⌘T"),
        MenuAction::ToggleSideBar => Some("⌘B"),
        MenuAction::ToggleSecondarySideBar => Some("⌥⌘B"),
        MenuAction::TogglePanel => Some("⌃J"),
        MenuAction::ToggleMinimap => Some("⌥⌘M"),
        MenuAction::ToggleZenMode => Some("⌘K Z"),
        MenuAction::CloseTabsToRight(_) => Some("⌘K →"),
        MenuAction::SelectForCompare(_) => Some("⌘K S"),
        MenuAction::CompareWithSelected { .. } => Some("⌘K C"),
        MenuAction::RenameTerminal(_) => Some("⌘K R"),
        MenuAction::ClearTerminal(_) => Some("⌘K K"),
        MenuAction::ToggleMaximizeTerminal(_) => Some("⌘K M"),
        // No hint. The label alternates "Collapse Terminal" / "Expand
        // Terminal", but `Cmd+K [` only ever COLLAPSES: it acts on
        // `active_terminal`, which the focus invariant guarantees is never a
        // folded pane, so the expand branch is unreachable from the chord. Its
        // sibling `ToggleMaximizeTerminal` can carry `⌘K M` honestly because
        // that chord really does toggle both ways. Advertising a shortcut
        // beside a label it cannot perform is worse than showing none.
        MenuAction::ToggleCollapseTerminal(_) => None,
        MenuAction::TerminalCopySelection => Some("⌘C"),
        MenuAction::TerminalPaste => Some("⌘V"),
        MenuAction::EditorCut => Some("⌘X"),
        MenuAction::EditorCopy => Some("⌘C"),
        MenuAction::EditorPaste => Some("⌘V"),
        // The Find in Files row shows the Ctrl+Alt+F / Cmd+Opt+F chord on
        // its right edge (user request), spelled by shortcut_for for the
        // platform: Cmd+Opt+F on macOS, Ctrl+Alt+F elsewhere.
        MenuAction::SearchSelection => Some("⌥⌘F"),
        MenuAction::SearchWordAt { .. } => Some("⌥⌘F"),
        MenuAction::ShowCommandPalette => Some("⌘⇧P"),
        MenuAction::ShowShortcuts => Some("F1"),
        MenuAction::CheckForUpdates => None,
        MenuAction::TerminalQuickSelect => Some("⌃⇧Space"),
        MenuAction::TerminalCopyMode => Some("⌃⇧Y"),
        MenuAction::TerminalCommandHistory => Some("⌃⇧H"),
        MenuAction::OpenScrollbackInEditor => Some("⌘K D"),
        MenuAction::ToggleBroadcastInput => Some("⌘K I"),
        MenuAction::ToggleBroadcastExclusion => Some("⌘K ⇧I"),
        MenuAction::UndoCloseTerminal => Some("⌘K ⇧T"),
        MenuAction::SplitTerminal => Some("⌘T"),
        MenuAction::KillTerminal(_) => Some("⌘W"),
        MenuAction::CopyCommandOutput(..) => Some("⌘K ⇧C"),
        MenuAction::SelectCommandOutput(..) => Some("⌘K ⇧S"),
        MenuAction::RerunCommand(..) => Some("⌘K ⇧R"),
        // The status bar's indentation menu (#2643): the chords the palette's
        // Convert Indentation to Spaces / Tabs carry.
        MenuAction::ConvertIndentation(true) => Some("⌥⇧⌘S"),
        MenuAction::ConvertIndentation(false) => Some("⌥⇧⌘T"),
        // A user-menu row runs a command whose own chord is looked up
        // through `menu_action_command`, not named here.
        MenuAction::RunCommand(_) => None,
        // Each row below runs on the value it was picked with (a viewer, a
        // breadcrumb entry, a resolved location, a theme, a code lens, a
        // shell profile, a commit, an Explorer view, a minimap edge, or a
        // status-bar picker's language, line ending, encoding or indent
        // style), so no chord can stand for it.
        MenuAction::OpenInViewer(..)
        | MenuAction::OpenCrumbFile(_)
        | MenuAction::BrowseCrumbFolder { .. }
        | MenuAction::GoToLocation { .. }
        | MenuAction::RunCodeLens(_)
        | MenuAction::NewTerminalWithProfile(_)
        | MenuAction::CommitAction { .. }
        | MenuAction::ShowOnlyGraphBranch { .. }
        | MenuAction::ToggleExplorerView(_)
        | MenuAction::SetMinimapSide(_)
        | MenuAction::SetLineEnding(_)
        | MenuAction::SetEncoding(_)
        | MenuAction::SaveWithEncoding(_)
        | MenuAction::SetIndentStyle(_) => None,
        // Copy Permalink and Open on Remote (#1610): their palette commands
        // carry no chord either.
        MenuAction::CopyPermalink | MenuAction::OpenOnRemote => None,
        // File menu: its dialog and recent rows carry no chord; Exit
        // advertises the Ctrl+Q chord it matches (platform_shortcut_for
        // spells it).
        MenuAction::OpenFileDialog | MenuAction::OpenFolderDialog => None,
        MenuAction::OpenRecent(_) | MenuAction::ClearRecent => None,
        MenuAction::Quit => Some("⌃Q"),
        // The Customize Layout popup's rows whose palette commands carry no
        // chord. (Its side bar, panel, minimap and Zen rows have their arms
        // above.)
        MenuAction::OpenCustomizeLayout
        | MenuAction::ToggleActivityBar
        | MenuAction::ToggleAutoHideSideBar
        | MenuAction::ToggleStatusBar
        | MenuAction::SetSideBarPosition(_)
        | MenuAction::SetPanelAlignment(_)
        | MenuAction::SetQuickInputPosition(_)
        | MenuAction::ToggleCenteredLayout => None,
    }
}

/// The command a menu row runs, when it is one (#1562), so the row can show
/// the chord a user bound to that command.
pub(super) fn menu_action_command(
    action: &MenuAction,
) -> Option<crate::widgets::command_palette::Command> {
    use crate::widgets::command_palette::Command as Cmd;
    Some(match action {
        MenuAction::ClearTerminal(_) => Cmd::TerminalClear,
        MenuAction::ExplorerUndo => Cmd::ExplorerUndo,
        MenuAction::ExplorerRedo => Cmd::ExplorerRedo,
        MenuAction::RenameTerminal(_) => Cmd::TerminalRename,
        MenuAction::TerminalQuickSelect => Cmd::TerminalQuickSelect,
        MenuAction::TerminalCopyMode => Cmd::TerminalCopyMode,
        MenuAction::TerminalCommandHistory => Cmd::TerminalCommandHistory,
        MenuAction::OpenScrollbackInEditor => Cmd::TerminalOpenScrollback,
        MenuAction::CloseOtherTabs(_) => Cmd::CloseOtherEditors,
        // The tab menu's Split & Move rows (#871): their palette commands
        // act on the active tab, as the rows act on theirs.
        MenuAction::SplitEditorUp => Cmd::SplitEditorUp,
        MenuAction::SplitEditorDown => Cmd::SplitEditorDown,
        MenuAction::SplitEditorLeft => Cmd::SplitEditorLeft,
        MenuAction::SplitInGroup => Cmd::SplitEditorInGroup,
        MenuAction::MoveEditorUp => Cmd::MoveEditorToAboveGroup,
        MenuAction::MoveEditorDown => Cmd::MoveEditorToBelowGroup,
        MenuAction::MoveEditorLeft => Cmd::MoveEditorToLeftGroup,
        MenuAction::MoveEditorRight => Cmd::MoveEditorToRightGroup,
        MenuAction::MoveIntoNewWindow(_) => Cmd::MoveEditorToNewWindow,
        MenuAction::CopyIntoNewWindow(_) => Cmd::CopyEditorToNewWindow,
        MenuAction::RevealInExplorer(_) => Cmd::RevealActiveFileInExplorer,
        // Show Definition opens the same hover popup as Show or Focus Hover,
        // so a user's rebound chord for that command shows on the row.
        MenuAction::ShowDefinitionAt { .. } => Cmd::ShowHover,
        MenuAction::RunCommand(cmd) => *cmd,
        MenuAction::EditorCopy => Cmd::EditorCopy,
        MenuAction::EditorCut => Cmd::EditorCut,
        MenuAction::EditorPaste => Cmd::EditorPaste,
        _ => return None,
    })
}

/// [`shortcut_for`] as a Mac (`macos`) or anything else spells it (#885):
/// the glyphs on a Mac, elsewhere `Ctrl`, `Alt` and `Super` as
/// [`glyph_hint_for_platform`](crate::widgets::command_palette::glyph_hint_for_platform)
/// writes them. Off macOS the terminal pane gives `Ctrl+C`, `Ctrl+V` and
/// `Ctrl+W` to the shell, so its Copy, Paste and Kill rows name the
/// `Ctrl+Shift` chords it takes instead (docs/LINUX.md).
pub(super) fn platform_shortcut_for(
    action: &MenuAction,
    macos: bool,
) -> Option<std::borrow::Cow<'static, str>> {
    let glyphs = shortcut_for(action)?;
    let in_the_terminal = match action {
        MenuAction::TerminalCopySelection => Some("Ctrl+Shift+C"),
        MenuAction::TerminalPaste => Some("Ctrl+Shift+V"),
        MenuAction::KillTerminal(_) => Some("Ctrl+Shift+W"),
        _ => None,
    };
    match in_the_terminal {
        Some(chord) if !macos => Some(std::borrow::Cow::Borrowed(chord)),
        _ => Some(crate::widgets::command_palette::glyph_hint_for_platform(
            glyphs, macos,
        )),
    }
}

/// The hint on a menu row's right: the user's own chord for the command the
/// row runs, else the built-in one as this platform spells it.
pub(super) fn menu_hint(action: &MenuAction, keymap: &crate::keymap::Keymap) -> Option<String> {
    menu_action_command(action)
        .and_then(|cmd| keymap.chord_for(cmd))
        .or_else(|| {
            if let MenuAction::RunCommand(cmd) = action {
                let hint = cmd.keybinding_hint();
                return (!hint.is_empty())
                    .then(|| crate::widgets::command_palette::platform_hint(hint).into_owned());
            }
            platform_shortcut_for(action, cfg!(target_os = "macos")).map(|s| s.into_owned())
        })
}

/// The chord that opens a right-click menu from the keyboard (`Alt+M`),
/// spelled the way the running platform's menus spell it: macOS keeps its
/// Option glyph, elsewhere it reads `Alt+M` like the other menu hints.
pub(super) fn context_menu_shortcut_hint(macos: bool) -> std::borrow::Cow<'static, str> {
    crate::widgets::command_palette::glyph_hint_for_platform("⌥M", macos)
}

/// One row of a context menu: a clickable action, a parent that opens a nested
/// submenu, or a divider. Most menus are a flat list of `Item`s; the editor tab
/// menu uses a `Submenu` ("Split & Move") whose children include `Separator`s.
#[derive(Clone, Debug)]
pub(super) enum MenuEntry {
    Item {
        label: String,
        action: MenuAction,
    },
    Submenu {
        label: String,
        items: Vec<MenuEntry>,
    },
    Separator,
    /// A dimmed, non-selectable section label (e.g. "Side Bar Position" in the
    /// Customize Layout popup). The cursor skips it like a `Separator`.
    Header(String),
}

impl MenuEntry {
    pub(super) fn item(label: impl Into<String>, action: MenuAction) -> Self {
        Self::Item {
            label: label.into(),
            action,
        }
    }

    pub(super) fn header(label: impl Into<String>) -> Self {
        Self::Header(label.into())
    }

    /// The action a click on this entry dispatches, if it is a plain item.
    pub(super) fn action(&self) -> Option<&MenuAction> {
        match self {
            Self::Item { action, .. } => Some(action),
            _ => None,
        }
    }

    /// True for a row the cursor may land on (items and submenu parents, not
    /// dividers or section headers).
    pub(super) fn is_selectable(&self) -> bool {
        !matches!(self, Self::Separator | Self::Header(_))
    }
}

impl From<(String, MenuAction)> for MenuEntry {
    fn from((label, action): (String, MenuAction)) -> Self {
        Self::Item { label, action }
    }
}

/// 菜单项文本区的最大宽度（单元格）：超过时折成多行，带一串分支名或长
/// 路径的菜单项不再把菜单撑满整个终端；终端更窄时还会按可用宽度收敛。
const MENU_LABEL_MAX_WIDTH: usize = 48;

/// 菜单右侧提示（快捷键或 `▸`）的显示宽度，不含与标签之间的间隔。
fn menu_trail_width(trail: &str, keycaps: bool) -> usize {
    let chips = if keycaps {
        trail
            .split(' ')
            .map(|chord| crate::widgets::surface::chord_keys(chord).len())
            .sum::<usize>()
    } else {
        0
    };
    trail.chars().count() + 2 * chips
}

/// 按显示宽度把菜单标签折成多行：优先在空格处断行，单个词比整行还宽时
/// 按字符宽度硬切。返回的行至少一行（空标签是一行空串）。
fn wrap_menu_label(label: &str, max_width: usize) -> Vec<String> {
    wrap_menu_label_with_first(label, max_width, max_width)
}

/// 同 [`wrap_menu_label`]，但首行额外给右侧提示留出宽度：首行按
/// `first_width` 折行，后续行按完整的 `rest_width` 折行，避免提示把每个
/// 续行都压窄后把长路径/分支名从中间硬切开。
fn wrap_menu_label_with_first(label: &str, first_width: usize, rest_width: usize) -> Vec<String> {
    let first_width = first_width.max(1);
    let rest_width = rest_width.max(1);
    let mut max_width = first_width;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut line_width = 0usize;
    for word in label.split_whitespace() {
        let word_width = UnicodeWidthStr::width(word);
        if line_width > 0 {
            if line_width + 1 + word_width <= max_width {
                line.push(' ');
                line.push_str(word);
                line_width += 1 + word_width;
                continue;
            }
            lines.push(std::mem::take(&mut line));
            line_width = 0;
            max_width = rest_width;
        }
        if word_width <= max_width {
            line.push_str(word);
            line_width = word_width;
            continue;
        }
        // 单个词比整行还宽：按字符宽度硬切。
        for ch in word.chars() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            if line_width > 0 && line_width + w > max_width {
                lines.push(std::mem::take(&mut line));
                line_width = 0;
                max_width = rest_width;
            }
            line.push(ch);
            line_width += w;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// 一个菜单层级的视觉行映射：折行后每个条目占至少一行。
#[derive(Clone, Debug, Default)]
pub(super) struct MenuRows {
    starts: Vec<usize>,
    heights: Vec<usize>,
    total: usize,
}

impl MenuRows {
    /// 每个条目只占一行的映射（SCM 自有菜单等不折行的菜单沿用单行滚动）。
    pub(super) fn single_line(count: usize) -> Self {
        Self::from_heights(vec![1; count])
    }

    fn from_heights(heights: Vec<usize>) -> Self {
        let heights: Vec<usize> = heights.into_iter().map(|h| h.max(1)).collect();
        let mut starts = Vec::with_capacity(heights.len());
        let mut total = 0;
        for &height in &heights {
            starts.push(total);
            total += height;
        }
        Self {
            starts,
            heights,
            total,
        }
    }

    pub(super) fn total(&self) -> usize {
        self.total
    }

    /// 条目 `index` 的起始视觉行（0 基）。
    pub(super) fn start(&self, index: usize) -> usize {
        self.starts.get(index).copied().unwrap_or(self.total)
    }

    /// 条目 `index` 占用的视觉行数（至少 1）。
    pub(super) fn height(&self, index: usize) -> usize {
        self.heights.get(index).copied().unwrap_or(1)
    }

    /// 条目 `index` 结束后的第一个视觉行。
    pub(super) fn end(&self, index: usize) -> usize {
        self.start(index) + self.height(index)
    }

    /// 视觉行 `line`（0 基）上显示的是哪个条目。
    pub(super) fn entry_at(&self, line: usize) -> Option<usize> {
        if line >= self.total {
            return None;
        }
        self.starts.iter().rposition(|&start| start <= line)
    }
}

/// 一个菜单层级折行后的绘制布局。
#[derive(Clone, Debug, Default)]
pub(super) struct MenuLayout {
    /// 每个条目的文本行（分隔符为空）。
    lines: Vec<Vec<String>>,
    /// 每个条目首行右侧的提示（快捷键或 `▸`）。
    trails: Vec<Option<String>>,
    /// 各条目的视觉行位置。
    pub(super) rows: MenuRows,
    /// 折行后的最宽内容宽度（含提示与 2 格间隔，不含边框与左右留白）。
    pub(super) widest: usize,
}

/// 按最大内容宽度给菜单层级折行：普通项和子菜单项超过上限时折成多行，
/// 右侧提示留在首行并占用自己的宽度。
fn menu_layout(
    entries: &[MenuEntry],
    keymap: &crate::keymap::Keymap,
    keycaps: bool,
    max_width: usize,
) -> MenuLayout {
    let max_width = max_width.max(1);
    let mut lines = Vec::with_capacity(entries.len());
    let mut trails = Vec::with_capacity(entries.len());
    let mut heights = Vec::with_capacity(entries.len());
    let mut widest = 0usize;
    for entry in entries {
        let (text, trail) = match entry {
            MenuEntry::Separator => (Vec::new(), None),
            MenuEntry::Header(label) => (wrap_menu_label(label, max_width), None),
            MenuEntry::Item { label, action } => {
                let hint = menu_hint(action, keymap);
                let hint_width = hint
                    .as_deref()
                    .map(|hint| menu_trail_width(hint, keycaps))
                    .unwrap_or(0);
                let gap = if hint.is_some() { 2 } else { 0 };
                let label_width = max_width.saturating_sub(hint_width + gap).max(1);
                (
                    wrap_menu_label_with_first(label, label_width, max_width),
                    hint,
                )
            }
            MenuEntry::Submenu { label, .. } => (
                wrap_menu_label_with_first(
                    label,
                    max_width.saturating_sub(2).max(1),
                    max_width,
                ),
                Some(String::from("\u{25b8}")),
            ),
        };
        let mut widest_here = 0usize;
        for (i, line) in text.iter().enumerate() {
            let mut width = UnicodeWidthStr::width(line.as_str());
            if i == 0 {
                match entry {
                    MenuEntry::Item { .. } => {
                        if let Some(trail) = &trail {
                            width += 2 + menu_trail_width(trail, keycaps);
                        }
                    }
                    MenuEntry::Submenu { .. } => width += 2,
                    MenuEntry::Header(_) | MenuEntry::Separator => {}
                }
            }
            widest_here = widest_here.max(width);
        }
        widest = widest.max(widest_here);
        heights.push(text.len().max(1));
        lines.push(text);
        trails.push(trail);
    }
    MenuLayout {
        lines,
        trails,
        rows: MenuRows::from_heights(heights),
        widest,
    }
}

impl ContextMenu {
    /// A flat menu from `(label, action)` tuples (the common case).
    pub(super) fn flat(
        origin: (u16, u16),
        items: Vec<(String, MenuAction)>,
        target_dir: PathBuf,
    ) -> Self {
        Self {
            origin,
            items: items.into_iter().map(MenuEntry::from).collect(),
            selected: 0,
            open_submenu: None,
            submenu_selected: 0,
            target_dir,
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::Panel,
            keyed: true,
            context_shortcut: false,
        }
    }

    /// Translate every label through the UI catalog (#621). Idempotent: a
    /// translated label is not itself a key.
    pub(super) fn localize(&mut self) {
        // Source Control's menus draw their own English labels, as they
        // always have; their rows stay as drawn.
        if self.look != MenuLook::Panel {
            return;
        }
        fn walk(items: &mut [MenuEntry]) {
            for e in items {
                match e {
                    MenuEntry::Item { label, .. } | MenuEntry::Header(label) => {
                        if let std::borrow::Cow::Owned(t) = crate::i18n::tr(label) {
                            *label = t;
                        }
                    }
                    MenuEntry::Submenu { label, items } => {
                        if let std::borrow::Cow::Owned(t) = crate::i18n::tr(label) {
                            *label = t;
                        }
                        walk(items);
                    }
                    MenuEntry::Separator => {}
                }
            }
        }
        if crate::i18n::active() {
            walk(&mut self.items);
        }
    }

    /// Move the cursor one selectable row up/down within the active level and
    /// report whether it actually moved. Unlike [`move_cursor`](Self::move_cursor)
    /// the caller learns the difference between a real step and hitting an end
    /// (or a run of non-selectable rows), so a wheel notch that cannot move
    /// the highlight can pan the view instead of dragging it.
    pub(super) fn step_cursor(&mut self, down: bool) -> bool {
        let n = self.level_entries().len();
        let mut i = self.level_selected();
        while let Some(next) = if down {
            (i + 1 < n).then_some(i + 1)
        } else {
            i.checked_sub(1)
        } {
            i = next;
            if self.level_entries()[i].is_selectable() {
                self.set_level_selected(i);
                return true;
            }
        }
        false
    }

    /// The rows the open submenu's panel can paint, given its height.
    pub(super) fn submenu_visible(&self, height: u16) -> usize {
        height.saturating_sub(2) as usize
    }

    /// Scroll the open submenu's panel by `notches` rows (positive = down),
    /// clamped so its last page is not scrolled past. The submenu paints from
    /// its own top offset, so it pans independently of the parent panel.
    pub(super) fn scroll_submenu(&mut self, notches: i32, visible: usize, rows: &MenuRows) -> bool {
        let Some(parent) = self.open_submenu else {
            return false;
        };
        if !matches!(self.items.get(parent), Some(MenuEntry::Submenu { .. })) {
            return false;
        }
        let max = rows.total().saturating_sub(visible.max(1));
        let cur = self.submenu_scroll.get().min(max);
        let next = if notches >= 0 {
            cur.saturating_add(notches.unsigned_abs() as usize)
        } else {
            cur.saturating_sub(notches.unsigned_abs() as usize)
        }
        .min(max);
        if next == cur {
            return false;
        }
        self.submenu_scroll.set(next);
        true
    }

    /// 让子菜单的滚动偏移保持在范围内，并保证高亮子项完整可见；`rows`
    /// 是子菜单折行后的视觉行映射（多行选择项占多行）。
    pub(super) fn submenu_scroll_for(&self, visible: usize, rows: &MenuRows) -> usize {
        let mut top = self.submenu_scroll.get();
        if visible > 0 {
            let sel_start = rows.start(self.submenu_selected);
            let sel_end = rows.end(self.submenu_selected);
            if sel_start < top {
                top = sel_start;
            } else if sel_end > top + visible {
                top = sel_end.saturating_sub(visible).min(sel_start);
            }
            top = top.min(rows.total().saturating_sub(visible));
        }
        self.submenu_scroll.set(top);
        top
    }

    /// Scroll the active level with the wheel.
    ///
    /// The wheel walks the highlight through the level exactly like Up/Down
    /// do, so the selection always stays visible and Enter still fires what
    /// the user sees. When the highlight cannot step any further (both ends,
    /// or nothing selectable below), the view offset itself moves — so a
    /// clipped panel still pans instead of swallowing the notch. visible is
    /// the row count the caller can paint at the active level.
    pub(super) fn wheel_active(&mut self, notches: i32, visible: usize, rows: &MenuRows) {
        if notches == 0 {
            return;
        }
        let down = notches > 0;
        let steps = notches.unsigned_abs() as usize;
        for _ in 0..steps {
            if self.step_cursor(down) {
                continue;
            }
            if self.open_submenu.is_some() {
                self.scroll_submenu(if down { 1 } else { -1 }, visible, rows);
            } else {
                let max = rows.total().saturating_sub(visible.max(1));
                let cur = self.scroll.get().min(max);
                let next = if down {
                    cur.saturating_add(1)
                } else {
                    cur.saturating_sub(1)
                }
                .min(max);
                self.scroll.set(next);
            }
        }
    }

    /// Page the active level by pages screens (positive = down), one
    /// PgDn/PgUp. The highlight jumps a whole visible page at a time — as in
    /// VS Code's menus — skipping non-selectable rows, and the panel offset
    /// follows it via scroll_for / submenu_scroll_for. A page of a level
    /// that fits entirely just puts the cursor on the first / last entry.
    pub(super) fn page_active(&mut self, pages: i32, visible: usize, rows: &MenuRows) {
        if pages == 0 {
            return;
        }
        let down = pages > 0;
        let entries = self.level_entries();
        let n = entries.len();
        if n == 0 {
            return;
        }
        // A page is at least one row even in a one-row-tall panel.
        let step = visible.max(1);
        let cur = self.level_selected().min(n - 1);
        // Walk step selectable rows in the requested direction; if the
        // level runs out first, land on its last / first selectable row.
        let mut idx = cur;
        let mut moved = 0;
        let mut scan = cur;
        while moved < step {
            let next = if down {
                if scan + 1 >= n {
                    break;
                }
                scan + 1
            } else {
                match scan.checked_sub(1) {
                    Some(v) => v,
                    None => break,
                }
            };
            scan = next;
            if entries[next].is_selectable() {
                idx = next;
                moved += 1;
            }
        }
        if moved == 0 {
            return;
        }
        self.set_level_selected(idx);
        // Keep the view offset in step with the highlight so the panel pages
        // with it rather than leaving the cursor off screen.
        if self.open_submenu.is_some() {
            self.submenu_scroll_for(visible, rows);
        } else {
            self.scroll_for(visible, rows);
        }
    }

    /// 从当前视口顶部往后/前翻一页（Ctrl+F / Ctrl+B）：把高亮移到
    /// `scroll ± visible` 之后的首个可选项，并让该项（以及紧邻上方的
    /// 分组标题）落在面板顶部。按视觉行计算，多行菜单项也能正确翻页。
    pub(super) fn page_viewport(&mut self, down: bool, visible: usize, rows: &MenuRows) -> bool {
        let entries = self.level_entries();
        let total = rows.total();
        if total == 0 {
            return false;
        }
        let step = visible.max(1);
        let current_top = if self.open_submenu.is_some() {
            self.submenu_scroll.get()
        } else {
            self.scroll.get()
        };
        let max_top = total.saturating_sub(step);
        let target = if down {
            if current_top >= max_top {
                return false;
            }
            (current_top + step).min(max_top)
        } else {
            if current_top == 0 {
                return false;
            }
            current_top.saturating_sub(step)
        };

        // 从目标视觉行起找首个可选项，连同它紧邻上方的分组标题作为
        // 新窗口顶部。
        let page_at = |from: usize| -> Option<(usize, usize)> {
            for (i, entry) in entries.iter().enumerate() {
                if rows.end(i) <= from || !entry.is_selectable() {
                    continue;
                }
                let top = if i > 0 && matches!(entries[i - 1], MenuEntry::Header(_)) {
                    rows.start(i - 1)
                } else {
                    rows.start(i)
                };
                return Some((top, i));
            }
            None
        };
        let Some((mut top, mut idx)) = page_at(target) else {
            return false;
        };
        // 到达最后一页时，若保留上方的分组标题会让窗口停在原处或无法
        // 继续向后翻，就改为从目标行所在的条目直接开始（与原先按条目
        // 分页的处理一致），保证最后一页可达。
        if down && (top <= current_top || (target == max_top && top < target)) {
            let Some(entry_idx) = entries.iter().enumerate().find_map(|(i, entry)| {
                (rows.end(i) > target && entry.is_selectable()).then_some(i)
            }) else {
                return false;
            };
            let entry_top = rows.start(entry_idx);
            if entry_top <= current_top {
                return false;
            }
            top = entry_top.min(max_top);
            idx = entry_idx;
        }
        self.set_level_selected(idx);
        if self.open_submenu.is_some() {
            self.submenu_scroll.set(top);
        } else {
            self.scroll.set(top);
        }
        true
    }

    /// Jump the active level's highlight to its first / last selectable row
    /// (Home / End), skipping headers and dividers. The panel offset follows
    /// through scroll_for / submenu_scroll_for.
    pub(super) fn jump_active(&mut self, to_end: bool, visible: usize, rows: &MenuRows) {
        let n = self.level_entries().len();
        if n == 0 {
            return;
        }
        let found = if to_end {
            (0..n)
                .rev()
                .find(|&i| self.level_entries()[i].is_selectable())
        } else {
            (0..n).find(|&i| self.level_entries()[i].is_selectable())
        };
        let Some(idx) = found else {
            return;
        };
        self.set_level_selected(idx);
        if self.open_submenu.is_some() {
            self.submenu_scroll_for(visible, rows);
        } else {
            self.scroll_for(visible, rows);
        }
    }

    /// 顶层菜单面板显示的起始视觉行：尽量保留原偏移，只移动到让当前
    /// 选中条目完整可见；多行菜单项会按 `rows` 的高度占多行。
    pub(super) fn scroll_for(&self, visible: usize, rows: &MenuRows) -> usize {
        let mut top = self.scroll.get();
        if visible > 0 {
            let sel_start = rows.start(self.selected);
            let sel_end = rows.end(self.selected);
            if sel_start < top {
                top = sel_start;
            } else if sel_end > top + visible {
                top = sel_end.saturating_sub(visible).min(sel_start);
            }
            top = top.min(rows.total().saturating_sub(visible));
        }
        self.scroll.set(top);
        top
    }

    /// The entries at the active level: the open submenu's children, or the
    /// top-level items.
    pub(super) fn level_entries(&self) -> &[MenuEntry] {
        match self.open_submenu {
            Some(i) => match &self.items[i] {
                MenuEntry::Submenu { items, .. } => items,
                _ => &self.items,
            },
            None => &self.items,
        }
    }

    pub(super) fn level_selected(&self) -> usize {
        if self.open_submenu.is_some() {
            self.submenu_selected
        } else {
            self.selected
        }
    }

    pub(super) fn set_level_selected(&mut self, idx: usize) {
        if self.open_submenu.is_some() {
            self.submenu_selected = idx;
        } else {
            self.selected = idx;
        }
    }

    /// Move the cursor up/down within the active level, skipping dividers and
    /// stopping at the ends.
    pub(super) fn move_cursor(&mut self, down: bool) {
        let entries = self.level_entries();
        let n = entries.len();
        let mut i = self.level_selected();
        loop {
            i = if down {
                if i + 1 >= n {
                    return;
                }
                i + 1
            } else {
                if i == 0 {
                    return;
                }
                i - 1
            };
            if entries[i].is_selectable() {
                self.set_level_selected(i);
                return;
            }
        }
    }

    /// Move the cursor up/down within the active level, skipping dividers and
    /// headers and wrapping from the last selectable row back to the first
    /// (or from the first back to the last).
    pub(super) fn move_cursor_wrapped(&mut self, down: bool) {
        let entries = self.level_entries();
        let n = entries.len();
        if n == 0 {
            return;
        }
        let mut i = self.level_selected().min(n - 1);
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if entries[i].is_selectable() {
                self.set_level_selected(i);
                return;
            }
        }
    }

    /// The entry currently under the cursor at the active level.
    pub(super) fn cursor_entry(&self) -> Option<&MenuEntry> {
        self.level_entries().get(self.level_selected())
    }

    /// The action a cursor-on-item Enter/click dispatches (None on a submenu
    /// parent or divider).
    pub(super) fn cursor_action(&self) -> Option<MenuAction> {
        match self.cursor_entry() {
            Some(MenuEntry::Item { action, .. }) => Some(action.clone()),
            _ => None,
        }
    }

    /// If the top-level cursor is on a submenu parent (and none is open yet),
    /// open it, selecting its first selectable child. Returns true when opened.
    pub(super) fn open_cursor_submenu(&mut self) -> bool {
        if self.open_submenu.is_some() {
            return false;
        }
        if let Some(MenuEntry::Submenu { items, .. }) = self.items.get(self.selected) {
            self.submenu_selected = items.iter().position(MenuEntry::is_selectable).unwrap_or(0);
            self.open_submenu = Some(self.selected);
            return true;
        }
        false
    }

    /// Close any open submenu, returning to the top level. Returns true when a
    /// submenu was actually open.
    pub(super) fn close_submenu(&mut self) -> bool {
        if self.open_submenu.take().is_some() {
            self.submenu_selected = 0;
            return true;
        }
        false
    }
}

impl App {
    /// 当前上下文菜单内容区允许的最大文本宽度：终端更窄时随可用宽度收敛。
    fn menu_content_max_width(&self) -> usize {
        let available = (self.last_frame_area.width as usize)
            .saturating_sub(4)
            .max(1);
        available.min(MENU_LABEL_MAX_WIDTH)
    }

    /// 按当前按键提示与主题给一个菜单层级排出折行布局。
    fn menu_layout_of(&self, entries: &[MenuEntry]) -> MenuLayout {
        menu_layout(
            entries,
            &self.keymap,
            self.theme.surfaces().is_some(),
            self.menu_content_max_width(),
        )
    }

    /// 当前活动菜单层级（子菜单打开时是子菜单，否则顶层）的视觉行映射，
    /// 供滚轮翻页等按键使用。
    pub(super) fn active_menu_rows(&self) -> MenuRows {
        let Some(menu) = self.context_menu.as_ref() else {
            return MenuRows::default();
        };
        let entries = if let Some(parent) = menu.open_submenu {
            match menu.items.get(parent) {
                Some(MenuEntry::Submenu { items, .. }) => items.as_slice(),
                _ => menu.items.as_slice(),
            }
        } else {
            menu.items.as_slice()
        };
        if menu.look == MenuLook::Panel {
            self.menu_layout_of(entries).rows
        } else {
            MenuRows::single_line(entries.len())
        }
    }

    pub(super) fn render_context_menu(&self, frame: &mut ratatui::Frame) {
        let Some(menu) = &self.context_menu else {
            return;
        };
        if menu.look != MenuLook::Panel {
            self.render_scm_menu(frame);
            return;
        }
        // `menu_rect` already clamps against `last_frame_area`, so the
        // rect we draw here is the same rect `menu_item_at` hit-tests
        // against. Keeping the two in lock-step is what prevents the
        // off-by-N row dispatch when the menu has to shift up to fit.
        let Some(clipped) = self.menu_rect() else {
            return;
        };
        let grad = self.popup_gradient();
        // The top-level panel; the open submenu's parent row stays highlighted.
        let layout = self.menu_layout_of(&menu.items);
        let top = menu.scroll_for(clipped.height.saturating_sub(2) as usize, &layout.rows);
        let tones = crate::theme::tones(self.theme);
        if let Some(t) = tones {
            // The keyboard is in the submenu while one is open, so its
            // parent row keeps an unfocused band without the accent bar.
            let focused = menu.open_submenu.is_none();
            self.render_menu_card(
                frame,
                clipped,
                &menu.items,
                &layout,
                menu.selected,
                top,
                focused,
                t,
            );
        } else {
            self.render_menu_panel(
                frame,
                clipped,
                &menu.items,
                &layout,
                menu.selected,
                top,
                grad,
            );
        }
        // A right-click menu names the chord that reopens it on its bottom
        // edge, right-aligned like the rows' shortcut hints.
        if menu.context_shortcut {
            self.render_context_menu_shortcut(frame, clipped, tones);
        }
        // A breadcrumb picker shows what has been typed on its top border.
        if menu.crumb.is_some() && !self.crumb_filter.0.is_empty() {
            let text = if menu.items.is_empty() {
                format!(" No match: {} ", self.crumb_filter.0)
            } else {
                format!(" Filter: {} ", self.crumb_filter.0)
            };
            let room = clipped.width.saturating_sub(4) as usize;
            let shown: String = text.chars().take(room).collect();
            let style = match tones {
                Some(t) => Style::default().fg(t.text()).bg(t.raised()),
                None => Style::default()
                    .fg(self.theme.ui(Color::White))
                    .bg(self.theme.ui(Color::Rgb(0x1e, 0x1e, 0x1e)))
                    .add_modifier(Modifier::BOLD),
            };
            frame
                .buffer_mut()
                .set_string(clipped.x + 2, clipped.y, shown, style);
        }
        // Float the open submenu's panel beside its parent.
        if let Some(sub_rect) = self.submenu_rect()
            && let Some(MenuEntry::Submenu { items, .. }) =
                menu.open_submenu.and_then(|p| menu.items.get(p))
        {
            let sub_layout = self.menu_layout_of(items);
            let sub_top =
                menu.submenu_scroll_for(menu.submenu_visible(sub_rect.height), &sub_layout.rows);
            if let Some(t) = tones {
                let sel = menu.submenu_selected;
                self.render_menu_card(frame, sub_rect, items, &sub_layout, sel, sub_top, true, t);
            } else {
                self.render_menu_panel(
                    frame,
                    sub_rect,
                    items,
                    &sub_layout,
                    menu.submenu_selected,
                    sub_top,
                    grad,
                );
            }
        }
    }

    /// Paint `Alt+M` on a right-click menu's bottom edge: keycaps on a
    /// `surfaces` card, plain muted text on the boxed menu's border. It sits
    /// in the border row, so the menu's geometry and hit-testing stay as is.
    fn render_context_menu_shortcut(
        &self,
        frame: &mut ratatui::Frame,
        rect: Rect,
        tones: Option<crate::theme::Tones>,
    ) {
        if rect.height < 2 || rect.width < 3 {
            return;
        }
        let hint = context_menu_shortcut_hint(cfg!(target_os = "macos"));
        let y = rect.y + rect.height - 1;
        match tones {
            Some(t) => {
                let spans = crate::widgets::surface::keycap_spans(&hint, t, t.raised(), false);
                let width: u16 = spans.iter().map(|s| s.width() as u16).sum();
                if width + 2 <= rect.width {
                    let x = rect.right() - width - 1;
                    frame
                        .buffer_mut()
                        .set_line(x, y, &ratatui::text::Line::from(spans), width);
                }
            }
            None => {
                let text = format!(" {hint} ");
                let width = UnicodeWidthStr::width(text.as_str()) as u16;
                if width + 2 <= rect.width {
                    let x = rect.right() - width - 1;
                    frame.buffer_mut().set_string(
                        x,
                        y,
                        &text,
                        Style::default().fg(self.theme.ui(Color::Rgb(0x9d, 0xa5, 0xb4))),
                    );
                }
            }
        }
    }

    /// One menu panel as a `surfaces` theme draws it, in the same rect and
    /// rows as [`Self::render_menu_panel`] so the hit tests are unchanged: a
    /// raised card with the accent lip, rows in the body ink, the selected
    /// row as the band with the accent bar on the card's edge (a plain band
    /// while `focused` is false), section headers muted, separators a rule
    /// across the whole card, and shortcuts as keycaps against the right
    /// edge. A folded item paints every line of its block in the same band.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_menu_card(
        &self,
        frame: &mut ratatui::Frame,
        rect: Rect,
        entries: &[MenuEntry],
        layout: &MenuLayout,
        selected: usize,
        top: usize,
        focused: bool,
        t: crate::theme::Tones,
    ) {
        use crate::widgets::surface;
        let rect = rect.intersection(frame.area());
        if rect.width < 3 || rect.height < 3 {
            return;
        }
        let block = ratatui::widgets::Block::default()
            .borders(ratatui::widgets::Borders::ALL)
            .border_style(Style::default().fg(t.rim()))
            .style(Style::default().bg(t.raised()));
        frame.render_widget(ratatui::widgets::Clear, rect);
        frame.render_widget(block, rect);
        let buf = frame.buffer_mut();
        surface::paint_overlay_frame(buf, rect, self.theme);
        let inner = Rect {
            x: rect.x + 1,
            y: rect.y + 1,
            width: rect.width - 2,
            height: rect.height - 2,
        };
        let visible_end = top + inner.height as usize;
        for (i, entry) in entries.iter().enumerate() {
            let entry_start = layout.rows.start(i);
            if entry_start >= visible_end {
                break;
            }
            if layout.rows.end(i) <= top {
                continue;
            }
            let text_lines = layout.lines.get(i).map(Vec::as_slice).unwrap_or(&[]);
            if let MenuEntry::Separator = entry {
                if entry_start >= top {
                    // Edge to edge, so the rule meets the rim on both sides.
                    let y = inner.y + (entry_start - top) as u16;
                    let rule = "\u{2500}".repeat(rect.width as usize);
                    buf.set_string(rect.x, y, &rule, Style::default().fg(t.rim()));
                }
                continue;
            }
            if matches!(entry, MenuEntry::Header(_)) {
                for (offset, line) in text_lines.iter().enumerate() {
                    let visual = entry_start + offset;
                    if visual < top || visual >= visible_end {
                        continue;
                    }
                    let y = inner.y + (visual - top) as u16;
                    buf.set_stringn(
                        inner.x,
                        y,
                        format!(" {line}"),
                        inner.width as usize,
                        Style::default().fg(t.muted()),
                    );
                }
                continue;
            }
            let is_sel = i == selected;
            let mut row_bg = t.raised();
            for (offset, line) in text_lines.iter().enumerate() {
                let visual = entry_start + offset;
                if visual < top || visual >= visible_end {
                    continue;
                }
                let y = inner.y + (visual - top) as u16;
                if is_sel {
                    let band = Rect::new(rect.x, y, rect.width - 1, 1);
                    surface::paint_selected_row(buf, band, t, t.raised, focused);
                    row_bg = buf[(rect.x + 1, y)].bg;
                }
                let ink = if is_sel { t.strong() } else { t.text() };
                buf.set_stringn(
                    inner.x,
                    y,
                    format!(" {line}"),
                    inner.width as usize,
                    Style::default().fg(ink),
                );
            }
            if entry_start >= top {
                // 提示只画在条目的首行右侧。
                let first_y = inner.y + (entry_start - top) as u16;
                let trail: Vec<ratatui::text::Span> =
                    match (entry, layout.trails.get(i).and_then(Option::as_deref)) {
                        (MenuEntry::Submenu { .. }, _) => vec![ratatui::text::Span::styled(
                            "\u{25b8}",
                            Style::default().fg(if is_sel { t.text() } else { t.muted() }),
                        )],
                        (_, Some(hint)) => surface::keycap_spans(hint, t, row_bg, is_sel),
                        (_, None) => Vec::new(),
                    };
                let trail_w: u16 = trail.iter().map(|s| s.width() as u16).sum();
                if trail_w > 0 && trail_w + 2 <= inner.width {
                    let x = inner.right() - trail_w - 1;
                    buf.set_line(x, first_y, &ratatui::text::Line::from(trail), trail_w);
                }
            }
        }
    }

    /// Paint one bordered menu panel of `entries` into `rect`, from entry
    /// `top` on, highlighting row `selected`. Items show a right-aligned shortcut hint, submenu parents a
    /// `▸`, and separators a divider rule. Shared by the main menu and the
    /// floating submenu. A folded item paints each visual line of its block.
    pub(super) fn render_menu_panel(
        &self,
        frame: &mut ratatui::Frame,
        rect: Rect,
        entries: &[MenuEntry],
        layout: &MenuLayout,
        selected: usize,
        top: usize,
        grad: bool,
    ) {
        // Black theme: orange→green gradient border + muted dark-teal
        // selection. Croft Dark keeps the legacy bright-blue accent so the
        // menu stays coherent with that theme's blue focus border.
        let border_blue = self.theme.ui(Color::Rgb(0x4e, 0x9a, 0xff));
        // Clipped to the frame (a submenu flipped at a narrow edge can still
        // reach past it).
        let rect = rect.intersection(frame.area());
        let block = ratatui::widgets::Block::default()
            .borders(ratatui::widgets::Borders::ALL)
            .border_style(Style::default().fg(border_blue))
            .style(Style::default().bg(self.theme.ui(Color::Rgb(0x1e, 0x1e, 0x1e))));
        frame.render_widget(ratatui::widgets::Clear, rect);
        frame.render_widget(block, rect);
        if self.theme.framed_overlays() {
            crate::widgets::surface::paint_overlay_frame(frame.buffer_mut(), rect, self.theme);
        }
        let sel_bg = if grad {
            rgb_color(POPUP_SEL_BG)
        } else {
            border_blue
        };
        let sel_fg = if grad { Color::White } else { Color::Black };
        let inner = Rect {
            x: rect.x + 1,
            y: rect.y + 1,
            width: rect.width.saturating_sub(2),
            height: rect.height.saturating_sub(2),
        };
        let visible_end = top + inner.height as usize;
        for (i, entry) in entries.iter().enumerate() {
            let entry_start = layout.rows.start(i);
            if entry_start >= visible_end {
                break;
            }
            if layout.rows.end(i) <= top {
                continue;
            }
            let text_lines = layout.lines.get(i).map(Vec::as_slice).unwrap_or(&[]);
            if let MenuEntry::Separator = entry {
                if entry_start >= top {
                    let y = inner.y + (entry_start - top) as u16;
                    let rule = "\u{2500}".repeat(inner.width as usize);
                    frame.buffer_mut().set_string(
                        inner.x,
                        y,
                        &rule,
                        Style::default().fg(self.theme.ui(Color::Rgb(0x45, 0x45, 0x45))),
                    );
                }
                continue;
            }
            if matches!(entry, MenuEntry::Header(_)) {
                for (offset, label) in text_lines.iter().enumerate() {
                    let visual = entry_start + offset;
                    if visual < top || visual >= visible_end {
                        continue;
                    }
                    let y = inner.y + (visual - top) as u16;
                    // Dimmed, non-selectable section label (VS Code's group titles
                    // like "Side Bar Position").
                    frame.buffer_mut().set_string(
                        inner.x,
                        y,
                        format!(" {label}"),
                        Style::default()
                            .fg(self.theme.ui(Color::Rgb(0x7a, 0x82, 0x90)))
                            .add_modifier(Modifier::BOLD),
                    );
                }
                continue;
            }
            let is_sel = i == selected;
            let row_style = if is_sel {
                Style::default().fg(sel_fg).bg(sel_bg)
            } else {
                Style::default().fg(self.theme.ui(Color::White))
            };
            for (offset, label) in text_lines.iter().enumerate() {
                let visual = entry_start + offset;
                if visual < top || visual >= visible_end {
                    continue;
                }
                let row = Rect {
                    x: inner.x,
                    y: inner.y + (visual - top) as u16,
                    width: inner.width,
                    height: 1,
                };
                let line = ratatui::text::Line::from(format!(" {label}"));
                frame.render_widget(ratatui::widgets::Paragraph::new(line).style(row_style), row);
            }
            if entry_start >= top {
                // A submenu parent shows the ▸ where a shortcut would sit;
                // the hint is painted on the item's first visual line.
                if let Some(hint) = layout.trails.get(i).and_then(Option::as_deref) {
                    let first_y = inner.y + (entry_start - top) as u16;
                    let hint_w = hint.chars().count() as u16;
                    if hint_w + 2 <= inner.width {
                        let hint_x = inner.x + inner.width - hint_w - 1;
                        let hint_style = if is_sel {
                            Style::default().fg(sel_fg).bg(sel_bg)
                        } else {
                            Style::default().fg(self.theme.ui(Color::Rgb(0x9d, 0xa5, 0xb4)))
                        };
                        frame
                            .buffer_mut()
                            .set_string(hint_x, first_y, hint, hint_style);
                    }
                }
            }
        }
    }

    /// Whether an open context menu (or its submenu panel) overlaps `rect`
    /// on a protocol with no image z-layer (iTerm2 OSC-1337, Sixel), where
    /// the image blit would overpaint the menu. Kitty layers images below
    /// text, so it never needs this.
    pub(super) fn context_menu_covers_rect(&self, rect: Rect) -> bool {
        match self.inline_protocol {
            crate::iterm2_inline::InlineImageProtocol::ITerm2
            | crate::iterm2_inline::InlineImageProtocol::Sixel => {}
            _ => return false,
        }
        self.menu_rect()
            .into_iter()
            .chain(self.submenu_rect())
            .any(|m| rects_intersect(m, rect))
    }

    /// Compute the menu's bounding rect from current state.
    pub(super) fn menu_rect(&self) -> Option<Rect> {
        let menu = self.context_menu.as_ref()?;
        if menu.look != MenuLook::Panel {
            return self.scm_menu_layout().map(|l| l.top.rect);
        }
        // `menu_layout_of` 按终端宽度给标签折行（并按显示格子数度量宽
        // 字符），取折行后最宽的一行作为内容宽；右侧快捷键提示也在首行
        // 预留了 2 格间隔。
        let layout = self.menu_layout_of(&menu.items);
        let area = self.last_frame_area;
        // Never past the frame: a long menu on a short terminal (or any menu
        // under 18 columns) built a rect outside the buffer, which panics.
        let fit = |v: u16, max: u16| if max > 0 { v.min(max) } else { v };
        let width = fit((layout.widest + 4).max(18) as u16, area.width);
        let height = fit(
            (layout.rows.total() + 2).min(u16::MAX as usize) as u16,
            area.height,
        );
        // Clamp identically to `render_context_menu` so hit-testing maps
        // clicks to the same row the user actually sees. Without this, a
        // menu that has to shift up to fit (right-click low on screen)
        // dispatches the row above the one the user clicked.
        let x = if area.width > 0 {
            menu.origin.0.min(area.width.saturating_sub(width))
        } else {
            menu.origin.0
        };
        let y = if area.height > 0 {
            menu.origin.1.min(area.height.saturating_sub(height))
        } else {
            menu.origin.1
        };
        Some(Rect {
            x,
            y,
            width,
            height,
        })
    }

    /// Rect of the open submenu's panel: floated to the RIGHT of its parent
    /// row, flipped to the left when it would overflow the screen, with its
    /// first row aligned to the parent row. `None` when no submenu is open.
    pub(super) fn submenu_rect(&self) -> Option<Rect> {
        let menu = self.context_menu.as_ref()?;
        if menu.look != MenuLook::Panel {
            return self.scm_menu_layout()?.fly_out.map(|(_, col)| col.rect);
        }
        let parent = menu.open_submenu?;
        let MenuEntry::Submenu { items, .. } = menu.items.get(parent)? else {
            return None;
        };
        let main = self.menu_rect()?;
        let layout = self.menu_layout_of(items);
        let area = self.last_frame_area;
        let fit = |v: u16, max: u16| if max > 0 { v.min(max) } else { v };
        let width = fit((layout.widest + 4).max(18) as u16, area.width);
        let height = fit(
            (layout.rows.total() + 2).min(u16::MAX as usize) as u16,
            area.height,
        );
        // Float right of the main panel; flip left if it would overflow.
        let mut x = main.x + main.width;
        if area.width > 0 && x + width > area.width {
            x = main.x.saturating_sub(width);
        }
        // Align the submenu's top border so its first row sits on the parent row.
        let top_rows = self.menu_layout_of(&menu.items).rows;
        let shown = top_rows.start(parent).saturating_sub(menu.scroll.get());
        let y = (main.y + 1 + shown.min(u16::MAX as usize) as u16).saturating_sub(1);
        let y = if area.height > 0 {
            y.min(area.height.saturating_sub(height))
        } else {
            y
        };
        Some(Rect {
            x,
            y,
            width,
            height,
        })
    }

    /// Rows the active menu level can paint: the open submenu's panel when
    /// one is open, else the top-level panel. Shared by the wheel, PgUp/PgDn
    /// and Home/End so every one of them pages against what is on screen.
    pub(super) fn menu_visible_rows(&self) -> usize {
        if let Some(layout) = self.scm_menu_layout() {
            return match layout.fly_out {
                Some((_, col)) => col.shown(),
                None => layout.top.shown(),
            };
        }
        let rect = if self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.open_submenu.is_some())
        {
            self.submenu_rect()
        } else {
            self.menu_rect()
        };
        rect.map(|r| r.height.saturating_sub(2) as usize)
            .unwrap_or(0)
    }

    /// If (x, y) hits a top-level menu row, return its index.
    pub(super) fn menu_item_at(&self, x: u16, y: u16) -> Option<usize> {
        if self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.look != MenuLook::Panel)
        {
            return self.scm_menu_layout()?.top.row_at(x, y);
        }
        let r = self.menu_rect()?;
        if !rect_contains(r, x, y) {
            return None;
        }
        // Items live inside the 1-cell border.
        let inner_y = y.checked_sub(r.y + 1)? as usize;
        let menu = self.context_menu.as_ref()?;
        let layout = self.menu_layout_of(&menu.items);
        let top = menu.scroll_for(r.height.saturating_sub(2) as usize, &layout.rows);
        layout.rows.entry_at(top + inner_y)
    }

    /// If (x, y) hits a row of the open submenu panel, return that child index.
    pub(super) fn submenu_item_at(&self, x: u16, y: u16) -> Option<usize> {
        if self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.look != MenuLook::Panel)
        {
            return self.scm_menu_layout()?.fly_out?.1.row_at(x, y);
        }
        let r = self.submenu_rect()?;
        if !rect_contains(r, x, y) {
            return None;
        }
        let inner_y = y.checked_sub(r.y + 1)?;
        let menu = self.context_menu.as_ref()?;
        let parent = menu.open_submenu?;
        let MenuEntry::Submenu { items, .. } = menu.items.get(parent)? else {
            return None;
        };
        // The panel may be scrolled: the visible row maps to an entry offset
        // by the same view offset the renderer painted from.
        let layout = self.menu_layout_of(items);
        let top = menu.submenu_scroll_for(menu.submenu_visible(r.height), &layout.rows);
        layout.rows.entry_at(top + inner_y as usize)
    }

    pub(super) fn handle_menu_key(&mut self, key: KeyEvent) {
        // A Source Control menu opened by a click shows no highlight: the
        // first key but Esc shows it where it stands instead of acting.
        if let Some(menu) = self.context_menu.as_mut()
            && !menu.keyed
        {
            menu.keyed = true;
            if key.code != KeyCode::Esc {
                return;
            }
        }
        // A breadcrumb picker filters as you type (the rows are a long list
        // of symbols, files or folders): characters narrow it, Backspace
        // widens it, Esc clears the text before it dismisses the picker.
        if self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.crumb.is_some() && m.open_submenu.is_none())
        {
            match key.code {
                KeyCode::Char(c)
                    if !key.modifiers.intersects(
                        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                    ) =>
                {
                    self.crumb_filter.0.push(c);
                    self.apply_crumb_filter();
                    return;
                }
                KeyCode::Backspace if !self.crumb_filter.0.is_empty() => {
                    self.crumb_filter.0.pop();
                    self.apply_crumb_filter();
                    return;
                }
                KeyCode::Esc if !self.crumb_filter.0.is_empty() => {
                    self.crumb_filter.0.clear();
                    self.apply_crumb_filter();
                    return;
                }
                _ => {}
            }
        }
        // Alt+J / Alt+K and Ctrl+J / Ctrl+K walk the open menu one selectable
        // row down / up, like the arrows. Ctrl+F / Ctrl+B page it instead.
        if key.modifiers == KeyModifiers::ALT || key.modifiers == KeyModifiers::CONTROL {
            match key.code {
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'j') => {
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.move_cursor(true);
                    }
                    return;
                }
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'k') => {
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.move_cursor(false);
                    }
                    return;
                }
                // Alt+N / Alt+P wrap through the menu's selectable rows from
                // the last row to the first and back.
                KeyCode::Char(c)
                    if key.modifiers == KeyModifiers::ALT && c.eq_ignore_ascii_case(&'n') =>
                {
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.move_cursor_wrapped(true);
                    }
                    return;
                }
                KeyCode::Char(c)
                    if key.modifiers == KeyModifiers::ALT && c.eq_ignore_ascii_case(&'p') =>
                {
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.move_cursor_wrapped(false);
                    }
                    return;
                }
                KeyCode::Char('f') if key.modifiers == KeyModifiers::CONTROL => {
                    let rows = self.active_menu_rows();
                    let visible = self.menu_visible_rows();
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.page_viewport(true, visible, &rows);
                    }
                    return;
                }
                KeyCode::Char('b') if key.modifiers == KeyModifiers::CONTROL => {
                    let rows = self.active_menu_rows();
                    let visible = self.menu_visible_rows();
                    if let Some(menu) = self.context_menu.as_mut() {
                        menu.page_viewport(false, visible, &rows);
                    }
                    return;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Esc => {
                // Esc backs out of an open submenu first; at the top level it
                // dismisses the whole menu.
                let closed = self
                    .context_menu
                    .as_mut()
                    .is_some_and(|menu| menu.close_submenu());
                if !closed {
                    self.dismiss_context_menu();
                }
            }
            KeyCode::Up => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.move_cursor(false);
                }
            }
            KeyCode::Down => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.move_cursor(true);
                }
            }
            KeyCode::Home | KeyCode::End => {
                let to_end = key.code == KeyCode::End;
                let rows = self.active_menu_rows();
                let visible = self.menu_visible_rows();
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.jump_active(to_end, visible, &rows);
                }
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                // Page through the active level (the open submenu when the
                // cursor is in it, else the top-level panel).
                let down = key.code == KeyCode::PageDown;
                let rows = self.active_menu_rows();
                let visible = self.menu_visible_rows();
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.page_active(if down { 1 } else { -1 }, visible, &rows);
                }
            }
            KeyCode::Left | KeyCode::Right
                if self
                    .context_menu
                    .as_ref()
                    .is_some_and(|m| m.crumb.is_some() && m.open_submenu.is_none()) =>
            {
                // A breadcrumb picker steps to the neighbouring crumb's
                // (#1608), VS Code's Left / Right in the focused bar.
                let Some(i) = self.context_menu.as_ref().and_then(|m| m.crumb) else {
                    return;
                };
                let next = if key.code == KeyCode::Left {
                    i.checked_sub(1)
                } else {
                    Some(i + 1).filter(|&n| n < self.editor.breadcrumbs.len())
                };
                if let Some(n) = next {
                    self.open_breadcrumb_picker(n);
                }
            }
            KeyCode::Left => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.close_submenu();
                }
            }
            KeyCode::Right => {
                if let Some(menu) = self.context_menu.as_mut() {
                    menu.open_cursor_submenu();
                }
            }
            KeyCode::Enter => {
                // On a submenu parent, Enter opens it; on an item it dispatches.
                let opened = self
                    .context_menu
                    .as_mut()
                    .is_some_and(|menu| menu.open_cursor_submenu());
                if opened {
                    return;
                }
                if let Some(menu) = self.context_menu.as_ref()
                    && let Some(action) = menu.cursor_action()
                {
                    let dir = menu.target_dir.clone();
                    self.dismiss_context_menu();
                    self.dispatch_menu_action(action, dir);
                }
            }
            KeyCode::Char(_) => {
                self.status =
                    String::from("Menu open: \u{2191}/\u{2193} Enter \u{00b7} Esc to close");
            }
            _ => {}
        }
    }

    pub(super) fn dispatch_menu_action(&mut self, action: MenuAction, target_dir: PathBuf) {
        match action {
            MenuAction::Scm(action) => self.dispatch_scm_action(action),
            MenuAction::Commit(item) => self.dispatch_commit_menu_item(item),
            MenuAction::Create(kind) => self.open_create_prompt(kind, target_dir),
            MenuAction::Delete { paths } => self.delete_paths(paths),
            MenuAction::Rename(path) => self.open_rename_prompt(path),
            MenuAction::Cut(paths) => {
                let n = paths.len();
                self.tree_clipboard = Some(ExplorerClipboard {
                    mode: ExplorerClipMode::Cut,
                    paths,
                });
                self.status = if n == 1 {
                    String::from("Cut 1 item")
                } else {
                    format!("Cut {n} items")
                };
            }
            MenuAction::Copy(paths) => {
                let n = paths.len();
                self.tree_clipboard = Some(ExplorerClipboard {
                    mode: ExplorerClipMode::Copy,
                    paths,
                });
                self.status = if n == 1 {
                    String::from("Copied 1 item")
                } else {
                    format!("Copied {n} items")
                };
            }
            MenuAction::Paste(dest) => self.paste_into(dest),
            MenuAction::ExplorerUndo => self.undo_explorer_op(),
            MenuAction::ExplorerRedo => self.redo_explorer_op(),
            MenuAction::SelectForCompare(path) => {
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.compare_anchor = Some(path);
                self.status = format!("Selected {label} for compare");
            }
            MenuAction::AddWorkspaceFolder => self.open_add_folder_picker(),
            MenuAction::RemoveWorkspaceFolder(path) => self.remove_workspace_folder(path),
            MenuAction::MakeRoot(folder) => {
                self.change_workspace_root(folder);
            }
            MenuAction::RevealInFinder(path) => self.reveal_in_finder(path),
            MenuAction::OpenInViewer(id, path) => {
                // The row was built when the menu opened; an extension
                // removed since then must not make the click a silent no-op.
                match crate::mcp::registry::viewer_by_id_in_dir(
                    &self.config_dir,
                    &self.disabled_extensions,
                    &id,
                ) {
                    Some(viewer) => self.open_in_viewer(&viewer, &path),
                    None => self.status = format!("{id} is no longer available"),
                }
            }
            MenuAction::CopyTabPath(path) => self.copy_path_to_clipboard(path),
            MenuAction::CopyTabRelativePath(path) => self.copy_relative_path_to_clipboard(path),
            MenuAction::CopyExplorerPaths { paths, relative } => {
                self.copy_paths_to_clipboard(paths, relative)
            }
            MenuAction::FindInFolder(folder) => self.find_in_folder(folder),
            MenuAction::OpenInTerminal(dir) => self.open_in_integrated_terminal(dir),
            MenuAction::OpenToSide(file) => self.open_file_to_side(file),
            MenuAction::RevealInExplorer(path) => self.reveal_in_explorer(path),
            MenuAction::CloseTab(idx) => self.request_close_tab(idx),
            MenuAction::CloseOtherTabs(keep_idx) => self.close_other_tabs(keep_idx),
            MenuAction::CloseTabsToRight(from_idx) => self.close_tabs_to_right(from_idx),
            MenuAction::CloseAllTabs => self.close_all_tabs(),
            MenuAction::CloseSavedTabs => self.close_saved_tabs(),
            MenuAction::KeepTabOpen(idx) => self.keep_tab_open(idx),
            MenuAction::ToggleTabPin(idx) => self.toggle_tab_pin(idx),
            MenuAction::SplitEditor => self.split_editor(),
            MenuAction::SplitEditorLeft => {
                self.split_editor_dir(editor_layout::SplitDir::Horizontal, false)
            }
            MenuAction::SplitEditorUp => {
                self.split_editor_dir(editor_layout::SplitDir::Vertical, false)
            }
            MenuAction::SplitEditorDown => {
                self.split_editor_dir(editor_layout::SplitDir::Vertical, true)
            }
            MenuAction::MoveEditorUp => self.move_active_editor(editor_layout::Dir::Up),
            MenuAction::MoveEditorDown => self.move_active_editor(editor_layout::Dir::Down),
            MenuAction::MoveEditorLeft => self.move_active_editor(editor_layout::Dir::Left),
            MenuAction::MoveEditorRight => self.move_active_editor(editor_layout::Dir::Right),
            MenuAction::SplitInGroup => self.split_in_group(),
            MenuAction::FocusGroupLeft => self.focus_editor_group(true),
            MenuAction::FocusGroupRight => self.focus_editor_group(false),
            MenuAction::MoveIntoNewWindow(idx) => self.move_into_new_window(idx),
            MenuAction::CopyIntoNewWindow(idx) => self.copy_into_new_window(idx),
            MenuAction::CompareWithSelected { anchor, other } => {
                match self.open_diff_across_groups(&anchor, &other) {
                    Ok(()) => {
                        self.focus_pane(Pane::Editor);
                        self.compare_anchor = None;
                        self.sync_open_file_poll_mtime();
                        let l = anchor
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| anchor.display().to_string());
                        let r = other
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| other.display().to_string());
                        self.status = format!("Diff: {l} \u{2194} {r}");
                    }
                    Err(e) => {
                        self.status = format!("Diff failed: {e}");
                    }
                }
            }
            MenuAction::RenameSymbolAt { row, col } => {
                self.editor.collapse_carets();
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.start_rename_symbol();
            }
            MenuAction::CopyPermalink => self.share_link(ShareLink::CopyPermalink),
            MenuAction::OpenOnRemote => self.share_link(ShareLink::OpenOnRemote),
            MenuAction::ChangeAllOccurrencesAt { row, col } => {
                self.editor.collapse_carets();
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.start_change_all_occurrences();
            }
            MenuAction::NavigateBack => self.nav_back(),
            MenuAction::NavigateForward => self.nav_forward(),
            MenuAction::GoToDefinitionAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_definition_at_cursor();
            }
            MenuAction::ShowDefinitionAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.show_definition_at(row, col);
            }
            MenuAction::GoToDeclarationAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_declaration_at_cursor();
            }
            MenuAction::GoToTypeDefinitionAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_type_definition_at_cursor();
            }
            MenuAction::GoToImplementationAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_implementation_at_cursor();
            }
            MenuAction::QuickFixAt { row, col } => {
                self.editor.collapse_carets();
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.start_code_action();
            }
            MenuAction::GoToReferencesAt { row, col } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_references_at_cursor();
            }
            MenuAction::OpenCrumbFile(path) => self.open_crumb_file(&path),
            MenuAction::BrowseCrumbFolder { dir, crumb } => {
                self.open_crumb_folder_picker(&dir, crumb, None);
            }
            MenuAction::GoToLocation { path, line, col } => {
                self.go_to_definition(path, line, col);
            }
            MenuAction::ToggleBreakpointAt { line } => {
                self.focus_pane(Pane::Editor);
                self.debug_toggle_breakpoint_line(line);
            }
            MenuAction::OpenAssembly { path } => self.open_source_disasm(&path),
            MenuAction::DebugCursorAt {
                path,
                line,
                inspection,
                jump,
            } => {
                if self.editor.path.as_ref() != Some(&path)
                    || self
                        .debug
                        .sessions
                        .focused()
                        .and_then(|s| s.paused_inspection())
                        != Some(inspection)
                {
                    self.status = "The file or paused frame changed. Reopen the menu.".into();
                    return;
                }
                self.focus_pane(Pane::Editor);
                if jump {
                    self.debug_jump_to_cursor_at(line as u32);
                } else {
                    self.debug_run_to_cursor_at(line as u32);
                }
            }
            MenuAction::EditBreakpointConditionAt { line } => {
                self.focus_pane(Pane::Editor);
                self.debug_edit_condition_line(line);
            }
            MenuAction::EditLogpointAt { line } => {
                self.focus_pane(Pane::Editor);
                self.debug_edit_logpoint_line(line);
            }
            MenuAction::ToggleBookmarkAt { line } => {
                self.focus_pane(Pane::Editor);
                // The clicked line (1-based), with the caret, selection and
                // scroll left alone, as the gutter's own toggle does: moving
                // the caret there kept the selection, which the next key
                // then replaced off screen.
                self.toggle_bookmark_at(line);
            }
            MenuAction::NextBookmark => {
                self.focus_pane(Pane::Editor);
                self.goto_bookmark(true);
            }
            MenuAction::PreviousBookmark => {
                self.focus_pane(Pane::Editor);
                self.goto_bookmark(false);
            }
            MenuAction::AskNavigatorAt { line } => {
                self.focus_pane(Pane::Editor);
                self.open_ask_navigator((line, line), String::new());
            }
            MenuAction::AskNavigatorSelection { start, end } => {
                self.focus_pane(Pane::Editor);
                let selection = self.editor.selection_text();
                self.open_ask_navigator((start, end), selection);
            }
            MenuAction::AskNavigatorAboutCapture => self.ask_navigator_about_capture(),
            MenuAction::CopyDebugValue { expression, value } => {
                self.copy_debug_value(expression, value)
            }
            MenuAction::CopyDebugExpression(expr) => {
                self.status = self.copy_where_pasted(&expr).status("expression");
            }
            MenuAction::AddDebugWatch(expr) => {
                self.add_watch_expression(expr);
                self.refresh_debug_panel();
            }
            MenuAction::SetDebugVariable { target, value } => {
                self.open_set_debug_variable_prompt(target, value);
            }
            MenuAction::EditDebugWatch(index) => {
                self.open_edit_watch_prompt(index);
                self.refresh_debug_panel();
            }
            MenuAction::RemoveDebugWatch(index) => {
                self.remove_watch_expression(index);
                self.refresh_debug_panel();
            }
            MenuAction::CopyCallStack => self.copy_call_stack(),
            MenuAction::DebugConsoleCopy => {
                self.copy_run_debug_console_selection();
            }
            MenuAction::DebugConsoleSelectAll => {
                self.run_debug.select_all_console();
            }
            MenuAction::OutputCopy => {
                self.copy_output_selection();
            }
            MenuAction::OutputSelectAll => {
                self.output.select_all();
            }
            MenuAction::CopyProblem { path, item } => {
                let rel = self.status_path(&path);
                let text = crate::widgets::problems::format_problem_copy(&rel, &item);
                self.status = self.copy_where_pasted(&text).status("problem");
            }
            MenuAction::CopyProblemMessage(msg) => {
                self.status = self.copy_where_pasted(&msg).status("message");
            }
            MenuAction::FixProblemWithNavigator { path, item } => {
                self.fix_problem_with_navigator(path, item, Vec::new());
            }
            MenuAction::OpenSymbolTab {
                path,
                name,
                first,
                last,
            } => {
                // Go to the symbol first: the tab opens from the file's own
                // tab, which may not be the one showing.
                self.go_to_definition(path.clone(), first as u32, 0);
                if self.editor.path.as_deref() == Some(path.as_path()) {
                    self.open_symbol_tab_for(name, first, last);
                }
            }
            MenuAction::GoToOutlineSymbol { path, line, col } => {
                self.go_to_definition(path, line, col);
            }
            MenuAction::ShowCallsAt { row, col, incoming } => {
                self.editor.cursor_row = row;
                self.editor.cursor_col = col;
                self.focus_pane(Pane::Editor);
                self.request_call_hierarchy_at_cursor(incoming);
            }
            MenuAction::OpenThemePicker => self.open_theme_picker(),
            MenuAction::ToggleExplorerView(view) => self.toggle_explorer_view(view),
            MenuAction::OpenFileDialog => {
                self.open_path_picker(crate::widgets::path_picker::PathPickerMode::OpenFile)
            }
            MenuAction::OpenFolderDialog => {
                self.open_path_picker(crate::widgets::path_picker::PathPickerMode::OpenFolder)
            }
            MenuAction::OpenRecent(target) => self.open_recent_target(target),
            MenuAction::ClearRecent => self.clear_recent_workspaces(),
            MenuAction::Quit => self.guard_unsaved(UnsavedExit::Quit),
            MenuAction::OpenCustomizeLayout => self.open_customize_layout_menu(),
            MenuAction::ToggleActivityBar => {
                self.toggle_activity_bar();
                self.open_customize_layout_menu_on(&MenuAction::ToggleActivityBar);
            }
            MenuAction::ToggleSideBar => {
                self.toggle_side_bar();
                self.after_chrome_visibility_change();
                self.open_customize_layout_menu_on(&MenuAction::ToggleSideBar);
            }
            MenuAction::ToggleAutoHideSideBar => {
                self.toggle_sidebar_auto_hide();
                self.open_customize_layout_menu_on(&MenuAction::ToggleAutoHideSideBar);
            }
            MenuAction::ToggleSecondarySideBar => {
                self.toggle_secondary_side_bar();
                self.open_customize_layout_menu_on(&MenuAction::ToggleSecondarySideBar);
            }
            MenuAction::TogglePanel => {
                self.toggle_terminal();
                self.open_customize_layout_menu_on(&MenuAction::TogglePanel);
            }
            MenuAction::ToggleStatusBar => {
                self.toggle_status_bar();
                self.open_customize_layout_menu_on(&MenuAction::ToggleStatusBar);
            }
            MenuAction::SetSideBarPosition(pos) => {
                self.set_side_bar_position(pos);
                self.open_customize_layout_menu_on(&MenuAction::SetSideBarPosition(pos));
            }
            MenuAction::SetPanelAlignment(al) => {
                self.set_panel_alignment(al);
                self.open_customize_layout_menu_on(&MenuAction::SetPanelAlignment(al));
            }
            MenuAction::SetQuickInputPosition(pos) => {
                self.set_quick_input_position(pos);
                self.open_customize_layout_menu_on(&MenuAction::SetQuickInputPosition(pos));
            }
            MenuAction::ToggleZenMode => self.toggle_zen_mode(),
            MenuAction::ToggleCenteredLayout => {
                self.toggle_centered_layout();
                self.open_customize_layout_menu_on(&MenuAction::ToggleCenteredLayout);
            }
            MenuAction::RunCodeLens(idx) => self.run_code_lens(idx),
            MenuAction::RenameTerminal(idx) => self.begin_rename_terminal(idx),
            MenuAction::ClearTerminal(idx) => self.clear_terminal_at(idx),
            MenuAction::TerminalCopySelection => self.copy_terminal_selection(),
            MenuAction::TerminalPaste => self.paste_clipboard_into_terminal(),
            MenuAction::EditorCut => self.cut_editor_selection(),
            MenuAction::EditorCopy => self.copy_editor_selection(),
            MenuAction::EditorPaste => {
                let text = self.clipboard_text();
                self.paste_clipboard_into_editor(text.as_deref());
            }
            MenuAction::SearchSelection => self.search_selection_in_files(),
            MenuAction::SearchWordAt { row, col } => self.search_word_at(row, col),
            MenuAction::ShowCommandPalette => self.open_command_palette(),
            MenuAction::ShowShortcuts => self.open_shortcuts_modal(),
            MenuAction::CheckForUpdates => self.check_remote_update_manually(),
            MenuAction::TerminalQuickSelect => self.open_terminal_quick_select(),
            MenuAction::TerminalCopyMode => self.open_terminal_copy_mode(),
            MenuAction::TerminalCommandHistory => self.open_command_history(),
            MenuAction::OpenScrollbackInEditor => self.open_scrollback_in_editor(),
            MenuAction::ToggleBroadcastInput => self.toggle_broadcast_input(),
            MenuAction::ToggleBroadcastExclusion => self.toggle_broadcast_exclusion(),
            MenuAction::UndoCloseTerminal => self.undo_close_terminal(),
            MenuAction::RunCommand(cmd) => self.run_command(cmd),
            MenuAction::SplitTerminal => self.split_terminal_reporting(),
            MenuAction::KillTerminal(idx) => self.close_terminal_reporting(idx),
            MenuAction::CopyCommandOutput(idx, d) => self.copy_command_output(idx, d),
            MenuAction::SelectCommandOutput(idx, d) => self.select_command_output(idx, d),
            MenuAction::RerunCommand(idx, d) => self.rerun_command(idx, d),
            MenuAction::ToggleMaximizeTerminal(idx) => {
                if !self.terminal_pane_maximized {
                    self.active_terminal = idx;
                }
                self.toggle_terminal_pane_maximize();
            }
            MenuAction::ToggleCollapseTerminal(idx) => self.toggle_terminal_collapse(idx),
            MenuAction::NewTerminalWithProfile(shell) => {
                let label = std::path::Path::new(&shell)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&shell)
                    .to_string();
                match self.split_terminal_with_shell(&shell) {
                    Ok(()) => self.status = format!("Opened {label} terminal"),
                    Err(e) => self.status = format!("New terminal failed: {e}"),
                }
            }
            MenuAction::ToggleMinimap => self.toggle_minimap(),
            MenuAction::SetMinimapSide(side) => self.set_minimap_side(side),
            MenuAction::SetLineEnding(eol) => {
                self.editor.set_line_ending(eol);
                self.status = format!("End of Line: {}", eol.label());
            }
            MenuAction::SetEncoding(enc) => {
                // Reopening re-reads the file over the buffer and clears both
                // history stacks, so unsaved work would be gone with no way
                // back through Cmd+Z. The encoding segment sits a few cells
                // from the Ln/Col readout in the status bar, and picking the
                // encoding already in use looks like a no-op, so this is easy
                // to hit by accident. Never discard on its behalf.
                if self.editor.dirty {
                    // Deliberately NOT "save first": the buffer may be showing
                    // mojibake precisely because it was decoded wrongly, and
                    // saving writes those replacement characters over the
                    // original bytes. Save with Encoding or Undo are the safe
                    // routes.
                    self.status = String::from(
                        "Reopen with Encoding replaces the buffer from disk. Use Save with Encoding to keep your edits, or undo them first (Cmd+Z).",
                    );
                } else {
                    match self.editor.reopen_with_encoding(enc) {
                        Ok(()) => self.status = format!("Reopened with {}", enc.name()),
                        Err(e) => self.status = format!("Reopen failed: {e}"),
                    }
                }
            }
            MenuAction::SaveWithEncoding(enc) => {
                self.save_with_encoding(enc);
            }
            MenuAction::SetIndentStyle(style) => {
                self.editor.set_indent_style(style);
                self.status = style.label();
            }
            MenuAction::ConvertIndentation(to_spaces) => {
                if to_spaces {
                    self.editor.indentation_to_spaces();
                    self.status = String::from("Converted indentation to spaces");
                } else {
                    self.editor.indentation_to_tabs();
                    self.status = String::from("Converted indentation to tabs");
                }
            }
            MenuAction::CommitAction {
                action,
                hash,
                short,
            } => self.run_commit_action(action, &hash, &short),
            MenuAction::ShowOnlyGraphBranch {
                branch,
                color_lane,
                hash,
            } => self.show_only_graph_branch(&hash, &branch, color_lane),
        }
    }

    /// Open the user's menu (`menu.json`) as a drop-down over the editor: one
    /// row per command, submenus for groups, a short note when the file is
    /// empty or does not parse.
    pub(super) fn open_user_menu(&mut self) {
        self.open_user_menu_with(crate::user_menu::UserMenu::load());
    }

    pub(super) fn open_user_menu_with(&mut self, menu: crate::user_menu::UserMenu) {
        use crate::user_menu::UserMenuItem;
        fn entries(items: &[UserMenuItem]) -> Vec<MenuEntry> {
            items
                .iter()
                .map(|item| match item {
                    UserMenuItem::Command { label, command, .. } => MenuEntry::item(
                        label.clone().unwrap_or_else(|| command.title().to_string()),
                        MenuAction::RunCommand(*command),
                    ),
                    UserMenuItem::Group { label, items } => MenuEntry::Submenu {
                        label: label.clone(),
                        items: entries(items),
                    },
                    UserMenuItem::Separator => MenuEntry::Separator,
                })
                .collect()
        }
        if let Some(problem) = &menu.problem {
            self.status = format!("User menu: {problem}");
            return;
        }
        if menu.is_empty() {
            self.status = String::from(
                "User menu is empty: Preferences: Open User Menu (JSON) to add commands",
            );
            return;
        }
        let body = self.editor.last_body;
        self.open_status_menu(
            body.x.saturating_add(4),
            body.y.saturating_add(2),
            entries(&menu.items),
        );
        self.status = if menu.skipped > 0 {
            format!("User menu: {} row(s) in menu.json skipped", menu.skipped)
        } else {
            String::from("User menu — Enter runs, Esc closes")
        };
    }

    /// Build a status-bar popup menu at `(col, row)`. `menu_rect` clamps it up
    /// to fit, so opening at the bottom status row renders above the bar.
    pub(super) fn open_status_menu(&mut self, col: u16, row: u16, items: Vec<MenuEntry>) {
        self.context_menu = Some(ContextMenu {
            crumb: None,
            scroll: Default::default(),
            submenu_scroll: Default::default(),
            look: MenuLook::Panel,
            keyed: true,
            origin: (col, row),
            items,
            selected: 0,
            open_submenu: None,
            submenu_selected: 0,
            target_dir: self.tree.root.clone(),
            context_shortcut: false,
        });
    }

    /// Apply a manual Language Mode override (#1066): re-highlight under the
    /// chosen grammar, clear stale LSP decorations, and re-sync the document
    /// on the new language's server (or close it on the old one for Plain Text).
    /// The mode is the file's, as in VS Code: every split showing it follows,
    /// since the file is open on one server at a time.
    pub(super) fn set_editor_language(&mut self, id: &str) {
        // The server holds a proposal's text for this file while an approval
        // check reads it (#347). Closing it there would end the check's hold
        // with the proposal still on the server.
        if let Some(check) = self.approval_check.as_ref()
            && self.editor.path.as_ref() == Some(&check.path)
        {
            self.status =
                String::from("Language Mode waits: an approval check is reading this file");
            return;
        }
        let old_mode = self.editor.language();
        let was_manual = self.editor.language_picked_by_hand();
        let prev_lsp = tab_lsp_language(&self.editor);
        match id {
            "auto" => {
                let lang = self.editor.path.as_deref().and_then(|path| {
                    crate::highlight::lang_for_path_and_first_line(
                        path,
                        self.editor.lines.first().map(String::as_str),
                    )
                });
                self.editor.set_language(lang);
            }
            "plaintext" => self.editor.pick_language(None),
            _ => {
                let Some(lang) = crate::highlight::lang_for_language_id(id) else {
                    return;
                };
                self.editor.pick_language(Some(lang));
            }
        }
        let (mode, by_hand) = (
            self.editor.language(),
            self.editor.language_picked_by_hand(),
        );
        if let Some(path) = self.editor.path.clone() {
            for tab in self
                .editor_layout
                .all_groups_mut(&mut self.editor)
                .flat_map(|group| group.editors.iter_mut())
                .filter(|tab| tab.path.as_ref() == Some(&path) && !tab.has_non_text_view())
                .filter(|tab| (tab.language(), tab.language_picked_by_hand()) != (mode, by_hand))
            {
                if by_hand {
                    tab.pick_language(mode);
                } else {
                    tab.set_language(mode);
                }
            }
        }
        self.status = format!("Language Mode: {}", self.editor.language_label());
        let next_lsp = tab_lsp_language(&self.editor);
        if old_mode != self.editor.language() || prev_lsp != next_lsp {
            // The outline key normally changes on an edit. A switch of
            // language can leave both the path and edit sequence unchanged.
            self.outline_synced = None;
            self.outline_parsed_for = None;
            self.outline_parse = None;
            self.outline.clear();
        }
        if prev_lsp == next_lsp {
            // Pinning the detected language (or releasing it) still affects
            // the next extension reload. Re-send the mode without a close.
            if was_manual != self.editor.language_picked_by_hand()
                && let Some(path) = self.editor.path.as_ref()
            {
                self.lsp.last_seen.remove(path);
                self.sync_lsp();
            }
        } else if let Some(path) = self.editor.path.clone() {
            self.retire_language_route(&path);
            self.sync_lsp();
        }
    }

    /// Filterable "Change Language Mode" picker (#1066), opened from either
    /// the status-bar language segment or the `Change Language Mode` palette
    /// command.
    pub(super) fn open_language_mode_picker(&mut self) {
        use crate::widgets::list_picker::{ListPicker, ListPurpose, ListRow};
        let check = |on: bool| if on { "\u{2713} " } else { "  " };
        let current = self.editor.language();
        let mut rows = vec![ListRow {
            id: String::from("plaintext"),
            label: format!("{}Plain Text", check(current.is_none())),
        }];
        let mut selected = 0usize;
        for &lang in crate::widgets::editor::SELECTABLE_LANGUAGES {
            if current == Some(lang) {
                selected = rows.len();
            }
            rows.push(ListRow {
                id: crate::widgets::editor::language_scope_id(Some(lang)).to_string(),
                label: format!(
                    "{}{}",
                    check(current == Some(lang)),
                    crate::highlight::language_label(Some(lang))
                ),
            });
        }
        if self.editor.language_picked_by_hand() {
            rows.push(ListRow {
                id: String::from("auto"),
                label: String::from("  Auto Detect"),
            });
        }
        let mut picker = ListPicker::new(ListPurpose::LanguageMode, "Change Language Mode", rows);
        picker.selected = selected;
        self.open_list_picker(picker, "No languages available");
    }

    /// Status-bar EOL picker (LF / CRLF). Converts on the next save.
    pub(super) fn open_status_eol_menu(&mut self, col: u16, row: u16) {
        use crate::widgets::editor::LineEnding;
        let check = |on: bool| if on { "\u{2713} " } else { "  " };
        let cur = self.editor.eol;
        let items = vec![
            MenuEntry::Item {
                label: format!("{}LF", check(cur == LineEnding::Lf)),
                action: MenuAction::SetLineEnding(LineEnding::Lf),
            },
            MenuEntry::Item {
                label: format!("{}CRLF", check(cur == LineEnding::Crlf)),
                action: MenuAction::SetLineEnding(LineEnding::Crlf),
            },
        ];
        self.open_status_menu(col, row, items);
    }

    /// Encoding entries for either "Reopen with Encoding" or "Save with
    /// Encoding" over the common encoding set (#1088).
    fn encoding_menu_entries(&self, save: bool) -> Vec<MenuEntry> {
        use encoding_rs::{
            BIG5, EUC_JP, EUC_KR, GBK, KOI8_R, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251,
            WINDOWS_1252,
        };
        let check = |on: bool| if on { "\u{2713} " } else { "  " };
        let cur = self.editor.encoding;
        let encs: [&'static encoding_rs::Encoding; 11] = [
            UTF_8,
            UTF_16LE,
            UTF_16BE,
            WINDOWS_1252,
            WINDOWS_1251,
            SHIFT_JIS,
            EUC_JP,
            GBK,
            BIG5,
            EUC_KR,
            KOI8_R,
        ];
        encs.iter()
            .map(|&enc| MenuEntry::Item {
                label: format!("{}{}", check(std::ptr::eq(enc, cur)), enc.name()),
                action: if save {
                    MenuAction::SaveWithEncoding(enc)
                } else {
                    MenuAction::SetEncoding(enc)
                },
            })
            .collect()
    }

    /// Status-bar "Change File Encoding" picker (VS Code's two-step action
    /// menu): offers both "Reopen with Encoding" and "Save with Encoding"
    /// (#1088).
    pub(super) fn open_status_encoding_menu(&mut self, col: u16, row: u16) {
        let items = vec![
            MenuEntry::Submenu {
                label: String::from("Reopen with Encoding"),
                items: self.encoding_menu_entries(false),
            },
            MenuEntry::Submenu {
                label: String::from("Save with Encoding"),
                items: self.encoding_menu_entries(true),
            },
        ];
        self.open_status_menu(col, row, items);
    }

    /// Open either "Reopen with Encoding" (`save == false`) or "Save with
    /// Encoding" (`save == true`) from the Command Palette over the editor
    /// (#1088).
    pub(super) fn open_palette_encoding_menu(&mut self, save: bool) {
        if self.editor.has_non_text_view() {
            self.status = String::from("Change File Encoding works on text tabs");
            return;
        }
        let items = self.encoding_menu_entries(save);
        let body = self.editor.last_body;
        self.open_status_menu(body.x.saturating_add(4), body.y.saturating_add(2), items);
    }

    /// Go to Line, opened by clicking the status bar's `Ln X, Col Y` readout.
    /// The field is prefilled with the caret's current line, selected, so the
    /// user can type over it or press Enter to stay put.
    pub(super) fn open_go_to_line_prompt(&mut self) {
        use crate::widgets::input_prompt::{InputPrompt, InputPurpose};
        let line = self.editor.cursor_row + 1;
        let col = self.editor.cursor_visual_col();
        self.open_input_prompt(
            InputPrompt::new(InputPurpose::GoToLine, "Go to Line", "line or line:column")
                .with_value(format!("{line}:{col}")),
        );
    }

    /// Status-bar indentation picker, mirroring VS Code's "Select Indentation"
    /// quick pick: switch spaces-vs-tabs for future typing, change the width,
    /// and convert the buffer's existing indentation.
    pub(super) fn open_status_indent_menu(&mut self, col: u16, row: u16) {
        use crate::widgets::editor::IndentStyle;
        let check = |on: bool| if on { "\u{2713} " } else { "  " };
        let cur = self.editor.indent_style();
        let mut items = vec![
            MenuEntry::Item {
                label: format!("{}Indent Using Spaces", check(cur.use_spaces)),
                action: MenuAction::SetIndentStyle(IndentStyle {
                    width: cur.width,
                    use_spaces: true,
                }),
            },
            MenuEntry::Item {
                label: format!("{}Indent Using Tabs", check(!cur.use_spaces)),
                action: MenuAction::SetIndentStyle(IndentStyle {
                    width: cur.width,
                    use_spaces: false,
                }),
            },
            MenuEntry::Separator,
        ];
        for width in [2u32, 4, 8] {
            items.push(MenuEntry::Item {
                label: format!("{}Tab Size: {width}", check(cur.width == width)),
                action: MenuAction::SetIndentStyle(IndentStyle {
                    width,
                    use_spaces: cur.use_spaces,
                }),
            });
        }
        items.push(MenuEntry::Separator);
        items.push(MenuEntry::Item {
            label: String::from("  Convert Indentation to Spaces"),
            action: MenuAction::ConvertIndentation(true),
        });
        items.push(MenuEntry::Item {
            label: String::from("  Convert Indentation to Tabs"),
            action: MenuAction::ConvertIndentation(false),
        });
        self.open_status_menu(col, row, items);
    }
}
