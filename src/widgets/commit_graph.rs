//! The Source Control COMMITS section: a repo-wide commit graph with
//! box-drawing lane rails (the tig / lazygit idiom, VS Code's built-in Source
//! Control Graph). The rows are fetched off-thread by the app via
//! [`crate::git::commit_graph`], laid out into rails by [`crate::git::layout_graph`] (pure,
//! so it runs on the fetch thread), and handed here with [`set_rows`]; clicking
//! a row opens that commit's read-only history detail in the Source Control
//! panel (CHANGES + COMMIT), or compares two commits in the same detail view.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Paragraph, Widget},
};

use crate::git::GraphCommit;
use crate::git::GraphRow;
use crate::widgets::scrollbar;
use crate::widgets::view_cx::ViewCx;

const COLOR_DIM: Color = Color::Rgb(0x60, 0x68, 0x78);
const COLOR_SUMMARY: Color = Color::Rgb(0xCC, 0xCC, 0xCC);
const COLOR_TAG: Color = Color::Rgb(0xEB, 0xCB, 0x8B);
/// 比较基准/对象的次级高亮底色（普通 boxed 主题）。
const COLOR_COMPARE_BG: Color = Color::Rgb(0x33, 0x2B, 0x45);
/// 比较基准左侧色条的颜色。
const COLOR_COMPARE_ANCHOR: Color = Color::Rgb(0x5F, 0xB4, 0xB4);
/// 比较对象左侧色条的颜色。
const COLOR_COMPARE_PEER: Color = Color::Rgb(0xD0, 0x87, 0x70);
/// COMMITS 标题行分支过滤入口的图标：用通用单宽字符 `¥`，避免 Nerd Font
/// 私有区 codicon 在缺少对应字体的终端里退化成 `Y`。
const FILTER_ICON: char = '¥';
/// 未过滤（显示所有分支）时标题行紧随过滤图标显示的摘要。
const ALL_BRANCHES_SUMMARY: &str = "$ All Branches";

/// Left indent matching the tree's `Borders::ALL` inset, like TIMELINE.
const CONTENT_INDENT: u16 = 1;

/// Lane colours, cycled by lane index — the same idea as VS Code's
/// `scmGraph.historyItemRefColor` rotation.
const LANE_COLORS: &[Color] = &[
    Color::Rgb(0x4E, 0x9A, 0xFF),
    Color::Rgb(0x8C, 0xC2, 0x65),
    Color::Rgb(0xEB, 0xCB, 0x8B),
    Color::Rgb(0xB4, 0x8E, 0xAD),
    Color::Rgb(0x5F, 0xB4, 0xB4),
    Color::Rgb(0xD0, 0x87, 0x70),
];

pub fn lane_color(lane: usize) -> Color {
    LANE_COLORS[lane % LANE_COLORS.len()]
}

/// COMMITS 列表的滚动模式，用来区分 j/k 导航的居中留白与普通滚动。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollMode {
    /// 普通状态：`scroll` 不超过正常最大滚动（最后一行贴底）。
    Normal,
    /// j/k 导航选中居中：每次绘制都按当前可见高度把选中行固定在垂直中央
    /// （终端尺寸变化时同样保持居中），允许越过正常末尾在下方留白。
    Centered,
    /// 用户从居中位置手动滚入尾部留白区：允许在留白区上下回滚，但不强制
    /// 把选中行拉回中央；回到正常滚动范围后转为 `Normal`。
    TailPadded,
}

pub struct CommitGraphPanel {
    pub collapsed: bool,
    /// Height the user dragged the COMMITS top edge to. `None` sizes the
    /// section to its rows, capped at half the strip; a pinned height wins
    /// over that cap (the strip keeps room above it), and the mouse drag on
    /// the top border sets it.
    pub pinned_height: Option<u16>,
    rows: Vec<GraphRow>,
    /// `true` once a fetch (even an empty one) has landed, so the panel can
    /// show "No commits" instead of spinning on "Loading".
    loaded: bool,
    scroll: usize,
    scroll_mode: ScrollMode,
    /// COMMITS has the keys (#871): set before each draw from Source
    /// Control's key stop, which holds it. Its selected row then shows the
    /// focused band.
    pub has_keys: bool,
    /// The row the keyboard or a click picked, kept on screen and kept
    /// across a refresh by its commit.
    selected: Option<usize>,
    /// 比较基准：Select for Compare 或 Ctrl+点击 的第一个 commit。
    compare_anchor: Option<usize>,
    /// 本次比较的另一端：Ctrl+点击 的第二个 commit 或 Compare with Selected 的对象。
    compare_peer: Option<usize>,
    /// 比较上下文版本：用户改变选择、比较基准、比较高亮或清空图时递增；
    /// 异步比较回调据此判断请求是否已过期，不再写回高亮。
    compare_epoch: u64,

    /// 分支过滤生效时显示的已选分支名（按分支列表从新到旧排序）；空列表
    /// 表示没有过滤或一个都没选。
    filter_names: Vec<String>,
    /// 是否启用了分支过滤（即使一个分支都没选也为 true）。
    filter_active: bool,
    /// 分支过滤入口（蓝底图标与已选摘要）的命中区域。
    pub filter_area: Rect,
    /// 齿轮设置按钮的命中区域。
    pub settings_area: Rect,
    pub last_area: Rect,
    pub last_scrollbar: Rect,
    last_header_row: u16,
    last_header_x: u16,
    last_header_w: u16,
    first_row_y: u16,
    visible_rows: u16,
    viewport_rows: u16,
}

impl CommitGraphPanel {
    pub fn new() -> Self {
        Self {
            // Expanded by default: the graph is the section's whole point,
            // like VS Code shipping its Source Control Graph visible.
            collapsed: false,
            pinned_height: None,
            rows: Vec::new(),
            loaded: false,
            scroll: 0,
            scroll_mode: ScrollMode::Normal,
            has_keys: false,
            selected: None,
            compare_anchor: None,
            compare_peer: None,
            compare_epoch: 0,
            filter_names: Vec::new(),
            filter_active: false,
            filter_area: Rect::default(),
            settings_area: Rect::default(),
            last_area: Rect::default(),
            last_scrollbar: Rect::default(),
            last_header_row: 0,
            last_header_x: 0,
            last_header_w: 0,
            first_row_y: 0,
            visible_rows: 0,
            viewport_rows: 0,
        }
    }

    /// Apply a fetched, laid-out graph. Keeps the scroll position when the
    /// newest commit is unchanged (a background refresh), resets it otherwise.
    pub fn set_rows(&mut self, rows: Vec<GraphRow>) {
        let same_tip = match (rows.first(), self.rows.first()) {
            (Some(a), Some(b)) => a.commit.hash == b.commit.hash,
            _ => false,
        };
        let picked = self.selected_commit().map(|c| c.hash.clone());
        let anchor = self.compare_anchor().map(|c| c.hash.clone());
        let peer = self.compare_peer().map(|c| c.hash.clone());
        self.rows = rows;
        self.loaded = true;
        if !same_tip {
            self.scroll = 0;
            self.scroll_mode = ScrollMode::Normal;
        }
        // The picked commit stays picked where it went; a row that left
        // the history (a reset, a rebase) leaves nothing picked. 比较的
        // 两端同样按 hash 重新定位，离开新图的端清空。
        self.selected =
            picked.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
        self.compare_anchor =
            anchor.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
        self.compare_peer =
            peer.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
    }

    /// The history row of the commit the keyboard or a click picked.
    pub fn selected_row(&self) -> Option<usize> {
        self.selected
    }

