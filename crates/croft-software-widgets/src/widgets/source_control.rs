use crate::git::{ChangeEntry, ChangeKind, ChangeSection, GitStatus};
use crate::icons;
use crate::widgets::scrollbar;
use crate::widgets::view_cx::ViewCx;
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Widget, Wrap},
};
use std::collections::BTreeSet;

mod buttons;
mod change_list;
mod change_tree;
mod clicks;
mod commit_menu;
mod detail;
mod empty_state;
mod key_stops;
mod message;
mod palette;
mod render;
mod repositories;
pub use buttons::primary_button_colors;
pub use buttons::render_button;
use buttons::*;
use change_list::*;
pub use change_tree::ChangesListView;
use change_tree::*;
use clicks::*;
pub use commit_menu::CommitMenuItem;
pub use detail::{CommitDetail, CommitDetailMessage, CommitDetailMeta, CommitDetailMode};
pub use empty_state::CardButton;
use message::*;
pub use message::{MESSAGE_DEFAULT_ROWS, MESSAGE_MAX_ROWS, MESSAGE_MIN_ROWS};
use palette::*;
#[cfg(test)]
use render::*;
pub use repositories::RepoRow;

/// Source Control's Tab stops (#871), in VS Code's order: Tab steps down
/// them and round again, Shift+Tab steps back up. Only the stops on screen
/// take part: REPOSITORIES while there are several, and in a folder with
/// no repository the card's buttons in place of the message box, the
/// change list and COMMITS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyStop {
    /// The REPOSITORIES rows: the arrows move `repo_cursor`, Enter or Space
    /// switches the view to that repository, as a click on its row does.
    Repositories,
    /// The commit message box: typing writes the message.
    #[default]
    Message,
    /// The change list: the arrows move `selected_change`, Enter opens its
    /// diff. Tab, or Down on the message's last line, steps here; Shift+Tab,
    /// or Up on the first row, steps back.
    List,
    /// COMMITS, below the change list: the arrows pick a commit, Enter
    /// opens it.
    Commits,
    /// The no-repository card's buttons, Initialize Repository or each
    /// subfolder repository's Open: `card_button` is the one with the keys,
    /// Enter or Space presses it.
    Card,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowActionAreas {
    pub entry_idx: usize,
    /// Discard / stage are painted on a selected *unstaged* row; `unstage`
    /// on a selected *staged* row. The irrelevant rects are left default
    /// (zero-size, so they never hit-test) for the row's section.
    pub discard: Rect,
    pub stage: Rect,
    pub unstage: Rect,
}