    /// The commit the keyboard or a click picked.
    pub fn selected_commit(&self) -> Option<&GraphCommit> {
        self.selected
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 当前比较基准。
    pub fn compare_anchor(&self) -> Option<&GraphCommit> {
        self.compare_anchor
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 当前比较对象。
    pub fn compare_peer(&self) -> Option<&GraphCommit> {
        self.compare_peer
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 比较上下文版本号；异步比较请求在发起时记录它，回调落盘前核对。
    pub fn compare_epoch(&self) -> u64 {
        self.compare_epoch
    }

    fn bump_compare_epoch(&mut self) {
        self.compare_epoch = self.compare_epoch.wrapping_add(1);
    }

    fn row_of_hash(&self, hash: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.commit.hash == hash)
    }

    /// 设置比较基准并清掉旧比较对象；hash 不在图中则清空基准。
    pub fn set_compare_anchor(&mut self, hash: &str) {
        self.compare_anchor = self.row_of_hash(hash);
        self.compare_peer = None;
        self.bump_compare_epoch();
    }

    /// 同时设置比较的两端（Ctrl+点击 / Compare with Selected）；找不到的
    /// hash 对应端为空。
    pub fn set_compare_pair(&mut self, anchor: &str, peer: &str) {
        self.compare_anchor = self.row_of_hash(anchor);
        self.compare_peer = self.row_of_hash(peer);
        self.bump_compare_epoch();
    }

    /// 清除比较基准与比较对象高亮（Unselect for Compare）；不改变选中行，
    /// 并递增比较版本使加载中的请求过期。
    pub fn clear_compare(&mut self) {
        self.compare_anchor = None;
        self.compare_peer = None;
        self.bump_compare_epoch();
    }

    /// Pick row `index` (clamped to the history) and scroll it on screen.
    /// 普通选择会清掉本次比较的另一端，但保留比较基准。
    pub fn select(&mut self, index: usize) {
        self.compare_peer = None;
        self.bump_compare_epoch();
        // 普通选择回到正常滚动范围，退出 j/k 导航留下的尾部署中留白。
        self.scroll = self.scroll.min(self.max_scroll());
        self.scroll_mode = ScrollMode::Normal;
        let Some(last) = self.rows.len().checked_sub(1) else {
            self.selected = None;
            return;
        };
        let index = index.min(last);
        self.selected = Some(index);
        let page = self.page();
        if index < self.scroll {
            self.scroll = index;
        } else if index >= self.scroll + page {
            self.scroll = index + 1 - page;
        }
    }

    /// 选中 `index` 并让该行固定在 COMMITS 可见区垂直中央；靠近历史末尾时
    /// 允许滚动越过正常末尾，在下方留白，仍把选中行放在窗口中间（j/k 分支
    /// 导航用）。
    pub fn select_centered(&mut self, index: usize) {
        self.select(index);
        let Some(selected) = self.selected else {
            return;
        };
        let view = usize::from(self.viewport_rows.max(1));
        self.scroll = selected.saturating_sub(view / 2);
        self.scroll_mode = ScrollMode::Centered;
    }

    /// Move the pick `delta` rows, from the first row when nothing is picked.
    pub fn move_selection(&mut self, delta: isize) {
        let to = match self.selected {
            None => 0,
            Some(from) => from.saturating_add_signed(delta),
        };
        self.select(to);
    }

    /// How many rows one page moves: the rows the body last showed.
    pub fn page(&self) -> usize {
        usize::from(self.viewport_rows.max(1))
    }

    /// How many commits the history holds.
    pub fn commit_count(&self) -> usize {
        self.rows.len()
    }

    /// The last history row.
    pub fn last_row(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }

    /// The history row drawn at `y`, if any.
    pub fn row_index_at(&self, y: u16) -> Option<usize> {
        if self.collapsed || self.visible_rows == 0 || y < self.first_row_y {
            return None;
        }
        let offset = usize::from(y - self.first_row_y);
        (offset < usize::from(self.visible_rows)).then_some(self.scroll + offset)
    }

    /// Whether a fetched graph has landed since the last [`Self::clear`]
    /// (false = the section still says "Loading").
    #[cfg(test)]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.loaded = false;
        self.scroll = 0;
        self.scroll_mode = ScrollMode::Normal;
        self.selected = None;
        self.filter_names.clear();
        self.filter_active = false;
        self.clear_compare();
    }

    /// App 在分支过滤/切换仓库后同步标题行状态：`active` 为真时显示已选分支
    /// 名摘要（即使一个都没选），未过滤时只显示蓝底的分支图标。
    pub fn set_filter_state(&mut self, active: bool, names: Vec<String>) {
        self.filter_active = active;
        self.filter_names = names;
    }

    pub fn filter_active(&self) -> bool {
        self.filter_active
    }

    pub fn filter_names(&self) -> &[String] {
        &self.filter_names
    }

    /// 点击是否落在分支过滤入口上（图标或已选分支名摘要）。
    pub fn click_filter_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.filter_area, Some((x, y)))
    }

    /// 点击是否落在 COMMITS 标题行的齿轮设置按钮上。
    pub fn click_settings_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.settings_area, Some((x, y)))
    }

    pub fn toggle_collapse(&mut self) {
        self.collapsed = !self.collapsed;
    }

    pub fn scroll_down(&mut self, n: usize) {
        let max = self.max_scroll();
        let cap = if self.scroll_mode == ScrollMode::Normal {
            max
        } else {
            // 居中/尾部留白时允许向下滚回留白上限（选中行居中位置），普通
            // 到底状态仍以正常最大滚动为上限，不会滚出空白。
            max.max(self.center_scroll_cap())
        };
        if self.scroll >= cap {
            return;
        }
        self.scroll = (self.scroll + n).min(cap);
        self.normalize_scroll_mode_after_manual_scroll();
    }

    pub fn scroll_up(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        self.scroll = self.scroll.saturating_sub(n);
        self.normalize_scroll_mode_after_manual_scroll();
    }

    fn max_scroll(&self) -> usize {
        self.rows
            .len()
            .saturating_sub(self.viewport_rows.max(1) as usize)
    }

    /// 让选中行位于可见区垂直中央的滚动位置；顶部历史不足半屏时夹到 0。
    fn center_scroll_cap(&self) -> usize {
        let view = usize::from(self.viewport_rows.max(1));
        self.selected
            .map(|selected| selected.saturating_sub(view / 2))
            .unwrap_or(0)
    }

    /// 手动滚动后更新模式：尾部留白中保持 `TailPadded` 以允许回滚，回到
    /// 正常滚动范围则回到 `Normal`；`Centered` 一旦被用户滚动打破即退出。
    fn normalize_scroll_mode_after_manual_scroll(&mut self) {
        if self.scroll_mode == ScrollMode::Normal {
            return;
        }
        self.scroll_mode = if self.scroll > self.max_scroll() {
            ScrollMode::TailPadded
        } else {
            ScrollMode::Normal
        };
    }

    pub fn scroll_to_bar_y(&mut self, y: u16) -> bool {
        let Some(metrics) = scrollbar::vertical_metrics(
            self.last_scrollbar,
            self.rows.len(),
            self.viewport_rows as usize,
            self.scroll,
        ) else {
            return false;
        };
        let target = scrollbar::scroll_for_y(metrics, y);
        let moved = target != self.scroll;
        self.scroll = target;
        self.scroll_mode = ScrollMode::Normal;
        moved
    }

    /// Collapsed is the header + top separator; expanded adds one row per
    /// commit, capped at half the Source Control strip so the change list
    /// above always keeps room. A height the user dragged the top edge to
    /// wins over the content and the half cap, still bounded by `available`.
    pub fn desired_height(&self, available: u16) -> u16 {
        const BORDER: u16 = 1;
        if available == 0 {
            return 0;
        }
        let header = 1u16;
        let floor = header + BORDER;
        if self.collapsed {
            return floor.min(available);
        }
        if let Some(h) = self.pinned_height {
            return h.clamp(floor.min(available), available);
        }
        let content = (self.rows.len() as u16).max(1);
        let half = (available / 2).max(floor);
        (header + content + BORDER).min(half)
    }

    pub fn hit_header(&self, x: u16, y: u16) -> bool {
        y == self.last_header_row
            && x >= self.last_header_x
            && x < self.last_header_x.saturating_add(self.last_header_w)
    }

    /// Map a click row to the commit it lands on.
    pub fn commit_at(&self, y: u16) -> Option<&GraphCommit> {
        self.row_index_at(y)
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 当前选中提交沿图谱分支相邻的候选：`older` 为 true 时朝较早方向
    /// （父提交），否则朝较新方向（子提交）。返回按图谱 lane 从左到右排列、
    /// 且只包含当前图中存在的提交；同提交重复出现只保留一次。
    pub fn adjacent_commits(&self, older: bool) -> Vec<CommitNavTarget> {
        let Some(current_row) = self.selected else {
            return Vec::new();
        };
        let Some(current) = self.rows.get(current_row) else {
            return Vec::new();
        };
        let mut targets: Vec<CommitNavTarget> = Vec::new();
        if older {
            for (idx, parent_hash) in current.commit.parents.iter().enumerate() {
                let Some(parent_row) = self.rows.iter().find(|r| &r.commit.hash == parent_hash)
                else {
                    continue;
                };
                if targets
                    .iter()
                    .any(|t: &CommitNavTarget| t.commit.hash == parent_row.commit.hash)
                {
                    continue;
                }
                targets.push(CommitNavTarget {
                    commit: parent_row.commit.clone(),
                    lane: current
                        .parent_lanes
                        .get(idx)
                        .copied()
                        .unwrap_or(current.node_lane),
                    is_first_parent: idx == 0,
                });
            }
        } else {
            for row in &self.rows {
                if !row.commit.parents.iter().any(|p| p == &current.commit.hash) {
                    continue;
                }
                if targets
                    .iter()
                    .any(|t: &CommitNavTarget| t.commit.hash == row.commit.hash)
                {
                    continue;
                }
                targets.push(CommitNavTarget {
                    commit: row.commit.clone(),
                    lane: row.node_lane,
                    is_first_parent: false,
                });
            }
        }
        targets.sort_by_key(|t| t.lane);
        targets
    }

    /// 按 hash 选中提交并居中显示；hash 不在当前图中时保持原选择并返回
    /// false。
    pub fn select_hash_centered(&mut self, hash: &str) -> bool {
        let Some(index) = self.row_of_hash(hash) else {
            return false;
        };
        self.select_centered(index);
        true
    }

    /// 测试用：当前滚动顶部对应的图行下标。
    #[cfg(test)]
    pub fn scroll_offset(&self) -> usize {
        self.scroll
    }
}

/// COMMITS 图沿分支方向跳转的一个候选目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitNavTarget {
    pub commit: GraphCommit,
    /// 候选分支在 COMMITS 图中的 lane，用于按显示顺序排序和取同一颜色。
    pub lane: usize,
    /// 是否为当前 merge 提交的主父（`commit.parents[0]`）。
    pub is_first_parent: bool,
}

impl Default for CommitGraphPanel {
    fn default() -> Self {
        Self::new()
    }
}

/// Strip a decoration down to its badge text: `HEAD -> main` reads `main`,
/// `tag: v1.0` reads `v1.0`. Returns the text plus whether it is a tag and
/// whether it is the HEAD ref.
pub(crate) fn badge_of(decoration: &str) -> (&str, bool, bool) {
    if let Some(name) = decoration.strip_prefix("HEAD -> ") {
        (name, false, true)
    } else if let Some(name) = decoration.strip_prefix("tag: ") {
        (name, true, false)
    } else {
        (decoration, false, false)
    }
}

impl CommitGraphPanel {
    /// 在 COMMITS 标题行上绘制两个入口：紧跟标题的分支过滤图标（`¥`）与
    /// 摘要（未过滤显示 `$ All Branches`，过滤生效时显示已选分支名并蓝底
    /// 高亮），以及最右侧的齿轮设置按钮。
    fn paint_header_buttons(&mut self, cx: &ViewCx, row: Rect, buf: &mut Buffer) {
        self.filter_area = Rect::default();
        self.settings_area = Rect::default();
        if row.width < 8 {
            return;
        }
        let right = row.x.saturating_add(row.width);
        let gear_x = right.saturating_sub(2);
        if gear_x <= row.x {
            return;
        }
        // “▾ COMMITS” 占 9 列（箭头 1 + 空格 1 + 标签 7），再空一格放图标。
        let title_w = 2u16 + unicode_width::UnicodeWidthStr::width("COMMITS") as u16;
        let icon_x = row.x.saturating_add(title_w).saturating_add(1);
        if icon_x >= gear_x {
            return;
        }
        let gear_rect = Rect {
            x: gear_x,
            y: row.y,
            width: 1,
            height: 1,
        };
        self.settings_area = gear_rect;
        let gear_hovered = crate::widgets::hover::contains(gear_rect, cx.pointer);
        crate::widgets::header_pill::render(
            buf,
            gear_x,
            row.y,
            crate::icons::ACTIVITY_SETTINGS,
            cx.theme,
            gear_hovered,
        );

        let active = self.filter_active;
        let joined = if active {
            if self.filter_names.is_empty() {
                "(none)".to_string()
            } else {
                crate::widgets::commit_filter::join_branch_names(&self.filter_names)
            }
        } else {
            ALL_BRANCHES_SUMMARY.to_string()
        };
        let summary_x = icon_x.saturating_add(2);
        let avail = usize::from(gear_x.saturating_sub(1).saturating_sub(summary_x));
        let summary_text = if avail >= 2 {
            crate::widgets::commit_filter::ellipsize(&joined, avail)
        } else {
            String::new()
        };
        // 过滤入口热区从图标延伸到齿轮左侧整段：点击/悬浮摘要、空白都能
        // 打开分支过滤，避免只有图标一格可点、点到旁边空白就误触 COMMITS
        // 折叠。
        self.filter_area = Rect {
            x: icon_x,
            y: row.y,
            width: gear_x.saturating_sub(icon_x).max(1),
            height: 1,
        };
        let hovered = crate::widgets::hover::contains(self.filter_area, cx.pointer);
        if active {
            // 蓝色方块中的过滤图标，与图 1 的高亮样式一致。
            let style = Style::default()
                .bg(cx.theme.accent())
                .fg(cx.theme.accent_contrast_fg())
                .add_modifier(Modifier::BOLD);
            let mut icon_buf = [0u8; 4];
            buf.set_string(icon_x, row.y, FILTER_ICON.encode_utf8(&mut icon_buf), style);
        } else {
            crate::widgets::header_pill::render(buf, icon_x, row.y, FILTER_ICON, cx.theme, hovered);
        }
        if !summary_text.is_empty() {
            let summary_style = if active {
                Style::default().fg(cx.theme.accent())
            } else {
                Style::default().fg(cx.theme.ui(COLOR_SUMMARY))
            };
            buf.set_stringn(
                summary_x,
                row.y,
                &summary_text,
                usize::from(avail),
                summary_style,
            );
        }
    }