pub struct SourceControlPanel {
    pub message: String,
    pub message_cursor: usize,
    /// Leading characters scrolled out of view on the left of the
    /// commit-message input so the caret stays visible when the message is
    /// wider than the box. Recomputed every render from the cursor and the
    /// box width.
    pub message_scroll: usize,
    /// Message lines scrolled out of view above the commit-message input
    /// once the message has more lines than the box shows. Recomputed every
    /// render, like `message_scroll`, to keep the caret's line visible.
    pub message_line_scroll: usize,
    /// 用户用鼠标滚轮把工作区提交消息滚到了其他行：此时渲染保持该滚动
    /// 位置（不把光标所在行拉回），下一次编辑或光标移动会清除它让光标
    /// 重新进入视口。
    pub message_scroll_detached: bool,
    pub status: GitStatus,
    /// Git has answered for the folder shown (#871). Until it has, `status`
    /// is a default that reads as "no repository", so the keys stay with the
    /// message box as before rather than going to the card, where Enter
    /// would run `git init`.
    pub status_known: bool,
    /// The prepared merge message last put in the box (#1282), whole
    /// (#1336), to tell an untouched seed from the user's own text.
    seeded_message: Option<String>,
    pub entries: Vec<ChangeEntry>,
    /// 历史详情态：正在只读查看单个 commit 或两个 commit 的比较。非空时
    /// COMMIT 区域显示只读 message(s)，CHANGES 区域显示详情文件列表；工作区
    /// 的 `entries` 与提交草稿仍由后台刷新维护，退出详情后恢复显示。
    pub detail: Option<CommitDetail>,
    /// 详情文件列表当前选中的条目索引。
    pub detail_selected: Option<usize>,
    /// Tree 模式下详情文件列表选中的目录路径（与 `detail_selected` 互斥）。
    pub detail_selected_dir: Option<String>,
    /// 详情文件列表顶部可见的文件索引。
    pub detail_scroll: usize,
    /// 详情文件列表（CHANGES 区域）是否被用户折叠；折叠后只保留标题和
    /// 文件数/增删统计，标题贴底停在 COMMITS 上方，与工作区 CHANGES 折叠一致。
    pub detail_changes_collapsed: bool,
    /// 详情只读消息区顶部可见的行号。
    pub detail_message_scroll: usize,
    /// 详情只读消息区被拖拽后的内容行数（None 时按 message 行数自适应，
    /// 但有可用空间上限）。与工作区提交框的 `message_rows` 分开，拖拽详情
    /// 不会改动工作区布局。
    pub detail_message_rows: Option<u16>,
    /// 详情 COMMIT 标题行右侧关闭按钮的命中区域。
    pub detail_close_area: Rect,
    /// 详情加载请求版本号：每次发起加载或清除详情递增，异步回调按它丢弃
    /// 过期结果（退出详情、切换仓库后旧消息与文件列表不能重新出现）。
    detail_request: u64,
    /// The multi-root repositories overview (#161), pushed by the App per
    /// frame from its per-folder git workers. Length below two hides the
    /// section (single-folder panels render exactly as before).
    pub repositories: Vec<RepoRow>,
    /// Frame-truth hit rects for the overview rows (cleared and
    /// re-recorded every render, #103): click switches the panel to that
    /// repository.
    pub repo_row_areas: Vec<(Rect, std::path::PathBuf)>,
    pub last_area: Rect,
    pub last_inner: Rect,
    pub last_input_area: Rect,
    /// The commit input's text-row height once the user dragged the divider
    /// under it, clamped to `MESSAGE_MIN_ROWS..=max_message_rows`. `None`
    /// sizes the box to its message: at least `MESSAGE_DEFAULT_ROWS`, one
    /// row per line up to `MESSAGE_MAX_ROWS`.
    pub message_rows: Option<u16>,
    /// 当前布局下消息框可拖到的最大内容行数（工作区与详情分别在渲染时计算）：
    /// 工作区为 Commit 按钮、反馈、分隔条和最少列表行留出空间，详情为分隔条、
    /// CHANGES 标题和至少一行文件留出空间。拖拽用它作为上限，而不受自动
    /// 增长时的 `MESSAGE_MAX_ROWS` 限制。
    pub max_message_rows: u16,
    /// Whether the commit composer (message box and Commit button) is
    /// folded to its section header line.
    pub commit_collapsed: bool,
    /// Hit rect for the commit composer's section header: a click toggles
    /// its fold, like the CHANGES and COMMITS headers.
    pub commit_header_area: Rect,
    /// Hit rect for the divider between the message/Commit area and the
    /// change list. Dragging it up or down resizes the message box.
    pub last_message_splitter: Rect,
    /// Change-list sections the user folded: their header still draws with
    /// its counts and diffstat, their rows hide from `list_layout`.
    pub collapsed_sections: BTreeSet<ChangeSection>,
    /// CHANGES 文件列表显示方式：平铺或按目录嵌套的 tree；工作区与历史
    /// 详情共用，默认平铺。
    pub changes_view: ChangesListView,
    /// Tree 模式下折叠的目录，按 `(section, 目录路径)` 记录；默认全部展开。
    pub collapsed_change_dirs: BTreeSet<(ChangeSection, String)>,
    pub last_button_area: Rect,
    /// Hit-test rect for the chevron split-button that opens the Commit
    /// dropdown (Commit & Push, Push, View …). Empty when the panel is in
    /// the no-repo state or the button row was clipped.
    pub last_commit_caret_area: Rect,
    pub last_list_area: Rect,
    pub last_scrollbar: Rect,
    /// Hit-test rect for the empty-state "Initialize Repository" button.
    /// Empty when the panel is in a git repo or when the panel is too
    /// small to draw the empty-state card.
    pub last_init_repo_button_area: Rect,
    /// Repositories in the workspace's immediate subfolders, as (label,
    /// absolute path), set by `App` while the workspace itself is in no
    /// repo (#1227). Non-empty, the empty-state card lists them with an
    /// Open button each in place of Initialize.
    pub nested_repos: Vec<(String, std::path::PathBuf)>,
    /// Hit-test rects for those Open buttons; empty whenever none paint.
    pub nested_repo_button_areas: Vec<(Rect, std::path::PathBuf)>,
    /// Cell rect reserved for the no-repo empty-state hero illustration.
    /// `App` paints an OSC-1337 inline PNG here on iTerm2-class terminals;
    /// the widget paints an ASCII Y-fork as fallback so the same rect
    /// reads as a logo on plain terminals too. Empty when the panel is
    /// in a git repo or the empty-state card is too small to allocate.
    pub last_hero_area: Rect,
    /// Set by `App` after probing the host terminal for OSC-1337 inline
    /// image support. When true, the empty-state render leaves the hero
    /// rect blank so the PNG owns those cells without competing with an
    /// ASCII fallback that would briefly flash through during resize.
    pub inline_hero_image_active: bool,
    pub scroll: usize,
    /// Index into `entries` of the currently-selected change, if any.
    /// Drives the row-highlight bg so the user can tell at a glance
    /// which entry the editor is showing the diff for.
    pub selected_change: Option<usize>,
    /// Tree 模式下工作区在 CHANGES 列表中选中的目录（与 `selected_change`
    /// 互斥）；切回平铺时折算为该目录下第一个文件。
    pub selected_dir: Option<(ChangeSection, String)>,
    /// Indices of all rows currently selected (multi-select). Always
    /// includes `selected_change` when that is `Some`. Cmd+A populates this
    /// with every entry; a plain click resets it to the single clicked row.
    /// The Stage shortcut (Cmd+S) acts on this set; click on an action icon
    /// still acts on just that row.
    pub multi_selection: BTreeSet<usize>,
    /// Which of the view's Tab stops has the keys (#871): one at a time,
    /// so only one of them ever draws as focused.
    pub keys: KeyStop,
    /// The REPOSITORIES row the keyboard is on while that section has the
    /// keys (#871).
    pub repo_cursor: usize,
    /// The no-repository card's button the keyboard is on (#871), counted
    /// down the card.
    pub card_button: usize,
    /// Status / error line painted below the button after a commit attempt.
    /// Cleared on the next refresh.
    pub commit_feedback: Option<String>,
    pub commit_feedback_is_error: bool,
    /// Hit-test rects for the inline action icons (Discard, Stage) painted
    /// on the selected unstaged row. `None` when no row is selected or the
    /// selected row is already staged. Cleared at the top of each render
    /// and re-populated for the visible selected row.
    pub last_row_actions: Option<RowActionAreas>,
    /// Entries whose row the last frame cut short with `…`; their hover
    /// shows the full path.
    clipped: Vec<usize>,
    /// Hit-test rect for the refresh pill at the right of the SOURCE CONTROL
    /// header row, mirroring the Remote Explorer refresh affordance. Clicking
    /// it forces an immediate, un-debounced git re-scan. Empty when the panel
    /// is in the no-repo state or the header row was clipped.
    pub header_refresh_btn: Rect,
    /// Hit-test rect for the branch name on the branch row. Clicking it
    /// opens the Checkout / Create Branch picker, mirroring VS Code's
    /// clickable status-bar branch indicator. Empty in the no-repo state.
    pub last_branch_area: Rect,
    /// Hit-test rect for the "⋯" actions pill in the header (left of the
    /// refresh pill). Opens the full Source Control actions menu. Empty in
    /// the no-repo state or when the header row is too narrow.
    pub header_more_btn: Rect,
    /// 当前帧 COMMITS 是否搬到编辑区显示（此时侧栏不再画 COMMITS，Tab 焦点
    /// 循环也要跳过这个不在屏幕上的停止点）。由 App 在绘制前设置。
    pub commits_hidden: bool,
    /// CHANGES 标题行右侧“上一个文件”的命中区域（F2 同效）。空表示当前帧
    /// 没有绘制该按钮（列表为空或面板太窄）。
    pub changes_prev_btn: Rect,
    /// CHANGES 标题行右侧“下一个文件”的命中区域（F3 同效）。
    pub changes_next_btn: Rect,
    /// CHANGES 标题行右侧“平铺 / tree 显示方式切换”图标的命中区域（列表
    /// 焦点按 `t` 同效）。
    pub changes_view_btn: Rect,
}

impl SourceControlPanel {
    pub fn new() -> Self {
        Self {
            message: String::new(),
            message_cursor: 0,
            message_scroll: 0,
            message_line_scroll: 0,
            message_scroll_detached: false,
            status: GitStatus::default(),
            status_known: false,
            seeded_message: None,
            entries: Vec::new(),
            detail: None,
            detail_selected: None,
            detail_selected_dir: None,
            detail_scroll: 0,
            detail_changes_collapsed: false,
            detail_message_scroll: 0,
            detail_message_rows: None,
            detail_close_area: Rect::default(),
            detail_request: 0,
            repositories: Vec::new(),
            repo_row_areas: Vec::new(),
            last_area: Rect::default(),
            last_inner: Rect::default(),
            last_input_area: Rect::default(),
            message_rows: None,
            max_message_rows: MESSAGE_MIN_ROWS,
            commit_collapsed: false,
            commit_header_area: Rect::default(),
            last_message_splitter: Rect::default(),
            collapsed_sections: BTreeSet::new(),
            changes_view: ChangesListView::Flat,
            collapsed_change_dirs: BTreeSet::new(),
            last_button_area: Rect::default(),
            last_commit_caret_area: Rect::default(),
            last_list_area: Rect::default(),
            last_scrollbar: Rect::default(),
            last_init_repo_button_area: Rect::default(),
            nested_repos: Vec::new(),
            nested_repo_button_areas: Vec::new(),
            last_hero_area: Rect::default(),
            inline_hero_image_active: false,
            scroll: 0,
            selected_change: None,
            selected_dir: None,
            multi_selection: BTreeSet::new(),
            keys: KeyStop::Message,
            repo_cursor: 0,
            card_button: 0,
            commit_feedback: None,
            commit_feedback_is_error: false,
            last_row_actions: None,
            clipped: Vec::new(),
            header_refresh_btn: Rect::default(),
            last_branch_area: Rect::default(),
            header_more_btn: Rect::default(),
            commits_hidden: false,
            changes_prev_btn: Rect::default(),
            changes_next_btn: Rect::default(),
            changes_view_btn: Rect::default(),
        }
    }
}

impl Default for SourceControlPanel {
    fn default() -> Self {
        Self::new()
    }
}

/// Rows of the Source Control strip kept above the COMMITS graph when the
/// graph is pinned at its tallest by dragging its top edge.
pub const SCM_STRIP_MIN_HEIGHT: u16 = 6;

#[cfg(test)]
mod tests;