    /// Draw the view into `area` with this frame's [`ViewCx`].
    pub fn draw(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        // A folded COMMITS on a layered-surface theme is a bare header row:
        // no top hairline or inset row, so the frame can dock it on the SCM
        // strip's bottom padding row at the panel's last row. Boxed themes
        // keep the bordered header row.
        let bare_folded = self.collapsed && crate::theme::tones(cx.theme).is_some();
        let inner = if bare_folded {
            area
        } else {
            let block = crate::widgets::surface::section_block(
                cx.theme,
                Borders::TOP,
                Style::default().fg(cx.theme.ui(COLOR_DIM)),
            );
            let inner = block.inner(area);
            block.render(area, buf);
            inner
        };
        self.last_area = area;
        self.last_scrollbar = Rect::default();
        self.filter_area = Rect::default();
        self.settings_area = Rect::default();
        self.visible_rows = 0;
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let inner = Rect {
            x: inner.x + CONTENT_INDENT.min(inner.width),
            width: inner.width.saturating_sub(CONTENT_INDENT),
            ..inner
        };

        let header_y = inner.y;
        let header_row = Rect {
            x: inner.x,
            y: header_y,
            width: inner.width,
            height: 1,
        };
        crate::widgets::surface::paint_section_header(
            buf,
            header_row,
            cx.theme,
            !self.collapsed,
            "COMMITS",
            Vec::new(),
            // With the keys but no row to pick, the header shows them.
            crate::widgets::hover::contains(header_row, cx.pointer)
                || (self.has_keys && (self.collapsed || self.rows.is_empty())),
        );
        self.last_header_row = header_y;
        self.last_header_x = inner.x;
        self.last_header_w = inner.width;
        self.paint_header_buttons(cx, header_row, buf);

        if self.collapsed || inner.height < 2 {
            return;
        }

        let body_y = header_y + 1;
        let body_h = inner.height - 1;
        self.first_row_y = body_y;
        self.viewport_rows = body_h;

        if self.rows.is_empty() {
            let msg = if self.loaded { "No commits" } else { "Loading" };
            Paragraph::new(Line::from(Span::styled(
                msg,
                Style::default().fg(cx.theme.ui(COLOR_DIM)),
            )))
            .render(
                Rect {
                    x: inner.x,
                    y: body_y,
                    width: inner.width,
                    height: 1,
                },
                buf,
            );
            return;
        }

        let max = self.max_scroll();
        match self.scroll_mode {
            ScrollMode::Centered => {
                if self.selected.is_some() {
                    // j/k 居中：按当前可见高度重新计算，终端尺寸变化后仍把
                    // 选中行保持在窗口中央（尾部下方留白）。
                    self.scroll = self.center_scroll_cap();
                } else {
                    self.scroll_mode = ScrollMode::Normal;
                    self.scroll = self.scroll.min(max);
                }
            }
            ScrollMode::TailPadded => {
                let cap = max.max(self.center_scroll_cap());
                self.scroll = self.scroll.min(cap);
                if self.scroll <= max {
                    self.scroll_mode = ScrollMode::Normal;
                }
            }
            ScrollMode::Normal => {
                // 普通状态始终夹回正常最大滚动，终端变高后不会残留之前的
                // 贴底位置或 j/k 留白偏移。
                self.scroll = self.scroll.min(max);
            }
        }
        let bar = scrollbar::vertical_metrics(
            Rect {
                x: inner.x + inner.width.saturating_sub(1),
                y: body_y,
                width: 1,
                height: body_h,
            },
            self.rows.len(),
            body_h as usize,
            self.scroll,
        );
        let content_w = inner.width.saturating_sub(u16::from(bar.is_some()));

        let visible = (body_h as usize).min(self.rows.len().saturating_sub(self.scroll));
        self.visible_rows = visible as u16;
        // Rails align across rows: pad every row's rail run to the widest
        // visible one so subjects start in one column.
        let rail_w = self
            .rows
            .iter()
            .skip(self.scroll)
            .take(visible)
            .map(|r| r.cells.len())
            .max()
            .unwrap_or(1);

        let tones = crate::theme::tones(cx.theme);
        let compare_bg = match tones {
            // card 主题在侧栏底色上混一点紫调，和强调色选中的底色区分开。
            Some(t) => crate::gradient::rgb_color(crate::gradient::lerp_rgb(
                t.chrome,
                (0xB4, 0x8E, 0xAD),
                0.20,
            )),
            None => cx.theme.ui(COLOR_COMPARE_BG),
        };
        let anchor_mark = cx.theme.ui(COLOR_COMPARE_ANCHOR);
        let peer_mark = cx.theme.ui(COLOR_COMPARE_PEER);

        for row in 0..visible {
            let index = self.scroll + row;
            let graph_row = &self.rows[index];
            let y = body_y + row as u16;
            let row_rect = Rect {
                x: inner.x,
                y,
                width: content_w,
                height: 1,
            };
            // The picked row: the change list's selected-row anatomy, the
            // band (greyed while COMMITS has not the keys) on a card, the
            // list blue on a plain panel.
            let picked = self.selected == Some(index);
            // 比较基准/对象的左侧色条；基准优先，避免异常重叠状态。
            let compare_mark = if self.compare_anchor == Some(index) {
                Some(anchor_mark)
            } else if self.compare_peer == Some(index) {
                Some(peer_mark)
            } else {
                None
            };
            if picked {
                match tones {
                    Some(t) => crate::widgets::surface::paint_selected_row(
                        buf,
                        Rect {
                            x: area.x,
                            width: row_rect.right().saturating_sub(area.x),
                            ..row_rect
                        },
                        t,
                        t.chrome,
                        cx.focused && self.has_keys,
                    ),
                    None => buf.set_style(
                        row_rect,
                        Style::default().bg(cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78))),
                    ),
                }
            } else if compare_mark.is_some() {
                // 非选中但参与比较的行：次级底色铺到行首缩进列。
                buf.set_style(
                    Rect {
                        x: area.x,
                        width: row_rect.right().saturating_sub(area.x),
                        ..row_rect
                    },
                    Style::default().bg(compare_bg),
                );
            } else if let Some(bg) =
                crate::widgets::hover::row_hover_bg(row_rect, cx.pointer, cx.theme)
            {
                buf.set_style(row_rect, Style::default().bg(bg));
            }
            if let Some(mark) = compare_mark {
                let cell = &mut buf[(area.x, y)];
                cell.set_symbol(crate::widgets::surface::ROW_BAR);
                cell.set_fg(mark);
            }
            let mut spans: Vec<Span> = Vec::new();
            for &(ch, lane) in &graph_row.cells {
                spans.push(Span::styled(
                    ch.to_string(),
                    Style::default().fg(lane_color(lane)),
                ));
            }
            for _ in graph_row.cells.len()..rail_w + 1 {
                spans.push(Span::raw(" "));
            }
            for decoration in &graph_row.commit.refs {
                let (name, is_tag, is_head) = badge_of(decoration);
                let color = if is_tag {
                    cx.theme.ui(COLOR_TAG)
                } else {
                    cx.theme.accent()
                };
                let mut style = Style::default().fg(color);
                if is_head {
                    style = style.add_modifier(Modifier::BOLD);
                }
                spans.push(Span::styled(format!("\u{f126} {name} "), style));
            }
            spans.push(Span::styled(
                graph_row.commit.summary.clone(),
                Style::default().fg(cx.theme.ui(COLOR_SUMMARY)),
            ));
            // Right-aligned dim age, clipped away first when width is tight.
            let age = crate::git::humanize_age(graph_row.commit.age_secs);
            let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
            let age_cols = age.chars().count() + 1;
            if used + age_cols < content_w as usize {
                let pad = content_w as usize - used - age_cols;
                spans.push(Span::raw(" ".repeat(pad)));
                spans.push(Span::styled(
                    age,
                    Style::default().fg(cx.theme.ui(COLOR_DIM)),
                ));
            }
            Paragraph::new(Line::from(spans)).render(row_rect, buf);
        }

        if let Some(metrics) = bar {
            self.last_scrollbar = metrics.area;
            scrollbar::render_vertical_on_chrome(buf, metrics, cx.focused, cx.theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::layout_graph;

    fn commit(hash: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit {
            hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: Vec::new(),
            summary: format!("commit {hash}"),
            author: "vitali87".to_string(),
            age_secs: 3600,
        }
    }

    #[test]
    fn badge_of_strips_head_and_tag_prefixes() {
        assert_eq!(badge_of("HEAD -> main"), ("main", false, true));
        assert_eq!(badge_of("tag: v0.1.0"), ("v0.1.0", true, false));
        assert_eq!(badge_of("origin/main"), ("origin/main", false, false));
    }

    #[test]
    fn panel_renders_header_rails_summary_and_refs() {
        let mut p = CommitGraphPanel::new();
        let mut c = commit("abc1234", &[]);
        c.refs = vec!["HEAD -> main".to_string()];
        c.summary = "feat: first".to_string();
        p.set_rows(layout_graph(vec![c]));
        let area = Rect {
            x: 0,
            y: 0,
            width: 44,
            height: 6,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        let mut text = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                text.push_str(buf[(x, y)].symbol());
            }
            text.push('\n');
        }
        assert!(text.contains("COMMITS"), "got:\n{text}");
        assert!(text.contains('●'), "got:\n{text}");
        assert!(text.contains("feat: first"), "got:\n{text}");
        assert!(text.contains("main"), "got:\n{text}");
        assert!(text.contains("hour"), "got:\n{text}");
        // Click mapping: header row is not a commit, the first body row is.
        assert!(p.commit_at(1).is_none(), "y=1 is the header");
        assert_eq!(
            p.commit_at(2).map(|c| c.short_hash.as_str()),
            Some("abc1234")
        );
    }

    #[test]
    fn desired_height_honors_a_dragged_pin_and_the_collapsed_floor() {
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![commit("abc1234", &[])]));
        assert_eq!(p.desired_height(40), 3, "header, one row, top border");
        p.pinned_height = Some(12);
        assert_eq!(p.desired_height(40), 12, "the dragged height wins");
        assert_eq!(p.desired_height(8), 8, "bounded by the available strip");
        p.collapsed = true;
        assert_eq!(
            p.desired_height(40),
            2,
            "collapsed stays header + border, whatever height was pinned"
        );
    }

    #[test]
    fn folded_header_is_bare_on_surfaces_and_bordered_on_boxed_themes() {
        let mut p = CommitGraphPanel::new();
        p.collapsed = true;

        // Layered surfaces: a one-row bare header with no top hairline row.
        let area = Rect {
            x: 0,
            y: 0,
            width: 24,
            height: 1,
        };
        let mut buf = Buffer::empty(area);
        let cx = ViewCx {
            theme: crate::theme::Theme::default_theme(),
            ..ViewCx::default()
        };
        p.draw(&cx, area, &mut buf);
        let text: String = (0..area.width).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(text.contains("COMMITS"), "got {text:?}");
        assert_eq!(p.last_header_row, 0, "folded header has no row above it");
        assert_eq!(p.last_area, area);

        // Boxed themes keep the top rule row above the header.
        let area = Rect {
            x: 0,
            y: 0,
            width: 24,
            height: 2,
        };
        let mut buf = Buffer::empty(area);
        let cx = ViewCx {
            theme: crate::theme::Theme::BLACK,
            ..ViewCx::default()
        };
        p.draw(&cx, area, &mut buf);
        let top: String = (0..area.width).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(top.contains('\u{2500}'), "top rule row: {top:?}");
        assert_eq!(p.last_header_row, 1, "boxed keeps its top rule row");
    }

    /// 随主题绘制面板并返回缓冲区，便于检查行样式与色条。
    fn paint_panel(
        p: &mut CommitGraphPanel,
        theme: crate::theme::Theme,
        focused: bool,
    ) -> (Rect, Buffer) {
        let area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 8,
        };
        let mut buf = Buffer::empty(area);
        let cx = ViewCx {
            theme,
            focused,
            ..ViewCx::default()
        };
        p.draw(&cx, area, &mut buf);
        (area, buf)
    }

    fn row_y(p: &CommitGraphPanel, area: Rect, index: usize) -> u16 {
        (area.y..area.y + area.height)
            .find(|&y| p.row_index_at(y) == Some(index))
            .unwrap_or_else(|| panic!("row {index} is drawn"))
    }

    #[test]
    fn compare_marks_survive_select_and_refresh_and_clear() {
        let mut p = CommitGraphPanel::new();
        let rows = |order: &[&str]| layout_graph(order.iter().map(|h| commit(h, &[])).collect());
        p.set_rows(rows(&["a", "b", "c"]));
        p.select(0);
        p.set_compare_pair("a", "b");
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer().map(|c| c.hash.as_str()), Some("b"));

        // 键盘移动同样清 peer、保留 anchor。
        p.move_selection(1);
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("b"));
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer(), None, "键盘移动清 peer");

        // 普通选择清 peer、保留 anchor。
        p.set_compare_pair("a", "b");
        p.select(2);
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("c"));
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer(), None);

        // Select for Compare（set_compare_anchor）覆盖基准并清掉旧对象。
        p.set_compare_pair("c", "b");
        assert_eq!(p.compare_peer().map(|c| c.hash.as_str()), Some("b"));
        p.set_compare_anchor("c");
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("c"));
        assert_eq!(p.compare_peer(), None);
        p.set_compare_pair("c", "missing");
        assert_eq!(p.compare_peer(), None, "不在图中的 peer 清空");

        // 刷新后按 hash 重新定位；不存在的端清掉。
        p.set_compare_pair("a", "b");
        p.set_rows(rows(&["c", "b", "a"]));
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer().map(|c| c.hash.as_str()), Some("b"));
        assert_eq!(
            p.selected_commit().map(|c| c.hash.as_str()),
            Some("c"),
            "selected 也随 hash 恢复"
        );
        p.set_rows(rows(&["c", "a"]));
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer(), None, "离开新图的 peer 清空");
        p.set_rows(rows(&["c"]));
        assert_eq!(p.compare_anchor(), None, "离开新图的 anchor 清空");

        // clear() 清空所有状态。
        p.set_rows(rows(&["a", "b"]));
        p.set_compare_pair("a", "b");
        p.clear();
        assert_eq!(p.compare_anchor(), None);
        assert_eq!(p.compare_peer(), None);
        p.set_rows(rows(&["a", "b"]));
        assert_eq!(p.compare_anchor(), None);
        assert_eq!(p.compare_peer(), None);

        // 后台刷新 set_rows 不递增版本；用户改变选择、基准、比较高亮或清空图
        // 都会递增版本，使进行中的异步比较不再写回高亮。
        let before_refresh = p.compare_epoch();
        p.set_rows(rows(&["b", "a"]));
        assert_eq!(
            p.compare_epoch(),
            before_refresh,
            "set_rows 不使进行中的比较过期"
        );
        p.select(0);
        let after_select = p.compare_epoch();
        assert!(after_select > before_refresh);
        p.move_selection(1);
        let after_move = p.compare_epoch();
        assert!(after_move > after_select);
        p.set_compare_anchor("a");
        let after_anchor = p.compare_epoch();
        assert!(after_anchor > after_move);
        p.set_compare_pair("a", "b");
        let after_pair = p.compare_epoch();
        assert!(after_pair > after_anchor);
        p.clear_compare();
        assert_eq!(p.compare_anchor(), None);
        assert_eq!(p.compare_peer(), None);
        assert_eq!(
            p.selected_commit().map(|c| c.hash.as_str()),
            Some("a"),
            "Unselect for Compare 不改选中行"
        );
        let after_unselect = p.compare_epoch();
        assert!(after_unselect > after_pair);
        p.clear();
        assert!(p.compare_epoch() > after_unselect);
    }

    #[test]
    fn compare_rows_highlight_distinctly_on_card_and_boxed_themes() {
        use crate::widgets::surface::ROW_BAR;
        for theme in [
            crate::theme::Theme::default_theme(),
            crate::theme::Theme::BLACK,
        ] {
            let mut p = CommitGraphPanel::new();
            p.set_rows(layout_graph(vec![
                commit("a", &[]),
                commit("b", &[]),
                commit("c", &[]),
                commit("d", &[]),
            ]));
            p.select(0);
            p.set_compare_pair("b", "c");
            let (area, buf) = paint_panel(&mut p, theme, false);
            let y0 = row_y(&p, area, 0);
            let y1 = row_y(&p, area, 1);
            let y2 = row_y(&p, area, 2);
            let y3 = row_y(&p, area, 3);
            // row 0 选中，row 1 基准，row 2 比较对象，row 3 普通。
            let plain_bg = buf[(area.x + 8, y3)].bg;
            let compare_bg = buf[(area.x + 8, y1)].bg;
            assert_eq!(
                compare_bg,
                buf[(area.x + 8, y2)].bg,
                "基准与对象共用次级底色"
            );
            assert_ne!(compare_bg, plain_bg, "比较行底色不同于普通行");
            let selected_bg = buf[(area.x + 8, y0)].bg;
            assert_ne!(selected_bg, plain_bg, "选中底色不同于普通行");
            assert_ne!(selected_bg, compare_bg, "选中底色不同于次级比较底色");
            assert_eq!(buf[(area.x, y1)].symbol(), ROW_BAR, "基准左侧色条");
            assert_eq!(buf[(area.x, y2)].symbol(), ROW_BAR, "比较对象左侧色条");
            assert_eq!(buf[(area.x, y1)].fg, theme.ui(COLOR_COMPARE_ANCHOR));
            assert_eq!(buf[(area.x, y2)].fg, theme.ui(COLOR_COMPARE_PEER));
            assert_ne!(buf[(area.x, y1)].fg, buf[(area.x, y2)].fg);
            assert_ne!(buf[(area.x, y3)].symbol(), ROW_BAR, "普通行没有色条");

            // 选中行同时是基准：保留主选中底色，左侧色条显示基准色。
            let mut focused = CommitGraphPanel::new();
            focused.set_rows(layout_graph(vec![
                commit("a", &[]),
                commit("b", &[]),
                commit("c", &[]),
            ]));
            focused.has_keys = true;
            focused.select(0);
            focused.set_compare_pair("a", "c");
            let (area, buf) = paint_panel(&mut focused, theme, true);
            let y0 = row_y(&focused, area, 0);
            let y2 = row_y(&focused, area, 2);
            assert_eq!(buf[(area.x, y0)].symbol(), ROW_BAR);
            assert_eq!(
                buf[(area.x, y0)].fg,
                theme.ui(COLOR_COMPARE_ANCHOR),
                "选中行保留基准色条"
            );
            assert_eq!(buf[(area.x, y2)].fg, theme.ui(COLOR_COMPARE_PEER));
            assert_ne!(
                buf[(area.x + 8, y0)].bg,
                buf[(area.x + 8, y2)].bg,
                "选中行主底色优先"
            );
        }
    }

    #[test]
    fn refresh_with_same_tip_keeps_scroll() {
        let mut p = CommitGraphPanel::new();
        let many: Vec<GraphCommit> = (0..40)
            .map(|i| commit(&format!("c{i}"), &[&format!("c{}", i + 1)]))
            .collect();
        p.set_rows(layout_graph(many.clone()));
        // Render once so the viewport is known, then scroll.
        let area = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 12,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        p.scroll_down(5);
        assert_eq!(p.scroll, 5);
        p.set_rows(layout_graph(many));
        assert_eq!(p.scroll, 5, "same tip: background refresh keeps place");
        let mut newer = vec![commit("new", &["c0"])];
        newer.extend((0..40).map(|i| commit(&format!("c{i}"), &[&format!("c{}", i + 1)])));
        p.set_rows(layout_graph(newer));
        assert_eq!(p.scroll, 0, "a new tip resets to the newest commit");
    }

    fn line_symbols(buf: &Buffer, y: u16, width: u16) -> String {
        (0..width).map(|x| buf[(x, y)].symbol()).collect()
    }

    /// COMMITS 标题行：未过滤（显示所有分支）时紧跟标题显示 `¥ $ All Branches`，
    /// 过滤生效时 `¥` 蓝底高亮并紧跟显示按可用宽度截断（以 `…` 结尾、不带
    /// 数量）的分支名摘要，最右是齿轮设置按钮；过滤命中区从图标延伸到齿轮
    /// 左侧整段（含摘要与空白），齿轮命中区只覆盖齿轮一格。
    #[test]
    fn header_filter_summary_settings_button_and_hit_areas() {
        let theme = crate::theme::Theme::default_theme();
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![commit("a", &[]), commit("b", &[])]));
        let area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 8,
        };
        let cx = |pointer| ViewCx {
            theme,
            pointer,
            ..ViewCx::default()
        };

        let mut buf = Buffer::empty(area);
        p.draw(&cx(None), area, &mut buf);
        assert!(!p.filter_active());
        assert!(p.filter_names().is_empty());
        assert_eq!(
            p.filter_area.width,
            p.settings_area.x - p.filter_area.x,
            "未过滤时热区从图标延伸到齿轮左侧整段空白"
        );
        assert_eq!(p.filter_area.height, 1);
        assert_eq!(p.settings_area.width, 1);
        assert_eq!(p.settings_area.height, 1);
        assert_eq!(
            p.settings_area.x,
            p.last_header_x + p.last_header_w - 2,
            "齿轮贴标题行最右端"
        );
        assert!(p.filter_area.x < p.settings_area.x);
        let icon_x = p.filter_area.x;
        let icon_y = p.filter_area.y;
        let inactive_icon = buf[(icon_x, icon_y)].clone();
        assert_eq!(inactive_icon.symbol(), "¥");
        assert!(p.click_filter_button(icon_x, icon_y));
        assert!(
            p.click_filter_button(icon_x + 1, icon_y),
            "未过滤时摘要前空格也属于过滤热区"
        );
        assert!(
            p.click_filter_button(p.settings_area.x - 1, icon_y),
            "热区一直延伸到齿轮左侧一格"
        );
        assert!(!p.click_filter_button(p.settings_area.x, p.settings_area.y));
        assert!(p.click_settings_button(p.settings_area.x, p.settings_area.y));
        assert!(!p.click_settings_button(icon_x, icon_y));
        let header_line = line_symbols(&buf, icon_y, area.width);
        assert!(header_line.contains("COMMITS"), "got: {header_line:?}");
        assert!(
            header_line.contains("$ All Branches"),
            "未过滤时应显示 $ All Branches：{header_line:?}"
        );
        assert!(
            !header_line.contains('…'),
            "未过滤不显示截断摘要：{header_line:?}"
        );
        assert!(!header_line.contains("yaoj/40g-otp"));
        assert_eq!(
            buf[(icon_x + 1, icon_y)].symbol(),
            " ",
            "图标与摘要之间留一格空格"
        );
        assert_eq!(
            buf[(p.settings_area.x - 1, icon_y)].symbol(),
            " ",
            "热区靠齿轮一侧保持空白占位"
        );

        // 过滤生效：蓝底图标 + 截断的分支名摘要（不显示数量）。
        let names: Vec<String> = [
            "yaoj/40g-otp",
            "develop",
            "s30/develop",
            "origin/remote-only",
            "main",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        p.set_filter_state(true, names.clone());
        assert!(p.filter_active());
        assert_eq!(p.filter_names(), names.as_slice());
        let mut filtered = Buffer::empty(area);
        p.draw(&cx(None), area, &mut filtered);
        assert_eq!(
            p.filter_area.width,
            p.settings_area.x - p.filter_area.x,
            "过滤生效时热区仍覆盖图标到齿轮前整段"
        );
        assert!(
            p.click_filter_button(p.settings_area.x - 1, p.filter_area.y),
            "摘要后的空白也能点击打开过滤"
        );
        assert!(p.filter_area.width > 1, "过滤时摘要扩大过滤命中区");
        assert!(
            p.filter_area.x + p.filter_area.width <= p.settings_area.x,
            "过滤命中区不能盖住齿轮"
        );
        let active_icon = filtered[(p.filter_area.x, p.filter_area.y)].clone();
        assert_eq!(active_icon.symbol(), "¥");
        assert_ne!(active_icon.bg, inactive_icon.bg, "过滤生效时图标高亮");
        assert_eq!(active_icon.bg, theme.accent());
        assert_eq!(active_icon.fg, theme.accent_contrast_fg());
        let filtered_line = line_symbols(&filtered, p.filter_area.y, area.width);
        assert!(
            filtered_line.contains("yaoj/40g-otp,"),
            "摘要紧贴图标：{filtered_line:?}"
        );
        assert!(
            !filtered_line.contains("$ All Branches"),
            "过滤生效后不应再显示 $ All Branches：{filtered_line:?}"
        );
        assert!(
            filtered_line.contains('…'),
            "超宽摘要应以 … 截断：{filtered_line:?}"
        );
        assert!(
            !filtered_line.contains("3/5") && !filtered_line.contains("/5"),
            "摘要不显示数量：{filtered_line:?}"
        );
        assert!(
            !filtered_line.contains("origin/remote-only"),
            "摘要应被截断：{filtered_line:?}"
        );

        // 过滤生效但一个分支都没选：显示 (none)，仍可点击过滤图标打开弹层。
        p.set_filter_state(true, Vec::new());
        let mut empty = Buffer::empty(area);
        p.draw(&cx(None), area, &mut empty);
        let empty_line = line_symbols(&empty, p.filter_area.y, area.width);
        assert!(empty_line.contains("(none)"), "got: {empty_line:?}");
        assert!(p.click_filter_button(p.filter_area.x, p.filter_area.y));

        // 悬浮未激活图标与齿轮只改变样式，不改变命中区域。
        p.set_filter_state(false, Vec::new());
        let mut hovered = Buffer::empty(area);
        p.draw(&cx(Some((icon_x, icon_y))), area, &mut hovered);
        assert!(p.click_filter_button(icon_x, icon_y));
        assert!(p.click_settings_button(p.settings_area.x, p.settings_area.y));
        assert_ne!(
            hovered[(icon_x, icon_y)].bg, inactive_icon.bg,
            "悬浮未激活图标应改变底色"
        );
        let gear_x = p.settings_area.x;
        let gear_plain_bg = buf[(gear_x, icon_y)].bg;
        let mut hover_gear = Buffer::empty(area);
        p.draw(&cx(Some((gear_x, icon_y))), area, &mut hover_gear);
        assert_ne!(
            hover_gear[(gear_x, icon_y)].bg, gear_plain_bg,
            "悬浮齿轮应改变底色"
        );

        // clear() 清空过滤状态。
        p.set_filter_state(true, names);
        p.clear();
        assert!(!p.filter_active());
        assert!(p.filter_names().is_empty());
    }

    /// 宽度不足以放下“标题 + 图标 + 齿轮”时，不会画出重叠的命中区域。
    #[test]
    fn header_buttons_skip_overlapping_hit_areas_on_narrow_panels() {
        let theme = crate::theme::Theme::BLACK;
        for width in [8u16, 10, 12, 14, 16] {
            let mut p = CommitGraphPanel::new();
            p.set_rows(layout_graph(vec![commit("a", &[])]));
            p.set_filter_state(true, vec!["yaoj/40g-otp".to_string()]);
            let area = Rect {
                x: 0,
                y: 0,
                width,
                height: 5,
            };
            let mut buf = Buffer::empty(area);
            p.draw(&ViewCx {
                theme,
                ..ViewCx::default()
            }, area, &mut buf);
            if p.filter_area.width > 0 && p.settings_area.width > 0 {
                assert!(
                    p.filter_area.x + p.filter_area.width <= p.settings_area.x,
                    "width={width}: filter {:?} 不应覆盖 settings {:?}",
                    p.filter_area,
                    p.settings_area
                );
                assert!(
                    p.filter_area.x + p.filter_area.width
                        <= p.last_header_x + p.last_header_w
                );
            }
        }
    }

    /// `adjacent_commits` 沿父/子方向找相邻提交，按图谱 lane 从左到右排列，
    /// 主父标记准确，并跳过不在当前图中的父提交；`select_hash_centered` 按
    /// hash 选中。
    #[test]
    fn adjacent_commits_follow_branch_lanes_and_skip_missing_rows() {
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![
            commit("m", &["a", "b"]),
            commit("a", &["r"]),
            commit("b", &["r"]),
            commit("r", &[]),
        ]));
        p.select(0); // m
        let older = p.adjacent_commits(true);
        assert_eq!(
            older
                .iter()
                .map(|t| t.commit.hash.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(older[0].lane, 0);
        assert!(older[0].is_first_parent);
        assert_eq!(older[1].lane, 1);
        assert!(!older[1].is_first_parent);
        assert!(p.adjacent_commits(false).is_empty(), "m 没有子提交");

        // r 是 a、b 的共同父：较新方向列出两个子分支（按 lane 从左到右）。
        p.select(3);
        let newer = p.adjacent_commits(false);
        assert_eq!(
            newer
                .iter()
                .map(|t| t.commit.hash.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(newer[0].lane, 0);
        assert_eq!(newer[1].lane, 1);
        assert!(newer.iter().all(|t| !t.is_first_parent));
        assert!(p.adjacent_commits(true).is_empty(), "r 没有父提交");

        // 中间提交单父/单子各自直接返回。
        p.select(1); // a
        assert_eq!(p.adjacent_commits(true)[0].commit.hash, "r");
        assert_eq!(p.adjacent_commits(false)[0].commit.hash, "m");

        // 合流到左侧 lane 的额外父也按 lane 排序：x 期待 b，m 的主父 a 在
        // 右侧 lane 1，第二父 b 合流到左侧 lane 0，所以 b 排在 a 前，但 a
        // 仍带主父标记。
        let mut junction = CommitGraphPanel::new();
        junction.set_rows(layout_graph(vec![
            commit("x", &["b"]),
            commit("m", &["a", "b"]),
            commit("b", &["r"]),
            commit("a", &["r"]),
            commit("r", &[]),
        ]));
        junction.select(1); // m
        let older = junction.adjacent_commits(true);
        assert_eq!(
            older
                .iter()
                .map(|t| t.commit.hash.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "a"]
        );
        assert_eq!(older[0].lane, 0);
        assert!(!older[0].is_first_parent);
        assert_eq!(older[1].lane, 1);
        assert!(older[1].is_first_parent);

        // 父提交不在当前图中（过滤/截断）时跳过。
        let mut filtered = CommitGraphPanel::new();
        filtered.set_rows(layout_graph(vec![commit("m", &["a", "b"])]));
        filtered.select(0);
        assert!(filtered.adjacent_commits(true).is_empty());

        // select_hash_centered 找到目标并选中；hash 不在图中时返回 false 且
        // 不改选择。
        let mut scroll = CommitGraphPanel::new();
        let rows = (0..30)
            .map(|i| commit(&format!("c{i}"), &[]))
            .collect::<Vec<_>>();
        scroll.set_rows(layout_graph(rows));
        scroll.select(0);
        assert!(scroll.select_hash_centered("c25"));
        assert_eq!(
            scroll.selected_commit().map(|c| c.hash.as_str()),
            Some("c25")
        );
        assert!(!scroll.select_hash_centered("missing"));
        assert_eq!(
            scroll.selected_commit().map(|c| c.hash.as_str()),
            Some("c25")
        );
    }

    /// j/k 导航调用的 `select_centered` 把选中行固定在可见区垂直中央；
    /// 到历史末尾时允许越过正常最大滚动、下方留白，不贴最后一行；普通
    /// 滚动/选择恢复正常的滚动范围。
    #[test]
    fn select_centered_keeps_selection_in_window_middle_even_at_tail() {
        let mut p = CommitGraphPanel::new();
        let many: Vec<GraphCommit> = (0..40).map(|i| commit(&format!("c{i}"), &[])).collect();
        p.set_rows(layout_graph(many));
        let area = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 12,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        let view = usize::from(p.viewport_rows);
        let half = view / 2;
        assert!(view >= 4, "测试视口应足够容纳多行，实际 {view}");

        // 中段：选中行滚动到可见区正中。
        assert!(p.select_hash_centered("c20"));
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("c20"));
        assert_eq!(p.scroll, 20 - half);
        assert!(p.scroll <= p.max_scroll(), "中段未越过正常最大滚动");

        // 尾部：仍保持选中行在窗口中间，允许 scroll 超过 max_scroll。
        assert!(p.select_hash_centered("c39"));
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("c39"));
        assert_eq!(p.scroll, 39 - half);
        assert!(
            p.scroll > p.max_scroll(),
            "尾部署中应越过正常最大滚动：scroll={} max={}",
            p.scroll,
            p.max_scroll()
        );
        let mut tail = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut tail);
        assert_eq!(p.scroll, 39 - half, "绘制时保留下方留白，不回夹到底部");
        let selected_y = p.first_row_y + half as u16;
        assert_eq!(p.selected_row(), Some(39));
        assert_eq!(
            p.row_index_at(selected_y),
            Some(39),
            "选中行应画在可见区中间行"
        );
        assert!(
            p.row_index_at(selected_y + 1).is_none(),
            "选中行下方应是留白，不是更旧的提交"
        );

        // 尾部居中时向下滚不会回跳；向上滚逐步收回留白，再向下滚能回到
        // 居中位置，不会卡在留白区间；留白期间绘制也不会弹回。
        p.scroll_down(3);
        assert_eq!(p.scroll, 39 - half, "向下滚到底保持不跳");
        p.scroll_up(3);
        assert_eq!(p.scroll, 39 - half - 3, "向上滚从留白位置平滑回退");
        let mut padded = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut padded);
        assert_eq!(p.scroll, 39 - half - 3, "留白绘制保留手动回退位置");
        p.scroll_down(3);
        assert_eq!(
            p.scroll,
            39 - half,
            "留白区间再向下滚应回到居中位置，不能无响应"
        );

        // 向上滚出留白、回到正常范围后，向下滚不越过正常底部。
        p.scroll_up(100);
        assert_eq!(p.scroll, 0);
        p.scroll_down(100);
        assert_eq!(p.scroll, p.max_scroll(), "退出留白后向下滚不滚出空白");

        // 普通选择退出居中留白，回到正常滚动范围并对齐末尾。
        assert!(p.select_hash_centered("c39"));
        p.select(35);
        assert_eq!(p.scroll, p.max_scroll());
        assert_eq!(p.selected_row(), Some(35));
        p.select(39);
        assert_eq!(p.scroll, p.max_scroll(), "普通选择贴底对齐");

        // 顶部不足半屏时受上边界限制停在顶部。
        p.select_centered(2);
        assert_eq!(p.scroll, 0);

        // 不存在的 hash 不改选择与滚动。
        assert!(p.select_hash_centered("c39"));
        let before = p.scroll;
        assert!(!p.select_hash_centered("missing"));
        assert_eq!(p.selected_row(), Some(39));
        assert_eq!(p.scroll, before);
    }

    /// 可见区高度变化（终端 resize）时：普通选择不残留旧贴底偏移（夹回
    /// 正常最大滚动）；j/k 居中状态按新视口重新计算，保持选中行居中。
    #[test]
    fn viewport_resize_resets_normal_scroll_and_recenters_navigation() {
        let mut p = CommitGraphPanel::new();
        let many: Vec<GraphCommit> = (0..40).map(|i| commit(&format!("c{i}"), &[])).collect();
        p.set_rows(layout_graph(many));
        let short = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 12,
        };
        let tall = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 50,
        };
        let mut buf_short = Buffer::empty(short);
        p.draw(&ViewCx::default(), short, &mut buf_short);
        let short_view = usize::from(p.viewport_rows);
        assert!(short_view < 40, "短视口应可滚动，实际 {short_view}");

        // 普通选择到末尾：贴底，scroll = 正常最大滚动。
        p.select(39);
        assert_eq!(p.scroll, 40 - short_view);
        assert_eq!(p.scroll, p.max_scroll());

        // 视口变高到能装下全部行：普通状态夹回 0，顶部最新提交仍在首行。
        let mut buf_tall = Buffer::empty(tall);
        p.draw(&ViewCx::default(), tall, &mut buf_tall);
        let tall_view = usize::from(p.viewport_rows);
        assert!(tall_view >= 40, "高视口应容纳全部 40 行，实际 {tall_view}");
        assert_eq!(p.max_scroll(), 0);
        assert_eq!(
            p.scroll, 0,
            "普通选择在 resize 后不应残留贴底偏移或尾部空白"
        );
        assert_eq!(p.row_index_at(p.first_row_y), Some(0), "最新提交仍在首行");

        // j/k 居中状态：视口变高后按新视口保持选中行居中（下方留白）。
        assert!(p.select_hash_centered("c39"));
        assert_eq!(p.scroll, 39 - tall_view / 2);
        let mut tall_center = Buffer::empty(tall);
        p.draw(&ViewCx::default(), tall, &mut tall_center);
        assert_eq!(
            p.scroll,
            39 - tall_view / 2,
            "居中状态在变高后的视口仍保持选中居中"
        );
        assert_eq!(
            p.row_index_at(p.first_row_y + (tall_view / 2) as u16),
            Some(39),
            "选中行在大视口可见区中间行"
        );

        // 视口再变矮：居中状态按新可见高度重新计算（不沿用旧偏移）。
        let mut buf_short_again = Buffer::empty(short);
        p.draw(&ViewCx::default(), short, &mut buf_short_again);
        let short_view_again = usize::from(p.viewport_rows);
        assert_eq!(short_view_again, short_view);
        assert_eq!(
            p.scroll,
            39 - short_view_again / 2,
            "居中状态在 resize 后按新视口重新居中"
        );
        assert_eq!(
            p.row_index_at(p.first_row_y + (short_view_again / 2) as u16),
            Some(39),
            "选中行在变矮后的视口仍位于中间行"
        );
    }
}
