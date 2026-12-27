//! The Source Control COMMITS section: a repo-wide commit graph with
//! box-drawing lane rails (the tig / lazygit idiom, VS Code's built-in Source
//! Control Graph). The rows are fetched off-thread by the app via
//! [`crate::git::commit_graph`], laid out into rails by [`crate::git::layout_graph`] (pure,
//! so it runs on the fetch thread), and handed here with [`set_rows`]; clicking
//! a row opens that commit's read-only history detail in the Source Control
//! panel (CHANGES + COMMIT), or compares two commits in the same detail view.
//! 顶部固定有一行 `working tree`：点击回到可编辑的工作区提交视图，Ctrl+点击
//! 与选中 commit 比较（忽略顺序，working tree 始终在右侧）。

use std::collections::BTreeMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Paragraph, Widget},
};

use crate::commit_graph_image::{GraphImageEdge, GraphImageNode, GraphImageRequest};
use crate::git::GraphCommit;
use crate::git::GraphRow;
use crate::git::rail_continues_below;
use crate::widgets::scrollbar;
use crate::widgets::view_cx::ViewCx;

const COLOR_DIM: Color = Color::Rgb(0x60, 0x68, 0x78);
const COLOR_SUMMARY: Color = Color::Rgb(0xCC, 0xCC, 0xCC);
/// COMMITS 每行短 commit 号列的颜色（比摘要暗、比时间亮，形成独立的右侧列）。
const COLOR_HASH: Color = Color::Rgb(0x8A, 0x93, 0xA5);
/// COMMITS 每行提交人列的颜色（比摘要稍暗、比短 hash 稍亮）。
const COLOR_AUTHOR: Color = Color::Rgb(0xA6, 0xB0, 0xBE);
/// 提交人列最多显示的列数；过长的作者名截断并加省略号。
const AUTHOR_MAX_COLS: u16 = 12;
/// 压缩后提交人列至少还要保留的列数，否则整列隐藏，避免只剩几个字符。
const AUTHOR_MIN_COLS: u16 = 4;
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
/// COMMITS 标题行“按 commit 号或提交信息查找”入口的图标（codicon search）。
const FIND_ICON: char = crate::icons::ACTIVITY_SEARCH;
/// 侧栏 COMMITS 标题行“在编辑器中打开 COMMITS”的图标：通用单宽字符 `↗`，
/// 不依赖 Nerd Font；编辑器标签页里不再重复显示。
const OPEN_EDITOR_ICON: char = '\u{2197}';
/// 每行右侧显示提交人、短 commit 号与日期列时，左侧（轨道 + 徽标 + 摘要）
/// 至少还要保留的列数；低于它先按“日期 → 提交人 → 短 hash”的优先级收起
/// 右侧列保证摘要可读。默认 32 列侧栏下优先显示摘要 + 提交人 + 短 commit
/// 号，拖宽后日期列再恢复。
const MIN_SUMMARY_COLS: u16 = 12;

/// 无分支徽标提交行固定的左侧前缀宽度：轨道至少 1 列加对齐补空 1 列。
/// 全局档位估算宽度时预留这两列，确保档位显示的普通行摘要文本仍保留
/// MIN_SUMMARY_COLS 列（带徽标行再由行级按实际前缀宽度降级）。
const PLAIN_PREFIX_COLS: u16 = 2;

/// COMMITS 行右侧列的档位：从宽到窄依次是提交人 + 短 hash + 日期、
/// 提交人 + 短 hash、仅短 hash。全局先按面板宽度选出可容纳的最宽档位，
/// 单行再按徽章前缀宽度继续降级。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RightColumnsKind {
    AuthorHashDate,
    AuthorHash,
    Hash,
}

/// 一行最终选定的右侧列位置（相对行首偏移）；`author`/`date` 表示该行
/// 是否绘制对应列，`summary_w` 是留给左侧轨道 + 徽标 + 摘要的宽度。
#[derive(Clone, Copy, Debug)]
struct RowColumns {
    author: bool,
    date: bool,
    author_left: u16,
    hash_left: u16,
    date_left: u16,
    summary_w: u16,
}

/// 按档位从右向左排布右侧列。`content_w` 是行可用总宽（exclusive 右边界）；
/// `author_cols`/`date_cols` 为 0 表示不排对应列。返回各列左边界与摘要宽度。
fn place_right_columns(
    content_w: u16,
    author_cols: u16,
    hash_cols: u16,
    date_cols: u16,
) -> (u16, u16, u16, u16) {
    let date_left = if date_cols > 0 {
        content_w.saturating_sub(date_cols)
    } else {
        0
    };
    let hash_right = if date_cols > 0 {
        date_left.saturating_sub(1)
    } else {
        content_w
    };
    let hash_left = hash_right.saturating_sub(hash_cols);
    let author_left = if author_cols > 0 {
        hash_left
            .saturating_sub(1)
            .saturating_sub(author_cols)
    } else {
        0
    };
    let summary_w = if author_cols > 0 {
        author_left.saturating_sub(1)
    } else {
        hash_left.saturating_sub(1)
    };
    (author_left, hash_left, date_left, summary_w)
}

/// COMMITS 顶部固定 working tree 行的文字。
const WORKING_TREE_LABEL: &str = "working tree";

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

/// lane 颜色的 RGB 值，供图形渲染生成 PNG 使用。
pub fn lane_rgb(lane: usize) -> (u8, u8, u8) {
    match lane_color(lane) {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (255, 255, 255),
    }
}

/// 当前面板宽度下 COMMITS 是否使用内联图片模式。`inner_width` 是扣除
/// 左侧缩进后的内容宽度；`None` 表示宽度尚未知（首帧布局），此时只要
/// 协议可用就按图片模式估算，下一帧拿到实际宽度后再缩小。
fn commit_graph_image_mode(rows: &[GraphRow], inner_width: Option<u16>) -> bool {
    if !crate::commit_graph_image::picture_mode() {
        return false;
    }
    let Some(width) = inner_width else {
        return true;
    };
    let max_lanes = if rows.is_empty() {
        1usize
    } else {
        rows.iter()
            .map(|r| r.cells.len())
            .max()
            .unwrap_or(1)
            .max(1)
    };
    let max_image_cols = (max_lanes as u16).saturating_mul(2).saturating_add(1);
    let max_image_prefix = max_image_cols.saturating_add(1);
    max_image_prefix.saturating_add(MIN_SUMMARY_COLS) <= width.saturating_sub(2)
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

/// COMMITS 每帧绘制产生的命中几何。只读绘制用它保存/恢复活动视图的几何。
#[derive(Clone, Copy)]
struct GraphHitGeometry {
    last_area: Rect,
    last_scrollbar: Rect,
    filter_area: Rect,
    find_area: Rect,
    settings_area: Rect,
    open_editor_area: Rect,
    working_tree_area: Rect,
    last_header_row: u16,
    last_header_x: u16,
    last_header_w: u16,
    first_row_y: u16,
    /// 每个列表项占用的终端行数：图片模式 1 行；字符回退每个提交占
    /// 节点行 + 连线行两行，让相邻节点之间能画出 `│` 连接线。
    row_height: u16,
    visible_rows: u16,
    viewport_rows: u16,
    last_rail_x: u16,
    last_rail_cols: u16,
    last_image_mode: bool,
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
    /// 选中固定在顶部的 `working tree` 行（与 `selected` 互斥；此时对应当前
    /// 工作区视图，而非某个 commit 详情）。
    selected_working: bool,
    /// 比较基准：Select for Compare 或 Ctrl+点击 的第一个 commit。
    compare_anchor: Option<usize>,
    /// 本次比较的另一端：Ctrl+点击 的第二个 commit 或 Compare with Selected 的对象。
    compare_peer: Option<usize>,
    /// 比较对象是否为固定在顶部的 `working tree` 行（commit ↔ working tree
    /// 比较时 working tree 固定在右侧/peer）。
    compare_peer_working: bool,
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
    /// 是否打开了按 commit 号或提交信息查找弹层（打开时标题行图标蓝底高亮）。
    find_active: bool,
    /// 查找入口图标的命中区域。
    pub find_area: Rect,
    /// 齿轮设置按钮的命中区域。
    pub settings_area: Rect,
    /// 侧栏标题行“在编辑器中打开 COMMITS”按钮（`↗`）的命中区域；编辑器
    /// 标签页或只读分栏里为空矩形。
    pub open_editor_area: Rect,
    pub last_area: Rect,
    pub last_scrollbar: Rect,
    /// 固定在 body 第一行的 `working tree` 行命中区域；折叠或没有 body 时为
    /// 空矩形（不参与命中）。
    pub working_tree_area: Rect,
    last_header_row: u16,
    last_header_x: u16,
    last_header_w: u16,
    first_row_y: u16,
    row_height: u16,
    visible_rows: u16,
    viewport_rows: u16,
    /// 最近一帧 rail 区左边界与宽度（字符模式下宽度为可见 lane 数；图片
    /// 模式下为图片占用的列数），用于把鼠标列坐标命中到 lane。
    last_rail_x: u16,
    last_rail_cols: u16,
    last_image_mode: bool,
    /// 过滤分支后把重排后的 lane 位置映射回原颜色索引：`新 lane 位置 -> 颜色
    /// 索引`。空时按 lane 位置默认配色；一次过滤可同时保持多条分支线颜色。
    lane_color_overrides: BTreeMap<usize, usize>,
    /// Rows (indices into `rows`) whose text the last frame cut short with
    /// `…`; their hover shows the whole subject.
    clipped: Vec<usize>,
}

/// 右键落在 COMMITS 图某条分支连线上时识别出的分支候选与当前线色。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailBranchHit {
    /// 分支显示名候选（`HEAD ->` 指向的分支在前）；由调用方结合分支列表
    /// 选择本地分支或远端分支。
    pub candidates: Vec<String>,
    /// 该分支线当前使用的颜色 lane 索引（供“颜色保持不变”）。
    pub color_lane: usize,
    /// 分支线上第一个带分支装饰节点的提交 hash（通常是该分支 tip）；只显示
    /// 该分支后选中的回退目标用它，避免用鼠标所在行上属于其它分支的提交。
    pub commit_hash: String,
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
            selected_working: false,
            compare_anchor: None,
            compare_peer: None,
            compare_peer_working: false,
            compare_epoch: 0,
            filter_names: Vec::new(),
            filter_active: false,
            filter_area: Rect::default(),
            find_active: false,
            find_area: Rect::default(),
            settings_area: Rect::default(),
            open_editor_area: Rect::default(),
            last_area: Rect::default(),
            last_scrollbar: Rect::default(),
            working_tree_area: Rect::default(),
            last_header_row: 0,
            last_header_x: 0,
            last_header_w: 0,
            first_row_y: 0,
            row_height: 1,
            visible_rows: 0,
            viewport_rows: 0,
            last_rail_x: 0,
            last_rail_cols: 0,
            last_image_mode: false,
            lane_color_overrides: BTreeMap::new(),
            clipped: Vec::new(),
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
        // 新布局的 lane 位置可能变化；颜色固定由 App 在图落地后按分支重新应用。
        self.lane_color_overrides.clear();
        self.loaded = true;
        if !same_tip {
            self.scroll = 0;
            self.scroll_mode = ScrollMode::Normal;
        }
        // The picked commit stays picked where it went; a row that left
        // the history (a reset, a rebase) leaves nothing picked. 比较的
        // 两端同样按 hash 重新定位，离开新图的端清空；working tree 行永不
        // 离开列表，指向它的选中/比较对象高亮保持不变。
        if !self.selected_working {
            self.selected =
                picked.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
        }
        self.compare_anchor =
            anchor.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
        if !self.compare_peer_working {
            self.compare_peer =
                peer.and_then(|hash| self.rows.iter().position(|r| r.commit.hash == hash));
        }
        self.clipped.clear();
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

    /// 当前是否选中固定在顶部的 `working tree` 行（零个 commit 也可选中）。
    pub fn selected_working_tree(&self) -> bool {
        self.selected_working
    }

    /// 当前是否选中了某一行（working tree 或某个 commit）。
    pub fn has_selection(&self) -> bool {
        self.selected_working || self.selected.is_some()
    }

    /// 当前比较基准。
    pub fn compare_anchor(&self) -> Option<&GraphCommit> {
        self.compare_anchor
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 当前比较对象。
    pub fn compare_peer(&self) -> Option<&GraphCommit> {
        if self.compare_peer_working {
            return None;
        }
        self.compare_peer
            .and_then(|i| self.rows.get(i))
            .map(|r| &r.commit)
    }

    /// 当前比较对象是否为 `working tree` 行（仅测试断言用；生产代码通过绘制
    /// 与 `compare_peer()` 的分支判断）。
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn compare_peer_working_tree(&self) -> bool {
        self.compare_peer_working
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

    /// 当前已加载的 COMMITS 图中是否包含指定提交。
    pub fn contains_commit(&self, hash: &str) -> bool {
        self.row_of_hash(hash).is_some()
    }

    /// 设置比较基准并清掉旧比较对象；hash 不在图中则清空基准。
    pub fn set_compare_anchor(&mut self, hash: &str) {
        self.compare_anchor = self.row_of_hash(hash);
        self.compare_peer = None;
        self.compare_peer_working = false;
        self.bump_compare_epoch();
    }

    /// 同时设置比较的两端（Ctrl+点击 / Compare with Selected）；找不到的
    /// hash 对应端为空。
    pub fn set_compare_pair(&mut self, anchor: &str, peer: &str) {
        self.compare_anchor = self.row_of_hash(anchor);
        self.compare_peer = self.row_of_hash(peer);
        self.compare_peer_working = false;
        self.bump_compare_epoch();
    }

    /// 设置 commit ↔ working tree 的比较高亮：commit 作为左端/基准，固定在
    /// 顶部的 `working tree` 行作为右端/对象（无论点击顺序如何，working
    /// tree 始终在右侧）。
    pub fn set_compare_working_tree(&mut self, commit_hash: &str) {
        self.compare_anchor = self.row_of_hash(commit_hash);
        self.compare_peer = None;
        self.compare_peer_working = true;
        self.bump_compare_epoch();
    }

    /// 清除比较基准与比较对象高亮（Unselect for Compare）；不改变选中行，
    /// 并递增比较版本使加载中的请求过期。
    pub fn clear_compare(&mut self) {
        self.compare_anchor = None;
        self.compare_peer = None;
        self.compare_peer_working = false;
        self.bump_compare_epoch();
    }

    /// Pick row `index` (clamped to the history) and scroll it on screen.
    /// 普通选择会清掉本次比较的另一端，但保留比较基准。
    pub fn select(&mut self, index: usize) {
        self.compare_peer = None;
        self.compare_peer_working = false;
        self.bump_compare_epoch();
        self.selected_working = false;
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

    /// 选中固定在顶部的 `working tree` 行并滚动到 commit 列表顶部；与普通
    /// 选择一样清掉比较对象高亮、保留比较基准。
    pub fn select_working_tree(&mut self) {
        self.compare_peer = None;
        self.compare_peer_working = false;
        self.bump_compare_epoch();
        self.selected = None;
        self.selected_working = true;
        self.scroll = 0;
        self.scroll_mode = ScrollMode::Normal;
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

    /// 在虚拟行序列中把选中移动 `delta` 行：第 0 行是固定的 `working tree`
    /// 行，第 1 行起依次是 commit 行；当前没有选中时落到第 0 行。
    pub fn move_selection(&mut self, delta: isize) {
        let total = self.rows.len() + 1;
        let current = if self.selected_working {
            Some(0usize)
        } else {
            self.selected.map(|i| i + 1)
        };
        let target = match current {
            None => 0,
            Some(from) => from.saturating_add_signed(delta).min(total - 1),
        };
        if target == 0 {
            self.select_working_tree();
        } else {
            self.select(target - 1);
        }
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

    /// The history row drawn at `y`, if any. 字符回退模式下每个提交占
    /// 节点行 + 连线行两行，两行都命中同一个提交。
    pub fn row_index_at(&self, y: u16) -> Option<usize> {
        if self.collapsed || self.visible_rows == 0 || y < self.first_row_y {
            return None;
        }
        let row_h = usize::from(self.row_height.max(1));
        let offset = usize::from(y - self.first_row_y);
        (offset < usize::from(self.visible_rows).saturating_mul(row_h))
            .then_some(self.scroll + offset / row_h)
    }

    /// `y` 是否落在固定在 COMMITS body 第一行的 `working tree` 行上
    /// （包含字符模式下该行下方的连线行）。
    pub fn working_tree_at(&self, y: u16) -> bool {
        !self.collapsed
            && self.working_tree_area.height > 0
            && y >= self.working_tree_area.y
            && y < self.working_tree_area.bottom()
    }

    /// Whether a fetched graph has landed since the last [`Self::clear`]
    /// (false = the section still says "Loading").
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.clipped.clear();
        self.loaded = false;
        self.scroll = 0;
        self.scroll_mode = ScrollMode::Normal;
        self.selected = None;
        self.selected_working = false;
        self.working_tree_area = Rect::default();
        self.find_area = Rect::default();
        self.open_editor_area = Rect::default();
        self.find_active = false;
        self.filter_names.clear();
        self.filter_active = false;
        self.lane_color_overrides.clear();
        self.last_rail_cols = 0;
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

    /// 同步查找入口的激活状态（按 commit 号或提交信息查找弹层打开时标题行图标高亮）。
    pub fn set_find_active(&mut self, active: bool) {
        self.find_active = active;
    }

    /// 点击是否落在分支过滤入口上（图标或已选分支名摘要）。
    pub fn click_filter_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.filter_area, Some((x, y)))
    }

    /// 点击是否落在 COMMITS 标题行的查找按钮上。
    pub fn click_find_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.find_area, Some((x, y)))
    }

    /// 点击是否落在 COMMITS 标题行的齿轮设置按钮上。
    pub fn click_settings_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.settings_area, Some((x, y)))
    }

    /// 点击是否落在侧栏 COMMITS 标题行的“在编辑器中打开 COMMITS”按钮（`↗`）上。
    pub fn click_open_editor_button(&self, x: u16, y: u16) -> bool {
        crate::widgets::hover::contains(self.open_editor_area, Some((x, y)))
    }

    /// 清空本帧记录的所有命中区域。视图未绘制（例如 COMMITS 已移到编辑区，
    /// 或切换了侧栏视图）时调用，确保上一帧的矩形不会继续吞掉鼠标事件。
    pub fn clear_hit_areas(&mut self) {
        self.last_area = Rect::default();
        self.last_scrollbar = Rect::default();
        self.filter_area = Rect::default();
        self.find_area = Rect::default();
        self.settings_area = Rect::default();
        self.open_editor_area = Rect::default();
        self.working_tree_area = Rect::default();
        self.last_header_row = 0;
        self.last_header_x = 0;
        self.last_header_w = 0;
        self.first_row_y = 0;
        self.row_height = 1;
        self.visible_rows = 0;
        self.viewport_rows = 0;
        self.last_rail_x = 0;
        self.last_rail_cols = 0;
        self.last_image_mode = false;
    }

    /// 在非活动编辑分栏里绘制 COMMITS 的只读副本：内容使用同一份提交图和
    /// 滚动/选中状态，但绘制结束后恢复命中区域、滚动与键盘状态，避免后台
    /// 分栏抢走活动视图的交互几何。
    pub fn draw_readonly(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        let geometry = GraphHitGeometry {
            last_area: self.last_area,
            last_scrollbar: self.last_scrollbar,
            filter_area: self.filter_area,
            find_area: self.find_area,
            settings_area: self.settings_area,
            open_editor_area: self.open_editor_area,
            working_tree_area: self.working_tree_area,
            last_header_row: self.last_header_row,
            last_header_x: self.last_header_x,
            last_header_w: self.last_header_w,
            first_row_y: self.first_row_y,
            row_height: self.row_height,
            visible_rows: self.visible_rows,
            viewport_rows: self.viewport_rows,
            last_rail_x: self.last_rail_x,
            last_rail_cols: self.last_rail_cols,
            last_image_mode: self.last_image_mode,
        };
        let scroll = self.scroll;
        let scroll_mode = self.scroll_mode;
        let has_keys = self.has_keys;
        self.has_keys = false;
        self.draw_inner(cx, area, buf, false);
        self.scroll = scroll;
        self.scroll_mode = scroll_mode;
        self.has_keys = has_keys;
        self.last_area = geometry.last_area;
        self.last_scrollbar = geometry.last_scrollbar;
        self.filter_area = geometry.filter_area;
        self.find_area = geometry.find_area;
        self.settings_area = geometry.settings_area;
        self.open_editor_area = geometry.open_editor_area;
        self.working_tree_area = geometry.working_tree_area;
        self.last_header_row = geometry.last_header_row;
        self.last_header_x = geometry.last_header_x;
        self.last_header_w = geometry.last_header_w;
        self.first_row_y = geometry.first_row_y;
        self.row_height = geometry.row_height;
        self.visible_rows = geometry.visible_rows;
        self.viewport_rows = geometry.viewport_rows;
        self.last_rail_x = geometry.last_rail_x;
        self.last_rail_cols = geometry.last_rail_cols;
        self.last_image_mode = geometry.last_image_mode;
    }

    /// 按 commit 号或 commit message 查找：返回匹配的图行下标，保持图中
    /// 从新到旧的顺序。
    /// - 空查询（去首尾空白后为空）不匹配任何行；
    /// - 以 `#` 开头时只按完整 hash 前缀匹配（去 `#`，大小写不敏感）；
    /// - 否则同时按完整 hash 前缀匹配和不区分大小写的 commit message
    ///   （summary）搜索：空格分隔的多个词要求每个词都出现在 summary 中，
    ///   词序无关；同一行同时命中 hash 与 message 只返回一次。
    pub fn find_matches(&self, query: &str) -> Vec<usize> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if let Some(hash) = trimmed.strip_prefix('#') {
            let hash = hash.to_ascii_lowercase();
            if hash.is_empty() {
                return Vec::new();
            }
            return self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.commit.hash.to_ascii_lowercase().starts_with(&hash))
                .map(|(index, _)| index)
                .collect();
        }
        let hash = trimmed.to_ascii_lowercase();
        let terms: Vec<String> = trimmed
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.commit.hash.to_ascii_lowercase().starts_with(&hash) || {
                    let summary = row.commit.summary.to_lowercase();
                    terms.iter().all(|term| summary.contains(term))
                }
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// 图中第 `index` 行的提交（查找弹层按匹配下标取展示信息用）。
    pub fn commit_row(&self, index: usize) -> Option<&GraphCommit> {
        self.rows.get(index).map(|row| &row.commit)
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
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn desired_height(&self, available: u16) -> u16 {
        self.desired_height_for_width(available, self.last_area.width)
    }

    /// [`Self::desired_height`] with the width the COMMITS panel will be
    /// drawn at; the width decides whether the inline-image mode fits or the
    /// two-row character fallback (node row + connector row) is used.
    pub fn desired_height_for_width(&self, available: u16, available_width: u16) -> u16 {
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
        let inner_width = (available_width > 0)
            .then(|| available_width.saturating_sub(CONTENT_INDENT));
        let per_row: u16 = if commit_graph_image_mode(&self.rows, inner_width) {
            1
        } else {
            // 字符回退每项占两行（节点行 + 连线行）。
            2
        };
        // 顶部固定 working tree 项也占 per_row 行；空图下面只有 Loading /
        // No commits 一行，非空时每个 commit 占 per_row 行。
        let content = if self.rows.is_empty() {
            per_row.saturating_add(1)
        } else {
            let commits = self.rows.len().min(usize::from(u16::MAX)) as u16;
            commits.saturating_add(1).saturating_mul(per_row)
        };
        let half = (available / 2).max(floor);
        (header + content + BORDER).min(half)
    }

    pub fn hit_header(&self, x: u16, y: u16) -> bool {
        y == self.last_header_row
            && x >= self.last_header_x
            && x < self.last_header_x.saturating_add(self.last_header_w)
    }

    /// The whole subject of the commit at screen row `y` when the last frame
    /// cut its row short with `…`.
    pub fn clipped_subject_at_y(&self, y: u16) -> Option<String> {
        let i = self.row_index_at(y)?;
        if !self.clipped.contains(&i) {
            return None;
        }
        self.rows.get(i).map(|r| r.commit.summary.clone())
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

    /// 把当前选中的提交在 COMMITS 可见区重新居中（不改变选中、比较状态与
    /// 详情）。用于 COMMITS 从编辑器标签页让位给文件 diff、切回侧栏较小
    /// 可见区后保持刚选中的提交居中；下一次绘制会按最新视口高度重算滚动
    /// 位置。没有选中提交（working tree 或未选中）时返回 false 且不改滚动。
    pub fn recenter_selected(&mut self) -> bool {
        let Some(selected) = self.selected else {
            return false;
        };
        if selected >= self.rows.len() {
            return false;
        }
        let view = usize::from(self.viewport_rows.max(1));
        self.scroll = selected.saturating_sub(view / 2);
        self.scroll_mode = ScrollMode::Centered;
        true
    }

    /// 过滤分支后把重排后的各 lane 位置固定回各自原来的颜色索引，让分支线
    /// 在过滤重排后保持原来的颜色。
    pub fn set_lane_color_overrides(&mut self, overrides: BTreeMap<usize, usize>) {
        self.lane_color_overrides = overrides;
    }

    /// “只显示该分支”后把分支主线所在的 lane 位置 `lane` 固定为颜色索引
    /// `color_lane`，让过滤重排后的分支线保持原来的颜色。
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn set_lane_color_override(&mut self, lane: usize, color_lane: usize) {
        self.lane_color_overrides.clear();
        self.lane_color_overrides.insert(lane, color_lane);
    }

    /// 清除分支线的颜色固定，恢复按 lane 位置默认配色。
    pub fn clear_lane_color_override(&mut self) {
        self.lane_color_overrides.clear();
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn lane_color_override(&self) -> Option<(usize, usize)> {
        if self.lane_color_overrides.len() != 1 {
            return None;
        }
        self.lane_color_overrides
            .iter()
            .next()
            .map(|(lane, color)| (*lane, *color))
    }

    /// `col` 列在字符图中的颜色 lane：`cells` 第二项是布局给出的颜色
    /// lane；分支线固定颜色按列位置覆盖（布局里颜色 lane 与列位置一致）。
    fn cell_color_index(&self, col: usize, color_lane: usize) -> usize {
        self.lane_color_overrides
            .get(&col)
            .copied()
            .unwrap_or(color_lane)
    }

    fn lane_color_index(&self, lane: usize) -> usize {
        self.lane_color_overrides
            .get(&lane)
            .copied()
            .unwrap_or(lane)
    }

    /// 分支 `name` 当前在图中使用的实际颜色 lane 索引（含过滤后的颜色
    /// 保持映射）；分支 tip 不在当前图里时返回 None。供过滤分支前记住原色。
    pub fn branch_color_lane(&self, name: &str) -> Option<usize> {
        let lane = self.lane_of_branch(name)?;
        Some(self.lane_color_index(lane))
    }

    /// 当前图中指向 `name` 的分支（本地或远端）tip 所在 lane 位置；用于
    /// 记号笔刷新落地后重新应用分支线的固定颜色。
    pub fn lane_of_branch(&self, name: &str) -> Option<usize> {
        self.rows
            .iter()
            .find(|row| {
                row.commit.refs.iter().any(|decoration| {
                    decoration == name
                        || decoration
                            .strip_prefix("HEAD -> ")
                            .is_some_and(|branch| branch == name)
                })
            })
            .map(|row| row.node_lane)
    }

    /// 图行 `row_index` 的 `lane` 列分支线识别结果（颜色按当前颜色保持映射）。
    fn row_rail_branch(&self, row_index: usize, lane: usize) -> Option<RailBranchHit> {
        let row = self.rows.get(row_index)?;
        let &(_, color_lane) = row.cells.get(lane)?;
        let branch = crate::git::graph_lane_branch_at(&self.rows, row_index, lane)?;
        Some(RailBranchHit {
            candidates: branch.candidates,
            color_lane: self.cell_color_index(lane, color_lane),
            commit_hash: branch.commit_hash,
        })
    }

    /// 当前选中的提交所在节点 lane 上的分支线识别结果：供键盘打开提交菜单
    /// 时提供与右键分支连线相同的 “Show Only This Branch”。未选中、选中
    /// working tree 或整条 lane 段没有分支装饰时返回 None。
    pub fn selected_rail_branch(&self) -> Option<RailBranchHit> {
        let row_index = self.selected?;
        let lane = self.rows.get(row_index)?.node_lane;
        self.row_rail_branch(row_index, lane)
    }

    /// 当前图中与提交 `hash` 所在分支线相关的分支名（见
    /// [`crate::git::commit_graph_line_branches`]）：沿当前图可见分支 tip
    /// 的第一父链以及提交 merge 合入侧父提交判定；不在当前图上的分支不
    /// 参与。
    pub fn branch_names_for_commit(&self, hash: &str) -> Vec<String> {
        crate::git::commit_graph_line_branches(&self.rows, hash)
    }

    /// 与 [`Self::branch_names_for_commit`] 相同，但用分支列表的 tip 提交
    /// hash 在当前图中定位分支线（不依赖行上的分支 refs 是否被当前过滤隐藏）。
    pub fn branch_names_for_commit_with_tips(
        &self,
        hash: &str,
        branch_tips: &[(String, String)],
    ) -> Vec<String> {
        crate::git::commit_graph_line_branches_with_tips(&self.rows, hash, branch_tips)
    }

    /// 当前图中位于提交 `hash` 所在 merge 合入侧线上的 merge 标题声明的
    /// 源分支名（历史侧线没有现存分支 tip 覆盖时补全该线对应的分支）。
    pub fn merge_side_branch_names(&self, hash: &str) -> Vec<String> {
        crate::git::commit_graph_merge_side_branch_names(&self.rows, hash)
    }

    /// 把 COMMITS 图内的鼠标位置 `(col, row)` 命中到一条分支连线上：返回
    /// 该连续 lane 段对应分支的候选名与当前线色（见
    /// [`crate::git::graph_lane_branch_at`]）。文字摘要区、空白列、
    /// 水平连接线 `─`、字符回退模式下没有向下连线的第二行都不命中；没有
    /// 分支装饰的 lane 段也不命中。
    pub fn rail_branch_at(&self, col: u16, row: u16) -> Option<RailBranchHit> {
        if self.collapsed
            || self.visible_rows == 0
            || self.last_rail_cols == 0
            || row < self.first_row_y
            || col < self.last_rail_x
            || col >= self.last_rail_x.saturating_add(self.last_rail_cols)
        {
            return None;
        }
        let row_h = self.row_height.max(1);
        let offset_y = row - self.first_row_y;
        let line = offset_y % row_h;
        let row_index = self.row_index_at(row)?;
        let graph_row = self.rows.get(row_index)?;
        let lane = if self.last_image_mode {
            // 图形模式每 lane 占 2 列，lane 中心按绘制时同样的几何公式
            // 分布；把点击列四舍五入到最近的 lane。
            let lanes = (usize::from(self.last_rail_cols.saturating_sub(1)) / 2).max(1);
            if lanes == 1 {
                0
            } else {
                let cols = f32::from(self.last_rail_cols);
                let offset = f32::from(col - self.last_rail_x);
                let margin = 1.2f32.min(cols / 2.0);
                let step = (cols - 2.0 * margin) / (lanes as f32 - 1.0);
                ((offset - margin) / step)
                    .round()
                    .clamp(0.0, (lanes - 1) as f32) as usize
            }
        } else {
            usize::from(col - self.last_rail_x)
        };
        let &(ch, color_lane) = graph_row.cells.get(lane)?;
        if ch == ' ' || ch == '─' {
            return None;
        }
        if line > 0 && !rail_continues_below(ch, !graph_row.commit.parents.is_empty()) {
            // 字符回退模式的连线行只画向下延续的 `│`。
            return None;
        }
        let branch = crate::git::graph_lane_branch_at(&self.rows, row_index, lane)?;
        Some(RailBranchHit {
            candidates: branch.candidates,
            color_lane: self.cell_color_index(lane, color_lane),
            commit_hash: branch.commit_hash,
        })
    }

    /// 测试用：当前滚动顶部对应的图行下标。
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn scroll_offset(&self) -> usize {
        self.scroll
    }

    /// 测试用：COMMITS 可见区的提交行容量（不含固定 working tree 行）。
    /// 即使滚动到尾部下方留白区（实际可见行变少），居中计算仍以该容量为准。
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn viewport_commit_rows(&self) -> usize {
        self.viewport_rows as usize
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
    /// 在 COMMITS 标题行上绘制入口：紧跟标题的分支过滤图标（`¥`）与摘要
    /// （未过滤显示 `$ All Branches`，过滤生效时显示已选分支名并蓝底高亮）、
    /// 查找按钮、设置齿轮；侧栏绘制时在查找左侧还包括“在编辑器中打开
    /// COMMITS”的 `↗`。
    fn paint_header_buttons(
        &mut self,
        cx: &ViewCx,
        row: Rect,
        buf: &mut Buffer,
        show_open_editor: bool,
    ) {
        self.filter_area = Rect::default();
        self.find_area = Rect::default();
        self.settings_area = Rect::default();
        self.open_editor_area = Rect::default();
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

        // “按 commit 号或提交信息查找”入口放在齿轮左侧一格、中间空一格；标题行太窄
        // 放不下时退回只有过滤与齿轮的旧布局。
        let find_x = gear_x.saturating_sub(2);
        let show_find = find_x > icon_x && find_x < gear_x;
        let mut filter_right = if show_find { find_x } else { gear_x };
        if show_find {
            let find_rect = Rect {
                x: find_x,
                y: row.y,
                width: 1,
                height: 1,
            };
            self.find_area = find_rect;
            if self.find_active {
                // 与过滤激活态一致：蓝色方块中的查找图标。
                let style = Style::default()
                    .bg(cx.theme.accent())
                    .fg(cx.theme.accent_contrast_fg())
                    .add_modifier(Modifier::BOLD);
                let mut icon_buf = [0u8; 4];
                buf.set_string(find_x, row.y, FIND_ICON.encode_utf8(&mut icon_buf), style);
            } else {
                let find_hovered = crate::widgets::hover::contains(find_rect, cx.pointer);
                crate::widgets::header_pill::render(
                    buf,
                    find_x,
                    row.y,
                    FIND_ICON,
                    cx.theme,
                    find_hovered,
                );
            }
        }
        // 侧栏的 `↗` 位于查找图标左侧、中间留一格；编辑器标签页和只读分栏
        // 不画它，窄到放不下时也隐藏，绝不压住查找/过滤入口。
        if show_open_editor
            && show_find
            && let Some(open_x) = find_x.checked_sub(2)
            && open_x > icon_x
        {
            let open_rect = Rect {
                x: open_x,
                y: row.y,
                width: 1,
                height: 1,
            };
            self.open_editor_area = open_rect;
            let open_hovered = crate::widgets::hover::contains(open_rect, cx.pointer);
            crate::widgets::header_pill::render(
                buf,
                open_x,
                row.y,
                OPEN_EDITOR_ICON,
                cx.theme,
                open_hovered,
            );
            filter_right = open_x;
        }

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
        let avail = usize::from(filter_right.saturating_sub(1).saturating_sub(summary_x));
        let summary_text = if avail >= 2 {
            crate::widgets::commit_filter::ellipsize(&joined, avail)
        } else {
            String::new()
        };
        // 过滤入口热区从图标延伸到查找/齿轮左侧整段：点击/悬浮摘要、空白
        // 都能打开分支过滤，避免只有图标一格可点、点到旁边空白就误触
        // COMMITS 折叠。
        self.filter_area = Rect {
            x: icon_x,
            y: row.y,
            width: filter_right.saturating_sub(icon_x).max(1),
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

    /// 在侧栏的 COMMITS 区域绘制：标题行带“在编辑器中打开 COMMITS”的 `↗`。
    pub fn draw(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        self.draw_inner(cx, area, buf, true);
    }

    /// 在编辑器标签页里绘制 COMMITS：已在编辑器中，标题行不再画 `↗`。
    pub fn draw_editor(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer) {
        self.draw_inner(cx, area, buf, false);
    }

    fn draw_inner(&mut self, cx: &ViewCx, area: Rect, buf: &mut Buffer, show_open_editor: bool) {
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
        self.find_area = Rect::default();
        self.settings_area = Rect::default();
        self.open_editor_area = Rect::default();
        self.working_tree_area = Rect::default();
        self.visible_rows = 0;
        self.last_rail_cols = 0;
        self.last_image_mode = false;
        self.clipped.clear();
        if inner.height == 0 || inner.width == 0 {
            return;
        }
        let inner = Rect {
            x: inner.x + CONTENT_INDENT.min(inner.width),
            width: inner.width.saturating_sub(CONTENT_INDENT),
            ..inner
        };
        if inner.width == 0 {
            return;
        }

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
            &[],
            // 折叠后没有 body 行可显示焦点，由标题行表示 COMMITS 持有按键；
            // 展开时 body 第一行固定是 working tree，始终有可显示焦点的行。
            crate::widgets::hover::contains(header_row, cx.pointer)
                || (self.has_keys && self.collapsed),
        );
        self.last_header_row = header_y;
        self.last_header_x = inner.x;
        self.last_header_w = inner.width;
        self.paint_header_buttons(cx, header_row, buf, show_open_editor);

        if self.collapsed || inner.height < 2 {
            return;
        }

        let body_y = header_y + 1;
        let body_h = inner.height - 1;

        // 图形模式（Kitty/iTerm2/Sixel 内联图片）：每 lane 占 2 列并在左右
        // 留边距，图片后留 1 列空隙再起徽章/摘要。面板窄到放不下图片与
        // 最小摘要宽度，或不支持图片协议时，走字符图回退。
        //
        // 字符回退模式下每个提交占两行（节点行 + 连线行）：相邻提交如果
        // 都只占一行，同列的两个 `●` 之间没有任何单元格可以放 `│`，连续
        // 提交之间看起来就完全没有线。连线行把上下两个节点连起来。
        let image_mode = commit_graph_image_mode(&self.rows, Some(inner.width));
        let row_h: u16 = if image_mode { 1 } else { 2 };
        self.row_height = row_h;
        // body 第一项固定绘制 `working tree`，commit 项从下一项开始滚动。
        let wt_h = row_h.min(body_h);
        self.first_row_y = body_y.saturating_add(wt_h);
        self.viewport_rows = body_h.saturating_sub(wt_h) / row_h;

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
                y: self.first_row_y,
                width: 1,
                height: self.viewport_rows.saturating_mul(row_h),
            },
            self.rows.len(),
            self.viewport_rows as usize,
            self.scroll,
        );
        let content_w = inner.width.saturating_sub(u16::from(bar.is_some()));
        // 行尾保留 1 列空白：COMMITS 面板与侧栏外框共宽，最后一列是侧栏
        // 右边框（或滚动条所在列），右侧数据列不能画到这一列上。
        let row_area_w = content_w.saturating_sub(1);

        let visible_pre = if self.viewport_rows == 0 || self.rows.is_empty() {
            0usize
        } else {
            (self.viewport_rows as usize).min(self.rows.len().saturating_sub(self.scroll))
        };
        let lanes_pre = if self.rows.is_empty() {
            1usize
        } else {
            self.rows
                .iter()
                .skip(self.scroll)
                .take(visible_pre)
                .map(|r| r.cells.len())
                .max()
                .unwrap_or(1)
                .max(1)
        };
        let image_cols = (lanes_pre as u16).saturating_mul(2).saturating_add(1);
        let image_prefix = image_cols.saturating_add(1);
        self.last_rail_x = inner.x;
        self.last_rail_cols = if image_mode {
            image_cols
        } else {
            lanes_pre.min(u16::MAX as usize) as u16
        };
        self.last_image_mode = image_mode;
        let wt_node_rgb = cx.theme.color_rgb(cx.theme.ui(COLOR_DIM));
        // 图片模式下图片自带 rail 区的行背景：hover 只给右侧文字区铺底色，
        // 不改变 rail 区背景，否则鼠标在行间移动会每帧触发图片重发（Sixel
        // 重编码/终端重绘都很慢），造成鼠标不跟手。选中/比较高亮仍是整行。
        let hover_fill_rect = |rect: Rect| -> Rect {
            if image_mode {
                Rect {
                    x: inner.x.saturating_add(image_prefix),
                    width: content_w.saturating_sub(image_prefix),
                    ..rect
                }
            } else {
                rect
            }
        };

        // 固定在顶部的 working tree 项：点击回到可编辑的工作区视图，也可作为
        // 比较的右端（working tree 始终在右侧）。字符回退时占节点行 + 连线行。
        let wt_rect = Rect {
            x: inner.x,
            y: body_y,
            width: content_w,
            height: wt_h,
        };
        self.working_tree_area = wt_rect;
        let wt_picked = self.selected_working;
        let wt_compare_mark = if self.compare_peer_working {
            Some(peer_mark)
        } else {
            None
        };
        if image_mode {
            // 图片模式下 rail 区背景由图片自带；状态底色只铺文字区，避免
            // 点击/比较只改一行背景就触发整图重绘（Sixel 重编码很慢）。
            let fill = hover_fill_rect(wt_rect);
            if wt_picked {
                let band = match tones {
                    Some(t) => crate::gradient::rgb_color(
                        crate::widgets::surface::selected_row_fill(
                            t,
                            t.chrome,
                            cx.focused && self.has_keys,
                        ),
                    ),
                    None => cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78)),
                };
                if fill.width > 0 {
                    buf.set_style(fill, Style::default().bg(band));
                }
            } else if wt_compare_mark.is_some() {
                if fill.width > 0 {
                    buf.set_style(fill, Style::default().bg(compare_bg));
                }
            } else if let Some(bg) =
                crate::widgets::hover::row_hover_bg(wt_rect, cx.pointer, cx.theme)
            {
                if fill.width > 0 {
                    buf.set_style(fill, Style::default().bg(bg));
                }
            }
        } else if wt_picked {
            match tones {
                Some(t) => crate::widgets::surface::paint_selected_row(
                    buf,
                    Rect {
                        x: area.x,
                        width: wt_rect.right().saturating_sub(area.x),
                        ..wt_rect
                    },
                    t,
                    t.chrome,
                    cx.focused && self.has_keys,
                ),
                None => buf.set_style(
                    wt_rect,
                    Style::default().bg(cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78))),
                ),
            }
        } else if wt_compare_mark.is_some() {
            buf.set_style(
                Rect {
                    x: area.x,
                    width: wt_rect.right().saturating_sub(area.x),
                    ..wt_rect
                },
                Style::default().bg(compare_bg),
            );
        } else if let Some(bg) = crate::widgets::hover::row_hover_bg(wt_rect, cx.pointer, cx.theme)
        {
            let fill = hover_fill_rect(wt_rect);
            if fill.width > 0 {
                buf.set_style(fill, Style::default().bg(bg));
            }
        }
        if let Some(mark) = wt_compare_mark {
            for dy in 0..wt_rect.height {
                let cell = &mut buf[(area.x, body_y + dy)];
                cell.set_symbol(crate::widgets::surface::ROW_BAR);
                cell.set_fg(mark);
            }
        }
        if image_mode {
            let wt_spans = vec![
                Span::raw(crate::commit_graph_image::rail_prefix(image_cols)),
                Span::styled(
                    WORKING_TREE_LABEL,
                    Style::default().fg(cx.theme.ui(COLOR_SUMMARY)),
                ),
            ];
            Paragraph::new(Line::from(wt_spans)).render(
                Rect {
                    width: row_area_w,
                    height: 1,
                    ..wt_rect
                },
                buf,
            );
        } else {
            let wt_spans = vec![
                Span::styled("\u{25cf} ", Style::default().fg(cx.theme.ui(COLOR_DIM))),
                Span::styled(
                    WORKING_TREE_LABEL,
                    Style::default().fg(cx.theme.ui(COLOR_SUMMARY)),
                ),
            ];
            Paragraph::new(Line::from(wt_spans)).render(
                Rect {
                    width: row_area_w,
                    height: 1,
                    ..wt_rect
                },
                buf,
            );
            // working tree 节点的连线行：首条可见提交在 lane 0 有纵向轨道
            // 时画 `│`，把 working tree 与下方提交链连起来；否则不悬空画线。
            let lane0_vertical = self
                .rows
                .get(self.scroll)
                .and_then(|r| r.cells.first())
                .is_some_and(|&(ch, _)| rail_continues_below(ch, true));
            if wt_h >= 2 && lane0_vertical {
                let cell = &mut buf[(inner.x, body_y + 1)];
                cell.set_symbol("│");
                cell.set_fg(lane_color(self.lane_color_index(0)));
            }
        }

        if self.rows.is_empty() {
            // 空图只显示一行 Loading / No commits；字符回退下该行不占
            // 完整的双行提交项，必须在 viewport_rows == 0 的早退之前绘制。
            // 面板被 pinned_height / max_graph 压得很矮时 working tree
            // 会占满 body，这时消息行落在面板外，不能往相邻面板里画。
            let msg = if self.loaded { "No commits" } else { "Loading" };
            let (msg_x, msg_w) = if image_mode {
                (
                    inner.x.saturating_add(image_prefix),
                    row_area_w.saturating_sub(image_prefix),
                )
            } else {
                (inner.x, row_area_w)
            };
            if self.first_row_y < body_y.saturating_add(body_h) && msg_w > 0 {
                Paragraph::new(Line::from(Span::styled(
                    msg,
                    Style::default().fg(cx.theme.ui(COLOR_DIM)),
                )))
                .render(
                    Rect {
                        x: msg_x,
                        y: self.first_row_y,
                        width: msg_w,
                        height: 1,
                    },
                    buf,
                );
            }
            if image_mode {
                crate::commit_graph_image::push_request(GraphImageRequest {
                    x: inner.x,
                    y: body_y,
                    cols: image_cols,
                    rows: 1,
                    nodes: vec![GraphImageNode {
                        row: 0,
                        lane: 0,
                        rgb: wt_node_rgb,
                    }],
                    edges: Vec::new(),
                    bg_rows: Vec::new(),
                });
            }
            return;
        }
        if self.viewport_rows == 0 {
            if image_mode {
                crate::commit_graph_image::push_request(GraphImageRequest {
                    x: inner.x,
                    y: body_y,
                    cols: image_cols,
                    rows: 1,
                    nodes: vec![GraphImageNode {
                        row: 0,
                        lane: 0,
                        rgb: wt_node_rgb,
                    }],
                    edges: Vec::new(),
                    bg_rows: Vec::new(),
                });
            }
            return;
        }

        let visible = visible_pre;
        self.visible_rows = visible as u16;
        // Rails align across rows: pad every row's rail run to the widest
        // visible one so subjects start in one column.
        let rail_w = if image_mode {
            usize::from(image_cols)
        } else {
            lanes_pre
        };
        let prefix_est = if image_mode {
            image_prefix
        } else {
            PLAIN_PREFIX_COLS
        };
        // 右侧数据列：提交人、短 commit 号与日期（北京时间）。按可见行的最大
        // 显示宽度对齐；宽度不足时先省掉日期，再压缩提交人列，最后才只保留
        // 短 hash 列（或退回只画左侧摘要）。日期格式与当年判断在每帧取一次
        // 当前时间，保证同一屏所有行一致。
        let now_unix = crate::git::current_unix_seconds();
        let mut author_cols = self
            .rows
            .iter()
            .skip(self.scroll)
            .take(visible)
            .map(|r| {
                unicode_width::UnicodeWidthStr::width(r.commit.author.as_str())
                    .min(usize::from(AUTHOR_MAX_COLS)) as u16
            })
            .max()
            .unwrap_or(0);
        let hash_cols = self
            .rows
            .iter()
            .skip(self.scroll)
            .take(visible)
            .map(|r| unicode_width::UnicodeWidthStr::width(r.commit.short_hash.as_str()) as u16)
            .max()
            .unwrap_or(0);
        let mut date_cols = self
            .rows
            .iter()
            .skip(self.scroll)
            .take(visible)
            .map(|r| {
                unicode_width::UnicodeWidthStr::width(
                    crate::git::commit_date_label(r.commit.timestamp, now_unix).as_str(),
                ) as u16
            })
            .max()
            .unwrap_or(0);
        // 全局先按面板宽度选出最多能容纳的右侧列档位；逐行再按轨道与徽章
        // 前缀宽度降级。
        let mut right_kind: Option<RightColumnsKind> = None;
        if hash_cols > 0 {
            let full_w = MIN_SUMMARY_COLS
                .saturating_add(prefix_est)
                .saturating_add(1)
                .saturating_add(author_cols)
                .saturating_add(1)
                .saturating_add(hash_cols)
                .saturating_add(1)
                .saturating_add(date_cols);
            let author_hash_w = MIN_SUMMARY_COLS
                .saturating_add(prefix_est)
                .saturating_add(1)
                .saturating_add(author_cols)
                .saturating_add(1)
                .saturating_add(hash_cols);
            let squeezed_w = MIN_SUMMARY_COLS
                .saturating_add(prefix_est)
                .saturating_add(1)
                .saturating_add(AUTHOR_MIN_COLS)
                .saturating_add(1)
                .saturating_add(hash_cols);
            let hash_only_w = MIN_SUMMARY_COLS
                .saturating_add(prefix_est)
                .saturating_add(1)
                .saturating_add(hash_cols);
            if author_cols > 0 && row_area_w >= full_w {
                // 宽面板：摘要 + 提交人 + 短 hash + 日期 全部可显示。
                right_kind = Some(RightColumnsKind::AuthorHashDate);
            } else if author_cols > 0 && row_area_w >= author_hash_w {
                // 中等宽度：先省掉最右侧的日期列，保留提交人与短 hash。
                date_cols = 0;
                right_kind = Some(RightColumnsKind::AuthorHash);
            } else if author_cols > 0 && row_area_w >= squeezed_w {
                // 窄面板：把提交人列压缩到剩余空间，仍保证无徽标行摘要
                // 文本至少 MIN_SUMMARY_COLS 列（含固定前缀预留）。
                let squeezed = row_area_w
                    .saturating_sub(MIN_SUMMARY_COLS)
                    .saturating_sub(prefix_est)
                    .saturating_sub(hash_cols)
                    .saturating_sub(2);
                author_cols = squeezed.min(AUTHOR_MAX_COLS);
                date_cols = 0;
                right_kind = Some(RightColumnsKind::AuthorHash);
            } else {
                // 提交人列放不下：隐藏提交人与日期，仅在宽度足够时保留短 hash。
                author_cols = 0;
                date_cols = 0;
                if row_area_w >= hash_only_w {
                    right_kind = Some(RightColumnsKind::Hash);
                }
            }
        }

        for row in 0..visible {
            let index = self.scroll + row;
            let graph_row = &self.rows[index];
            let y = self.first_row_y + (row as u16).saturating_mul(row_h);
            let row_rect = Rect {
                x: inner.x,
                y,
                width: content_w,
                height: row_h,
            };
            // The picked row: the change list's selected-row anatomy, the
            // band (greyed while COMMITS has not the keys) on a card, the
            // list blue on a plain panel.
            let picked = !self.selected_working && self.selected == Some(index);
            // 比较基准/对象的左侧色条；基准优先，避免异常重叠状态。
            let compare_mark = if self.compare_anchor == Some(index) {
                Some(anchor_mark)
            } else if !self.compare_peer_working && self.compare_peer == Some(index) {
                Some(peer_mark)
            } else {
                None
            };
            if image_mode {
                // 图片模式下选中/比较高亮也只铺文字区：rail 区背景保持
                // 面板默认色，点击选中不会让 Sixel/iTerm2 整张图重发。
                let fill = hover_fill_rect(row_rect);
                if picked {
                    let band = match tones {
                        Some(t) => crate::gradient::rgb_color(
                            crate::widgets::surface::selected_row_fill(
                                t,
                                t.chrome,
                                cx.focused && self.has_keys,
                            ),
                        ),
                        None => cx.theme.ui(Color::Rgb(0x26, 0x4f, 0x78)),
                    };
                    if fill.width > 0 {
                        buf.set_style(fill, Style::default().bg(band));
                    }
                } else if compare_mark.is_some() {
                    if fill.width > 0 {
                        buf.set_style(fill, Style::default().bg(compare_bg));
                    }
                } else if let Some(bg) =
                    crate::widgets::hover::row_hover_bg(row_rect, cx.pointer, cx.theme)
                {
                    if fill.width > 0 {
                        buf.set_style(fill, Style::default().bg(bg));
                    }
                }
            } else if picked {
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
                let fill = hover_fill_rect(row_rect);
                if fill.width > 0 {
                    buf.set_style(fill, Style::default().bg(bg));
                }
            }
            if let Some(mark) = compare_mark {
                for dy in 0..row_rect.height {
                    let cell = &mut buf[(area.x, y + dy)];
                    cell.set_symbol(crate::widgets::surface::ROW_BAR);
                    cell.set_fg(mark);
                }
            }
            let mut spans: Vec<Span> = Vec::new();
            if image_mode {
                // rail 图形由内联图片覆盖；文本层只留专用占位符，避免
                // 全局面板接缝覆盖图片区域（flush 前还原为空格）。
                spans.push(Span::raw(crate::commit_graph_image::rail_prefix(
                    image_cols,
                )));
            } else {
                for (col, &(ch, color_lane)) in graph_row.cells.iter().enumerate() {
                    spans.push(Span::styled(
                        ch.to_string(),
                        Style::default().fg(lane_color(self.cell_color_index(col, color_lane))),
                    ));
                }
                for _ in graph_row.cells.len()..rail_w + 1 {
                    spans.push(Span::raw(" "));
                }
                // 连线行：把该行处理后仍然向下延续的 lane 画到底部，
                // 让本项节点与下一项节点（同 lane 或分叉后的 lane）之间
                // 有连续的 `│`。
                if row_h > 1 {
                    let has_parent = !graph_row.commit.parents.is_empty();
                    for (lane, &(ch, color_lane)) in graph_row.cells.iter().enumerate() {
                        if !rail_continues_below(ch, has_parent) {
                            continue;
                        }
                        // 窄面板里并发 lane 可能超过摘要区宽度：Pargraph 会
                        // 安全裁剪节点行，连线行也必须裁剪，不能越过滚动条
                        // 列、侧栏边框或屏幕右缘直接索引 Buffer。
                        if lane >= usize::from(row_area_w) {
                            continue;
                        }
                        let Some(col) = inner.x.checked_add(lane as u16) else {
                            continue;
                        };
                        // 只改符号与前景色，保留选中/比较/悬停行已经铺好
                        // 的背景，否则连线行会从高亮里缺一块。
                        let cell = &mut buf[(col, y + 1)];
                        cell.set_symbol("│");
                        cell.set_fg(lane_color(self.cell_color_index(lane, color_lane)));
                    }
                }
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
            let prefix_w: u16 = spans
                .iter()
                .map(|s| unicode_width::UnicodeWidthStr::width(s.content.as_ref()) as u16)
                .fold(0u16, u16::saturating_add);
            spans.push(Span::styled(
                graph_row.commit.summary.clone(),
                Style::default().fg(cx.theme.ui(COLOR_SUMMARY)),
            ));
            // 摘要至少还要保留 MIN_SUMMARY_COLS 列（短摘要则要求完整可见）：
            // 轨道与分支徽章太长时，按“日期 → 提交人 → 短 hash”的顺序逐级
            // 收起右侧列，仍不够则本行只画摘要，不能把摘要挤到不可读。
            let summary_text_w =
                unicode_width::UnicodeWidthStr::width(graph_row.commit.summary.as_str()) as u16;
            let need_summary_w =
                prefix_w.saturating_add(summary_text_w.min(MIN_SUMMARY_COLS));
            let mut columns: Option<RowColumns> = None;
            if let Some(kind) = right_kind {
                let candidates: &[RightColumnsKind] = match kind {
                    RightColumnsKind::AuthorHashDate => &[
                        RightColumnsKind::AuthorHashDate,
                        RightColumnsKind::AuthorHash,
                        RightColumnsKind::Hash,
                    ],
                    RightColumnsKind::AuthorHash => &[
                        RightColumnsKind::AuthorHash,
                        RightColumnsKind::Hash,
                    ],
                    RightColumnsKind::Hash => &[RightColumnsKind::Hash],
                };
                for &candidate in candidates {
                    let row_author_cols = match candidate {
                        RightColumnsKind::Hash => 0,
                        _ => author_cols,
                    };
                    let row_date_cols = match candidate {
                        RightColumnsKind::AuthorHashDate => date_cols,
                        _ => 0,
                    };
                    let (author_left, hash_left, date_left, summary_w) = place_right_columns(
                        row_area_w,
                        row_author_cols,
                        hash_cols,
                        row_date_cols,
                    );
                    if summary_w >= need_summary_w {
                        columns = Some(RowColumns {
                            author: row_author_cols > 0,
                            date: row_date_cols > 0,
                            author_left,
                            hash_left,
                            date_left,
                            summary_w,
                        });
                        break;
                    }
                }
            }
            let line = Line::from(spans);
            if let Some(cols) = columns {
                if cols.summary_w > 0 {
                    let clipped = line.width() > usize::from(cols.summary_w);
                    if clipped {
                        self.clipped.push(self.scroll + row);
                    }
                    Paragraph::new(line).render(
                        Rect {
                            x: row_rect.x,
                            y,
                            width: cols.summary_w,
                            height: 1,
                        },
                        buf,
                    );
                    // 必须在 render 之后打省略号：Paragraph 渲染会覆盖同一格。
                    if clipped {
                        crate::widgets::surface::mark_clipped(
                            buf,
                            row_rect.x,
                            y,
                            cols.summary_w,
                        );
                    }
                }
                if cols.author {
                    let author = crate::widgets::commit_filter::ellipsize(
                        &graph_row.commit.author,
                        usize::from(author_cols),
                    );
                    let author_w =
                        unicode_width::UnicodeWidthStr::width(author.as_str()) as u16;
                    buf.set_string(
                        row_rect.x + cols.author_left + author_cols.saturating_sub(author_w),
                        y,
                        &author,
                        Style::default().fg(cx.theme.ui(COLOR_AUTHOR)),
                    );
                }
                if cols.date {
                    let date =
                        crate::git::commit_date_label(graph_row.commit.timestamp, now_unix);
                    let date_w = unicode_width::UnicodeWidthStr::width(date.as_str()) as u16;
                    buf.set_string(
                        row_rect.x + cols.date_left + date_cols.saturating_sub(date_w),
                        y,
                        &date,
                        Style::default().fg(cx.theme.ui(COLOR_DIM)),
                    );
                }
                let hash_w = unicode_width::UnicodeWidthStr::width(
                    graph_row.commit.short_hash.as_str(),
                ) as u16;
                if !graph_row.commit.short_hash.is_empty() {
                    buf.set_string(
                        row_rect.x + cols.hash_left + hash_cols.saturating_sub(hash_w),
                        y,
                        &graph_row.commit.short_hash,
                        Style::default().fg(cx.theme.ui(COLOR_HASH)),
                    );
                }
            } else {
                // 放不下任何右侧列时只画左侧；宽度停在行尾保留列之前，
                // 避免轨道+徽章+长摘要把最后一个字符写到侧栏右边框/滚动条列。
                let clipped = line.width() > usize::from(row_area_w);
                if clipped {
                    self.clipped.push(self.scroll + row);
                }
                Paragraph::new(line).render(
                    Rect {
                        width: row_area_w,
                        height: 1,
                        ..row_rect
                    },
                    buf,
                );
                // 必须在 render 之后打省略号：Paragraph 渲染会覆盖同一格。
                if clipped {
                    crate::widgets::surface::mark_clipped(buf, row_rect.x, y, row_area_w);
                }
            }
        }

        if image_mode {
            crate::commit_graph_image::push_request(build_graph_image_request(
                &self.rows,
                self.scroll,
                visible,
                inner.x,
                body_y,
                image_cols,
                wt_node_rgb,
                &self.lane_color_overrides,
            ));
        }

        if let Some(metrics) = bar {
            self.last_scrollbar = metrics.area;
            scrollbar::render_vertical_on_chrome(buf, metrics, cx.focused, cx.theme);
        }
    }
}

/// 把当前可见的提交图整理成 rail 图片请求：节点、边（含视口上方进入的
/// 竖线与向下延伸出视口的部分）。图片行 0 是固定的 working tree 行，
/// 提交行从图片行 1 开始；每行背景色由 post-draw flush 从最终帧读取。
fn build_graph_image_request(
    rows: &[GraphRow],
    scroll: usize,
    visible: usize,
    x: u16,
    y: u16,
    cols: u16,
    worktree_rgb: (u8, u8, u8),
    lane_color_overrides: &BTreeMap<usize, usize>,
) -> GraphImageRequest {
    let lane_rgb_of = |lane: usize| {
        lane_rgb(
            lane_color_overrides
                .get(&lane)
                .copied()
                .unwrap_or(lane),
        )
    };
    let image_rows = 1u16 + visible as u16;

    let mut nodes = Vec::with_capacity(visible + 1);
    nodes.push(GraphImageNode {
        row: 0,
        lane: 0,
        rgb: worktree_rgb,
    });
    for (offset, row) in rows.iter().skip(scroll).take(visible).enumerate() {
        nodes.push(GraphImageNode {
            row: 1 + offset as i32,
            lane: row.node_lane.min(u16::MAX as usize) as u16,
            rgb: lane_rgb_of(row.node_lane),
        });
    }

    let last_image_row = i64::from(image_rows) - 1;
    let scroll_i = scroll as i64;
    let mut edges = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let from_row = 1 + index as i64 - scroll_i;
        if from_row > last_image_row {
            break;
        }
        for (parent, carry_lane) in row.parent_rows.iter().zip(row.parent_lanes.iter()) {
            let to_row = parent.map(|p| 1 + p as i64 - scroll_i);
            // 图片行 0 是固定的 working tree 行，父提交在首行提交之上时
            // 这条边完全在视口之外，不能画进 working tree 行。
            if to_row.is_some_and(|to| to < 1) {
                continue;
            }
            let end_lane = parent
                .and_then(|p| rows.get(p))
                .map(|parent_row| parent_row.node_lane.min(u16::MAX as usize) as u16);
            edges.push(GraphImageEdge {
                from_row: from_row.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                from_lane: row.node_lane.min(u16::MAX as usize) as u16,
                carry_lane: (*carry_lane).min(u16::MAX as usize) as u16,
                to_row: to_row.map(|to| to.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
                end_lane,
                rgb: lane_rgb_of(*carry_lane),
            });
        }
    }

    GraphImageRequest {
        x,
        y,
        cols,
        rows: image_rows,
        nodes,
        edges,
        bg_rows: Vec::new(),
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
            timestamp: crate::git::current_unix_seconds() - 3600,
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
        crate::commit_graph_image::begin_frame(false);
        let mut p = CommitGraphPanel::new();
        let now = crate::git::current_unix_seconds();
        let mut c = commit("abc1234", &[]);
        c.refs = vec!["HEAD -> main".to_string()];
        c.summary = "feat: first".to_string();
        c.timestamp = now - 3600;
        p.set_rows(layout_graph(vec![c]));
        let area = Rect {
            x: 0,
            y: 0,
            width: 46,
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
        assert!(text.contains("working tree"), "got:\n{text}");
        assert!(text.contains('●'), "got:\n{text}");
        assert!(text.contains("feat: first"), "got:\n{text}");
        assert!(text.contains("main"), "got:\n{text}");
        assert!(text.contains("vitali87"), "got:\n{text}");
        assert!(text.contains("abc1234"), "got:\n{text}");
        let expected_date =
            crate::git::commit_date_label(now - 3600, crate::git::current_unix_seconds());
        assert!(text.contains(&expected_date), "got:\n{text}");
        assert!(!text.contains("ago"), "COMMITS 行不应再显示 ago：\n{text}");
        // Click mapping: header row is not a row; body 第一行固定是 working
        // tree（字符回退模式下每项两行：节点行 + 连线行），最新 commit
        // 紧跟在其后。
        assert!(p.commit_at(1).is_none(), "y=1 is the header");
        assert!(!p.working_tree_at(1), "y=1 is the header, not working tree");
        assert!(p.commit_at(2).is_none(), "y=2 is the working tree row");
        assert!(p.working_tree_at(2), "y=2 is the working tree row");
        assert!(p.commit_at(3).is_none(), "y=3 is the working tree connector row");
        assert_eq!(
            p.commit_at(4).map(|c| c.short_hash.as_str()),
            Some("abc1234")
        );
    }

    #[test]
    fn desired_height_honors_a_dragged_pin_and_the_collapsed_floor() {
        crate::commit_graph_image::begin_frame(true);
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![commit("abc1234", &[])]));
        assert_eq!(
            p.desired_height(40),
            4,
            "header, working tree row, one commit row, top border"
        );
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
        crate::commit_graph_image::begin_frame(true);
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
    fn a_clipped_subject_ends_in_an_ellipsis_and_reports_itself() {
        crate::commit_graph_image::begin_frame(false);
        let mut p = CommitGraphPanel::new();
        let mut long = commit("aaa1111", &["bbb2222"]);
        long.summary = "feat: a subject far too long to fit in this narrow panel".to_string();
        p.set_rows(layout_graph(vec![long.clone(), commit("bbb2222", &[])]));
        let area = Rect::new(0, 0, 30, 6);
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        assert!(
            (0..area.height).any(|y| (0..area.width).any(|x| buf[(x, y)].symbol() == "\u{2026}"))
        );
        // 字符回退模式每项两行：working tree 之后是第一个 commit 的节点行；
        // 按实际命中找到那一行，避免依赖固定几何。
        let commit_y = (area.y..area.bottom())
            .find(|&y| p.commit_at(y).is_some())
            .expect("应能命中最新 commit 行");
        // 摘要列被截断后该列末尾应保留省略号（同一行后面还有作者列与
        // 短 hash 列，不能断言整行以省略号结尾）；省略号在 render 之后
        // 写入才不会被 Paragraph 覆盖回原字符。
        let row_text: String = (area.x..area.right())
            .map(|x| buf[(x, commit_y)].symbol())
            .collect();
        assert!(
            row_text.contains("feat: a sub\u{2026}"),
            "截断摘要列应以省略号收尾：{row_text:?}"
        );
        assert_eq!(
            p.clipped_subject_at_y(commit_y).as_deref(),
            Some(long.summary.as_str())
        );
        assert_eq!(p.clipped_subject_at_y(commit_y + 2), None);
        p.clear();
        assert_eq!(p.clipped_subject_at_y(commit_y), None);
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
        assert_eq!(p.find_area.width, 1, "标题行显示按 commit 号或提交信息查找入口");
        assert_eq!(p.find_area.x, p.settings_area.x - 2, "查找入口在齿轮左侧");
        assert_eq!(
            p.open_editor_area.width, 1,
            "侧栏标题行显示 ↗ 打开编辑器按钮"
        );
        assert_eq!(
            p.open_editor_area.x,
            p.find_area.x - 2,
            "↗ 位于查找入口左侧、中间空一格"
        );
        assert_eq!(
            buf[(p.open_editor_area.x, p.open_editor_area.y)].symbol(),
            "↗"
        );
        assert_eq!(
            p.filter_area.width,
            p.open_editor_area.x - p.filter_area.x,
            "未过滤时热区从图标延伸到 ↗ 按钮左侧整段空白"
        );
        assert_eq!(p.filter_area.height, 1);
        assert_eq!(p.settings_area.width, 1);
        assert_eq!(p.settings_area.height, 1);
        assert_eq!(
            p.settings_area.x,
            p.last_header_x + p.last_header_w - 2,
            "齿轮贴标题行最右端"
        );
        assert!(p.filter_area.x < p.find_area.x);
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
            p.click_filter_button(p.open_editor_area.x - 1, icon_y),
            "热区一直延伸到 ↗ 按钮左侧一格"
        );
        assert!(
            !p.click_filter_button(p.open_editor_area.x, p.open_editor_area.y),
            "↗ 按钮不并入过滤热区"
        );
        assert!(p.click_open_editor_button(p.open_editor_area.x, p.open_editor_area.y));
        assert!(!p.click_find_button(p.open_editor_area.x, p.open_editor_area.y));
        assert!(!p.click_open_editor_button(icon_x, icon_y));
        assert!(
            !p.click_filter_button(p.find_area.x, p.find_area.y),
            "查找按钮属于查找入口，不并入过滤热区"
        );
        assert!(p.click_find_button(p.find_area.x, p.find_area.y));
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
            "查找按钮与齿轮之间留一格空白"
        );
        assert_eq!(
            buf[(p.find_area.x - 1, icon_y)].symbol(),
            " ",
            "↗ 与查找按钮之间留一格空白"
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
            p.open_editor_area.x - p.filter_area.x,
            "过滤生效时热区仍覆盖图标到 ↗ 按钮前整段"
        );
        assert!(
            p.click_filter_button(p.open_editor_area.x - 1, p.filter_area.y),
            "摘要后的空白也能点击打开过滤"
        );
        assert!(p.filter_area.width > 1, "过滤时摘要扩大过滤命中区");
        assert!(
            p.filter_area.x + p.filter_area.width <= p.open_editor_area.x,
            "过滤命中区不能盖住 ↗ 按钮"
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
        crate::commit_graph_image::begin_frame(true);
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
        crate::commit_graph_image::begin_frame(true);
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

    /// `recenter_selected` 在可见高度变化后把当前选中 commit 重新居中，不
    /// 改变选中与比较状态；未选中或选中 working tree 时返回 false 且不改
    /// 滚动。
    #[test]
    fn recenter_selected_centers_picked_commit_and_keeps_compare() {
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

        assert!(!p.recenter_selected(), "没有选中时返回 false");
        p.select_working_tree();
        assert!(!p.recenter_selected(), "选中 working tree 时返回 false");
        assert!(p.selected_working_tree());
        assert_eq!(p.scroll, 0);

        // 模拟编辑器大视口里普通点击 c25（仅保证可见，scroll 可停在顶部），
        // 随后切回较小侧栏调用 recenter_selected 重新居中。
        p.select(25);
        p.scroll = 0;
        p.set_compare_pair("c10", "c20");
        assert!(p.recenter_selected());
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("c25"));
        assert_eq!(p.scroll, 25 - half);
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("c10"));
        assert_eq!(p.compare_peer().map(|c| c.hash.as_str()), Some("c20"));
        let mut centered = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut centered);
        assert_eq!(p.scroll, 25 - half, "绘制后仍保持选中提交居中");
        assert_eq!(p.selected_row(), Some(25));

        // 手动滚动离开居中后再次调用可重新居中。
        p.scroll_down(2);
        assert_ne!(p.scroll, 25 - half);
        assert!(p.recenter_selected());
        assert_eq!(p.scroll, 25 - half);
    }

    /// 顶部固定的 working tree 行在空图/加载中也存在；键盘选择可在它和
    /// commit 行之间移动，刷新后保持选中；`clear()` 清除它。
    #[test]
    fn working_tree_row_is_always_first_and_navigates_with_commits() {
        crate::commit_graph_image::begin_frame(true);
        let mut p = CommitGraphPanel::new();
        let area = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 6,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        let wt_y = (area.y..area.bottom())
            .find(|&y| p.working_tree_at(y))
            .expect("空 COMMITS 也绘制固定的 working tree 行");
        let row: String = (0..area.width).map(|x| buf[(x, wt_y)].symbol()).collect();
        assert!(row.contains("working tree"), "got: {row:?}");
        assert!(p.selected_row().is_none() && !p.has_selection());
        assert!(!p.working_tree_at(wt_y + 1), "空图没有 commit 行");

        // 空图中选择 working tree；下移仍停在唯一的第一行。
        p.select_working_tree();
        assert!(p.selected_working_tree() && p.has_selection());
        assert!(p.selected_commit().is_none());
        p.move_selection(1);
        assert!(p.selected_working_tree());

        p.set_rows(layout_graph(vec![commit("a", &["b"]), commit("b", &[])]));
        assert!(p.selected_working_tree(), "刷新后 working tree 选中保持");
        p.move_selection(1);
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("a"));
        assert!(!p.selected_working_tree());
        p.move_selection(-1);
        assert!(p.selected_working_tree());
        p.move_selection(1);
        p.move_selection(1);
        assert_eq!(p.selected_commit().map(|c| c.hash.as_str()), Some("b"));
        p.move_selection(1);
        assert_eq!(
            p.selected_commit().map(|c| c.hash.as_str()),
            Some("b"),
            "下移在最后一行夹住"
        );
        p.select(0);
        assert!(!p.selected_working_tree());

        p.clear();
        assert!(!p.has_selection());
        assert!(!p.working_tree_at(wt_y));
    }

    /// commit ↔ working tree 比较高亮：working tree 行作为 peer（右侧），
    /// 普通选择清 peer 保 anchor；刷新保留 working peer；set_compare_pair /
    /// clear_compare 清除 working 标记。
    #[test]
    fn working_tree_compare_marks_and_refresh() {
        let mut p = CommitGraphPanel::new();
        let rows = |order: &[&str]| layout_graph(order.iter().map(|h| commit(h, &[])).collect());
        p.set_rows(rows(&["a", "b", "c"]));
        p.select(0);
        p.set_compare_working_tree("a");
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert_eq!(p.compare_peer(), None);
        assert!(p.compare_peer_working_tree());

        // 普通选择 working tree 清 peer（working tree），保留基准 a。
        p.select_working_tree();
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("a"));
        assert!(!p.compare_peer_working_tree());

        // 刷新后 commit 端按 hash 重定位，working tree 端始终保留。
        p.set_compare_working_tree("b");
        p.set_rows(rows(&["c", "b", "a"]));
        assert_eq!(p.compare_anchor().map(|c| c.hash.as_str()), Some("b"));
        assert!(p.compare_peer_working_tree());
        assert!(p.compare_peer().is_none());

        // 两 commit 比较会清除 working 标记。
        p.set_compare_pair("a", "c");
        assert!(!p.compare_peer_working_tree());
        assert_eq!(p.compare_peer().map(|c| c.hash.as_str()), Some("c"));

        // clear_compare 清掉 working 标记与两端。
        p.set_compare_working_tree("a");
        p.clear_compare();
        assert!(!p.compare_peer_working_tree());
        assert_eq!(p.compare_anchor(), None);
        assert_eq!(p.compare_peer(), None);
    }

    /// working tree 行的比较底色/色条：选中时主高亮，比较时基准与对象用
    /// 不同色条和同一比较底色（与 commit 行一致）。
    #[test]
    fn working_tree_row_draws_compare_bars_and_background() {
        crate::commit_graph_image::begin_frame(true);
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
            ]));
            p.select(1);
            p.set_compare_working_tree("a");
            let (area, buf) = paint_panel(&mut p, theme, true);
            let wt_y = p.working_tree_area.y;
            let row_y = |hash: &str| {
                (area.y..area.bottom())
                    .find(|&y| p.commit_at(y).is_some_and(|c| c.hash == hash))
                    .unwrap()
            };
            let a_y = row_y("a");
            let b_y = row_y("b");
            let wt_cell = &buf[(area.x, wt_y)];
            let a_cell = &buf[(area.x, a_y)];
            assert_eq!(wt_cell.symbol(), ROW_BAR, "working tree 作为比较对象有色条");
            assert_eq!(a_cell.symbol(), ROW_BAR, "commit 作为基准有色条");
            assert_eq!(wt_cell.fg, theme.ui(COLOR_COMPARE_PEER));
            assert_eq!(a_cell.fg, theme.ui(COLOR_COMPARE_ANCHOR));
            assert_ne!(wt_cell.fg, a_cell.fg);
            assert_eq!(
                buf[(area.x + 8, wt_y)].bg,
                buf[(area.x + 8, a_y)].bg,
                "working tree 与 commit 比较行共用次级底色"
            );
            assert_ne!(
                buf[(area.x + 8, wt_y)].bg,
                buf[(area.x + 8, b_y)].bg,
                "比较行底色不同于普通行"
            );
        }
    }

    /// 构造带指定短 hash 的提交，用于提交人/短 hash/日期列与查找测试。
    fn commit_with_short(
        hash: &str,
        short: &str,
        summary: &str,
        age_secs: i64,
        parents: &[&str],
    ) -> GraphCommit {
        let mut c = commit(hash, parents);
        c.short_hash = short.to_string();
        c.summary = summary.to_string();
        c.timestamp = crate::git::current_unix_seconds() - age_secs;
        c.age_secs = age_secs;
        c
    }

    fn screen_rows(buf: &Buffer, height: u16, width: u16) -> Vec<String> {
        (0..height).map(|y| line_symbols(buf, y, width)).collect()
    }

    /// 提交行右侧列：宽面板按 摘要 < 提交人 < short hash < 日期（北京时间，
    /// 当年 `M/D`、非当年 `YYYY/M/D`）排列；宽度不足时先隐藏日期列，再
    /// 压缩/隐藏提交人列，最后只保留 short hash 列；极窄面板退回只画左侧。
    /// 默认侧栏宽度下带分支徽标的行摘要也不能被压到不可读。
    #[test]
    fn commit_rows_show_author_short_hash_and_beijing_date() {
        crate::commit_graph_image::begin_frame(false);
        for theme in [
            crate::theme::Theme::default_theme(),
            crate::theme::Theme::BLACK,
        ] {
            let now = crate::git::current_unix_seconds();
            // 取当前时刻，保证与 now 同属北京时间当年（避免 1 月 1 日
            // 00:00–03:00 减 3 小时后落到前一年，导致“当年 M/D”断言误报）。
            let first_ts = now;
            let second_ts = now - 400 * 86_400;
            let first_date = crate::git::commit_date_label(first_ts, now);
            let second_date = crate::git::commit_date_label(second_ts, now);
            assert_eq!(first_date.matches('/').count(), 1, "当年日期应为 M/D");
            assert_eq!(second_date.matches('/').count(), 2, "非当年日期应为 YYYY/M/D");
            let mut p = CommitGraphPanel::new();
            let mut first = commit_with_short(
                "abcdef1234567890abcdef1234567890abcdef12",
                "abcdef1",
                "alpha commit",
                3 * 3600,
                &[],
            );
            first.timestamp = first_ts;
            first.age_secs = now - first_ts;
            let mut second = commit_with_short(
                "0123456789abcdef0123456789abcdef01234567",
                "0123456",
                "beta commit",
                400 * 86_400,
                &[],
            );
            second.timestamp = second_ts;
            second.age_secs = now - second_ts;
            p.set_rows(layout_graph(vec![first, second]));
            let cx = ViewCx {
                theme,
                ..ViewCx::default()
            };

            // 宽面板：四列同时显示且顺序正确，各列使用独立颜色。
            let area = Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 8,
            };
            let mut buf = Buffer::empty(area);
            p.draw(&cx, area, &mut buf);
            let rows = screen_rows(&buf, area.height, area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("alpha commit"))
                .unwrap_or_else(|| panic!("宽面板应显示摘要：{rows:?}"));
            let s = row.find("alpha commit").unwrap();
            let au = row.find("vitali87").unwrap();
            let h = row.find("abcdef1").unwrap();
            let d = row.find(&first_date).unwrap();
            assert!(
                s < au && au < h && h < d,
                "宽面板应显示 摘要 < 提交人 < hash < 日期：{row:?}"
            );
            let y = rows
                .iter()
                .position(|line| line.contains("alpha commit"))
                .unwrap() as u16;
            let author_col = row[..au].chars().count() as u16;
            assert_eq!(
                buf[(author_col, y)].fg,
                theme.ui(COLOR_AUTHOR),
                "提交人列应使用独立颜色：{row:?}"
            );
            let hash_col = row[..h].chars().count() as u16;
            assert_eq!(
                buf[(hash_col, y)].fg,
                theme.ui(COLOR_HASH),
                "短 hash 列应使用独立颜色：{row:?}"
            );
            let date_col = row[..d].chars().count() as u16;
            assert_eq!(buf[(date_col, y)].fg, theme.ui(COLOR_DIM));
            let beta_row = rows
                .iter()
                .find(|line| line.contains("beta commit"))
                .unwrap_or_else(|| panic!("宽面板应显示第二行：{rows:?}"));
            assert!(
                beta_row.contains(&second_date),
                "非当年提交应显示 {second_date:?}：{beta_row:?}"
            );

            // 选中行：提交人、短 hash 与日期单元格保留整行选中底色。
            let mut sel_p = CommitGraphPanel::new();
            let mut first = commit_with_short(
                "abcdef1234567890abcdef1234567890abcdef12",
                "abcdef1",
                "alpha commit",
                3 * 3600,
                &[],
            );
            first.timestamp = first_ts;
            first.age_secs = now - first_ts;
            let mut second = commit_with_short(
                "0123456789abcdef0123456789abcdef01234567",
                "0123456",
                "beta commit",
                400 * 86_400,
                &[],
            );
            second.timestamp = second_ts;
            second.age_secs = now - second_ts;
            sel_p.set_rows(layout_graph(vec![first, second]));
            sel_p.has_keys = true;
            sel_p.select(0);
            let mut sel_buf = Buffer::empty(area);
            sel_p.draw(&cx, area, &mut sel_buf);
            let sel_rows = screen_rows(&sel_buf, area.height, area.width);
            let sel_y = sel_rows
                .iter()
                .position(|line| line.contains("alpha commit"))
                .unwrap() as u16;
            let sel_row = &sel_rows[usize::from(sel_y)];
            let col_of = |needle: &str| -> u16 {
                sel_row[..sel_row.find(needle).unwrap()].chars().count() as u16
            };
            let summary_bg = sel_buf[(col_of("alpha commit"), sel_y)].bg;
            assert_eq!(
                sel_buf[(col_of("vitali87"), sel_y)].bg,
                summary_bg,
                "提交人单元格应保留选中背景：{sel_row:?}"
            );
            assert_eq!(
                sel_buf[(col_of("abcdef1"), sel_y)].bg,
                summary_bg,
                "short hash 单元格应保留选中背景：{sel_row:?}"
            );
            assert_eq!(
                sel_buf[(col_of(&first_date), sel_y)].bg,
                summary_bg,
                "日期单元格应保留选中背景：{sel_row:?}"
            );

            // 默认 32 列侧栏宽度：短作者名时摘要、提交人与 short hash 同时
            // 可见，日期列让位；8 列长作者名优先保证摘要可读，提交人列让位
            // 但仍保留 short hash。
            let area = Rect {
                x: 0,
                y: 0,
                width: 32,
                height: 8,
            };
            let mut buf = Buffer::empty(area);
            p.draw(&cx, area, &mut buf);
            let rows = screen_rows(&buf, area.height, area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("alpha commit"))
                .unwrap_or_else(|| panic!("32 列宽应显示摘要：{rows:?}"));
            assert!(row.contains("abcdef1"), "32 列宽应保留 short hash：{row:?}");
            assert!(
                !row.contains(&first_date),
                "空间不足时先省掉日期列，不挤压摘要：{row:?}"
            );
            assert!(!row.contains("ago"), "不应再显示 ago：{row:?}");

            let mut narrow_p = CommitGraphPanel::new();
            let mut narrow_first = commit_with_short(
                "abcdef1234567890abcdef1234567890abcdef12",
                "abcdef1",
                "alpha commit",
                3 * 3600,
                &[],
            );
            narrow_first.author = "Test".to_string();
            narrow_first.timestamp = first_ts;
            let mut narrow_second = commit_with_short(
                "0123456789abcdef0123456789abcdef01234567",
                "0123456",
                "beta commit",
                400 * 86_400,
                &[],
            );
            narrow_second.author = "Test".to_string();
            narrow_second.timestamp = second_ts;
            narrow_p.set_rows(layout_graph(vec![narrow_first, narrow_second]));
            let mut buf = Buffer::empty(area);
            narrow_p.draw(&cx, area, &mut buf);
            let rows = screen_rows(&buf, area.height, area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("alpha commit"))
                .unwrap_or_else(|| panic!("短作者 32 列宽应显示摘要：{rows:?}"));
            assert!(
                row.find("alpha commit").unwrap() < row.find("Test").unwrap()
                    && row.find("Test").unwrap() < row.find("abcdef1").unwrap(),
                "32 列宽短作者应显示 摘要 < 提交人 < short hash：{row:?}"
            );
            assert!(
                !row.contains(&first_date),
                "32 列宽日期列仍应让位：{row:?}"
            );

            // 带分支徽标的行在默认宽度下使用更短的作者名仍能完整显示
            // 摘要、提交人与 short hash（短摘要按实际宽度而不是硬性 12 列
            // 判断是否可读）。
            let badge_ts = now - 3600;
            let badge_date = crate::git::commit_date_label(badge_ts, now);
            let mut badge = commit_with_short(
                "fedcba9876543210fedcba9876543210fedcba98",
                "fedcba9",
                "feature",
                3600,
                &[],
            );
            badge.author = "Test".to_string();
            badge.timestamp = badge_ts;
            badge.refs = vec!["HEAD -> main".to_string()];
            let mut p = CommitGraphPanel::new();
            p.set_rows(layout_graph(vec![badge]));
            let mut buf = Buffer::empty(area);
            p.draw(&cx, area, &mut buf);
            let rows = screen_rows(&buf, area.height, area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("feature"))
                .unwrap_or_else(|| panic!("带徽标行仍应显示完整摘要：{rows:?}"));
            let feat_col = row
                .find("feature")
                .unwrap_or_else(|| panic!("missing feature: {row:?}"));
            let test_col = row
                .find("Test")
                .unwrap_or_else(|| panic!("missing Test: {row:?}"));
            let hash_col = row
                .find("fedcba9")
                .unwrap_or_else(|| panic!("missing fedcba9: {row:?}"));
            assert!(
                feat_col < test_col && test_col < hash_col,
                "带徽标行应显示摘要、提交人与 short hash：{row:?}"
            );
            assert!(!row.contains(&badge_date), "日期列应让位：{row:?}");
            assert!(!row.contains("ago"), "带徽标行不应显示 ago：{row:?}");

            // 30 列窄面板（扣除行尾保留列后行宽 28）：提交人列压缩到 5 列
            // （至少保留 4 列），无徽标行摘要仍保留至少 12 列；这里用户
            // vitali87 被截断为 `vita…`，日期让位。
            let squeeze_area = Rect {
                x: 0,
                y: 0,
                width: 30,
                height: 8,
            };
            let mut squeeze_p = CommitGraphPanel::new();
            let squeeze = commit_with_short(
                "fedcba9876543210fedcba9876543210fedcba98",
                "fedcba9",
                "feature",
                3600,
                &[],
            );
            squeeze_p.set_rows(layout_graph(vec![squeeze]));
            let mut buf = Buffer::empty(squeeze_area);
            squeeze_p.draw(&cx, squeeze_area, &mut buf);
            let rows = screen_rows(&buf, squeeze_area.height, squeeze_area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("feature"))
                .unwrap_or_else(|| panic!("30 列宽仍应显示摘要：{rows:?}"));
            assert!(
                row.contains("feature") && row.contains("vita…") && row.contains("fedcba9"),
                "30 列宽应压缩提交人列并保留摘要与 short hash：{row:?}"
            );
            assert!(
                !row.contains("vitali87"),
                "压缩后的提交人列不应显示全名：{row:?}"
            );
            assert!(!row.contains("ago"), "30 列宽不应显示 ago：{row:?}");

            // 行级降级优先级（在宽 60 列全列面板中，用越来越长的分支徽章
            // 挤占摘要空间）：普通行显示四列；中等前缀行先省日期、保留
            // 提交人与 hash；超长前缀行再省提交人、只留 hash。
            let mut degrade_p = CommitGraphPanel::new();
            let mut plain = commit_with_short(
                "0000000000000000000000000000000000000001",
                "0000001",
                "alpha",
                3 * 3600,
                &[],
            );
            plain.timestamp = first_ts;
            let mut author_hash_row = commit_with_short(
                "1111111111111111111111111111111111111112",
                "1111111",
                "BETA_ONE_SUMMARY_LONG",
                3 * 3600,
                &[],
            );
            author_hash_row.timestamp = first_ts;
            author_hash_row.refs = vec![format!("HEAD -> {}", "a".repeat(22))];
            let mut hash_only_row = commit_with_short(
                "2222222222222222222222222222222222222223",
                "2222222",
                "GAMMA_TWO_SUMMARY_LONG",
                3 * 3600,
                &[],
            );
            hash_only_row.timestamp = first_ts;
            hash_only_row.refs = vec![format!("HEAD -> {}", "b".repeat(27))];
            degrade_p.set_rows(layout_graph(vec![plain, author_hash_row, hash_only_row]));
            let wide_area = Rect {
                x: 0,
                y: 0,
                width: 60,
                // 字符回退每项两行：header + working tree + 3 个 commit 各
                // 两行，高度要能完整放下最后一行降级提交。
                height: 16,
            };
            let mut buf = Buffer::empty(wide_area);
            degrade_p.draw(&cx, wide_area, &mut buf);
            let rows = screen_rows(&buf, wide_area.height, wide_area.width);
            let plain_row = rows
                .iter()
                .find(|line| line.contains("alpha"))
                .unwrap_or_else(|| panic!("全列面板应显示普通行：{rows:?}"));
            for needle in ["alpha", "vitali87", "0000001", &first_date] {
                assert!(
                    plain_row.contains(needle),
                    "普通行应显示四列（缺 {needle:?}）：{plain_row:?}"
                );
            }
            let author_hash_row = rows
                .iter()
                .find(|line| line.contains("BETA_ONE"))
                .unwrap_or_else(|| panic!("降级行应显示摘要：{rows:?}"));
            assert!(
                author_hash_row.contains("vitali87")
                    && author_hash_row.contains("1111111")
                    && !author_hash_row.contains(&first_date),
                "中等前缀行应先省日期，保留提交人与 short hash：{author_hash_row:?}"
            );
            let hash_only_row = rows
                .iter()
                .find(|line| line.contains("GAMMA_TWO"))
                .unwrap_or_else(|| panic!("超长前缀行应显示摘要：{rows:?}"));
            assert!(
                hash_only_row.contains("2222222")
                    && !hash_only_row.contains("vitali87")
                    && !hash_only_row.contains(&first_date),
                "超长前缀行应再省提交人，只保留 short hash：{hash_only_row:?}"
            );

            // 空提交人：跳过提交人列，摘要与 short hash 仍正常显示。
            let mut no_author = commit_with_short(
                "9999999999999999999999999999999999999999",
                "9999999",
                "no author",
                3 * 3600,
                &[],
            );
            no_author.author.clear();
            let mut no_author_p = CommitGraphPanel::new();
            no_author_p.set_rows(layout_graph(vec![no_author]));
            let mut buf = Buffer::empty(wide_area);
            no_author_p.draw(&cx, wide_area, &mut buf);
            let rows = screen_rows(&buf, wide_area.height, wide_area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("no author"))
                .unwrap_or_else(|| panic!("空提交人行应显示摘要：{rows:?}"));
            assert!(
                row.contains("9999999"),
                "空提交人行仍应显示 short hash：{row:?}"
            );

            // 更窄（20 列）：放不下右侧列时不显示提交人与 hash，摘要仍可见
            // 且不 panic。
            let area = Rect {
                x: 0,
                y: 0,
                width: 20,
                height: 8,
            };
            let mut buf = Buffer::empty(area);
            p.draw(&cx, area, &mut buf);
            let rows = screen_rows(&buf, area.height, area.width);
            let row = rows
                .iter()
                .find(|line| line.contains("feature"))
                .unwrap_or_else(|| panic!("20 列宽仍应显示摘要：{rows:?}"));
            assert!(
                !row.contains("Test"),
                "20 列宽不应画提交人列：{row:?}"
            );
            assert!(
                !row.contains("fedcba9"),
                "20 列宽不应画 short hash：{row:?}"
            );
            assert!(!row.contains(&badge_date), "20 列宽不应画日期：{row:?}");

            // 极窄不崩溃。
            for width in [8u16, 10, 12, 14] {
                let area = Rect {
                    x: 0,
                    y: 0,
                    width,
                    height: 6,
                };
                let mut buf = Buffer::empty(area);
                p.draw(&cx, area, &mut buf);
            }
        }
    }

    /// 行尾保留列（真实界面里是侧栏右边框/滚动条所在列）绝不被文字覆盖：
    /// 极窄宽度下 `working tree` 行、空图提示与走 fallback 摘要渲染的长徽章/
    /// 长摘要提交行都必须停在最后一列之前。
    #[test]
    fn rows_never_paint_the_reserved_right_edge_column() {
        for theme in [
            crate::theme::Theme::default_theme(),
            crate::theme::Theme::BLACK,
        ] {
            let cx = ViewCx {
                theme,
                ..ViewCx::default()
            };
            for width in [10u16, 12, 16, 24, 32] {
                let mut p = CommitGraphPanel::new();
                let mut c = commit_with_short(
                    "abcdef1234567890abcdef1234567890abcdef12",
                    "abcdef1",
                    "a very long commit summary that would overflow the row",
                    3600,
                    &[],
                );
                c.refs = vec![format!("HEAD -> {}", "branch".repeat(5))];
                p.set_rows(layout_graph(vec![c]));
                let area = Rect {
                    x: 0,
                    y: 0,
                    width,
                    height: 10,
                };
                let mut buf = Buffer::empty(area);
                p.draw(&cx, area, &mut buf);
                let right_x = area.x + area.width - 1;
                let wt_y = p.working_tree_area.y;
                assert!(
                    matches!(buf[(right_x, wt_y)].symbol(), " " | ""),
                    "{width} 列：working tree 行不应覆盖最右列：{:?}",
                    buf[(right_x, wt_y)].symbol()
                );
                for y in p.first_row_y..p.first_row_y + p.viewport_rows {
                    assert!(
                        matches!(buf[(right_x, y)].symbol(), " " | ""),
                        "{width} 列 y={y}：提交行不应覆盖最右列：{:?}",
                        buf[(right_x, y)].symbol()
                    );
                }
            }
            // 空图（Loading / No commits）提示也停在最右列之前。
            for width in [8u16, 10, 12] {
                let mut p = CommitGraphPanel::new();
                let area = Rect {
                    x: 0,
                    y: 0,
                    width,
                    height: 6,
                };
                let mut buf = Buffer::empty(area);
                p.draw(&cx, area, &mut buf);
                let right_x = area.x + area.width - 1;
                for y in p.first_row_y..p.first_row_y + p.viewport_rows {
                    assert!(
                        matches!(buf[(right_x, y)].symbol(), " " | ""),
                        "{width} 列空图 y={y}：提示不应覆盖最右列：{:?}",
                        buf[(right_x, y)].symbol()
                    );
                }
            }
        }
    }

    /// 查找入口位于过滤热区右侧、齿轮左侧；打开弹层时蓝底高亮，任何宽度
    /// 下各标题入口的命中区互不重叠。
    #[test]
    fn header_find_button_highlight_and_hit_zones_do_not_overlap() {
        for theme in [
            crate::theme::Theme::default_theme(),
            crate::theme::Theme::BLACK,
        ] {
            let mut p = CommitGraphPanel::new();
            p.set_rows(layout_graph(vec![commit("a", &[])]));
            let area = Rect {
                x: 0,
                y: 0,
                width: 60,
                height: 7,
            };
            let cx = ViewCx {
                theme,
                ..ViewCx::default()
            };
            let mut buf = Buffer::empty(area);
            p.draw(&cx, area, &mut buf);
            let find = p.find_area;
            assert_eq!(find.width, 1);
            assert!(p.click_find_button(find.x, find.y));
            assert!(!p.click_filter_button(find.x, find.y));
            assert!(!p.click_settings_button(find.x, find.y));
            assert_eq!(p.open_editor_area.x, find.x - 2);
            assert!(p.click_open_editor_button(p.open_editor_area.x, p.open_editor_area.y));
            assert!(!p.click_filter_button(p.open_editor_area.x, p.open_editor_area.y));
            assert!(!p.click_find_button(p.open_editor_area.x, p.open_editor_area.y));
            assert!(!p.find_active);
            let resting = buf[(find.x, find.y)].clone();

            p.set_find_active(true);
            assert!(p.find_active);
            let mut active_buf = Buffer::empty(area);
            p.draw(&cx, area, &mut active_buf);
            let active = &active_buf[(find.x, find.y)];
            assert_ne!(active.bg, resting.bg, "打开查找时入口图标应高亮");
            assert_eq!(active.bg, theme.accent());
            assert_eq!(active.fg, theme.accent_contrast_fg());
            assert!(p.click_find_button(find.x, find.y), "激活态命中区不变");

            p.set_find_active(false);
            p.clear();
            assert!(!p.find_active, "clear() 清掉查找激活态");
            assert_eq!(p.find_area, Rect::default(), "clear() 清掉查找命中区");
        }

        // 窄面板：各命中区要么为空，要么互不重叠。
        for width in [8u16, 10, 12, 14, 16, 18, 20, 24, 30, 40] {
            let mut p = CommitGraphPanel::new();
            p.set_rows(layout_graph(vec![commit("a", &[])]));
            p.set_filter_state(true, vec!["a-very-long-branch-name".to_string()]);
            let area = Rect {
                x: 0,
                y: 0,
                width,
                height: 6,
            };
            let mut buf = Buffer::empty(area);
            p.draw(
                &ViewCx {
                    theme: crate::theme::Theme::default_theme(),
                    ..ViewCx::default()
                },
                area,
                &mut buf,
            );
            let mut rects: Vec<(&str, Rect)> = vec![
                ("filter", p.filter_area),
                ("open_editor", p.open_editor_area),
                ("find", p.find_area),
                ("settings", p.settings_area),
            ];
            rects.retain(|(_, r)| r.width > 0 && r.height > 0);
            for i in 0..rects.len() {
                for j in i + 1..rects.len() {
                    let (an, a) = rects[i];
                    let (bn, b) = rects[j];
                    let overlap = a.x < b.x + b.width
                        && b.x < a.x + a.width
                        && a.y < b.y + b.height
                        && b.y < a.y + a.height;
                    assert!(!overlap, "width={width}: {an} {a:?} 与 {bn} {b:?} 重叠");
                }
            }
            // 过滤命中区不会盖住 ↗ / 查找 / 齿轮。
            let barrier = if p.open_editor_area.width > 0 {
                p.open_editor_area.x
            } else if p.find_area.width > 0 {
                p.find_area.x
            } else {
                p.settings_area.x
            };
            if p.filter_area.width > 0 {
                assert!(p.filter_area.x + p.filter_area.width <= barrier);
            }
        }
    }

    /// 编辑器标签页与只读分栏不画侧栏专用的 `↗` 按钮，也不覆盖当前活动
    /// 视图记录下来的命中几何；clear_hit_areas 会清掉 `↗` 命中区。
    #[test]
    fn editor_and_readonly_draws_omit_open_button_and_keep_geometry() {
        let theme = crate::theme::Theme::default_theme();
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![commit("a", &[]), commit("b", &[])]));
        let cx = ViewCx {
            theme,
            ..ViewCx::default()
        };
        let side_area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 8,
        };
        let mut side_buf = Buffer::empty(side_area);
        p.draw(&cx, side_area, &mut side_buf);
        let open_area = p.open_editor_area;
        assert_eq!(open_area.width, 1, "侧栏绘制应设置 ↗ 命中区");
        let side_line = line_symbols(&side_buf, open_area.y, side_area.width);
        assert!(side_line.contains('↗'), "侧栏标题行应画出 ↗：{side_line:?}");

        // 同一区域改走编辑器绘制：不画 ↗、清空其命中区，但其它按钮仍可用。
        let editor_area = Rect {
            x: 0,
            y: 0,
            width: 70,
            height: 8,
        };
        let mut editor_buf = Buffer::empty(editor_area);
        p.draw_editor(&cx, editor_area, &mut editor_buf);
        assert_eq!(p.open_editor_area, Rect::default(), "编辑器标题不显示 ↗");
        let editor_header = line_symbols(&editor_buf, 1, editor_area.width);
        assert!(
            !editor_header.contains('↗'),
            "编辑器标题行不应画 ↗：{editor_header:?}"
        );
        assert_eq!(p.find_area.width, 1);
        assert_eq!(p.settings_area.width, 1);
        assert!(p.filter_area.width > 0);
        assert_eq!(
            p.filter_area.x + p.filter_area.width,
            p.find_area.x,
            "没有 ↗ 时过滤热区延伸到查找按钮左侧"
        );

        // 重新按侧栏绘制记录几何，再用只读方式在别处绘制：几何与滚动保持。
        p.draw(&cx, side_area, &mut side_buf);
        let last_area = p.last_area;
        let last_scrollbar = p.last_scrollbar;
        let filter_area = p.filter_area;
        let find_area = p.find_area;
        let settings_area = p.settings_area;
        let working_tree_area = p.working_tree_area;
        let geometry_open = p.open_editor_area;
        let last_header_row = p.last_header_row;
        let last_header_x = p.last_header_x;
        let last_header_w = p.last_header_w;
        let first_row_y = p.first_row_y;
        let visible_rows = p.visible_rows;
        let viewport_rows = p.viewport_rows;
        assert_eq!(geometry_open.width, 1);
        let readonly_area = Rect {
            x: 0,
            y: 0,
            width: 70,
            height: 8,
        };
        let mut readonly_buf = Buffer::empty(readonly_area);
        p.draw_readonly(&cx, readonly_area, &mut readonly_buf);
        assert_eq!(p.last_area, last_area, "只读绘制后恢复 last_area");
        assert_eq!(p.last_scrollbar, last_scrollbar, "只读绘制后恢复滚动条");
        assert_eq!(p.filter_area, filter_area, "只读绘制后恢复过滤命中区");
        assert_eq!(p.find_area, find_area, "只读绘制后恢复查找命中区");
        assert_eq!(p.settings_area, settings_area, "只读绘制后恢复齿轮命中区");
        assert_eq!(p.open_editor_area, geometry_open, "只读绘制后恢复 ↗ 命中区");
        assert_eq!(
            p.working_tree_area, working_tree_area,
            "只读绘制后恢复 working tree 命中区"
        );
        assert_eq!(p.last_header_row, last_header_row);
        assert_eq!(p.last_header_x, last_header_x);
        assert_eq!(p.last_header_w, last_header_w);
        assert_eq!(p.first_row_y, first_row_y);
        assert_eq!(p.visible_rows, visible_rows);
        assert_eq!(p.viewport_rows, viewport_rows);
        let readonly_header = line_symbols(&readonly_buf, 1, readonly_area.width);
        assert!(
            !readonly_header.contains('↗'),
            "非活动分栏只读绘制不应画 ↗：{readonly_header:?}"
        );

        // clear_hit_areas 清空所有命中区（包括 ↗）。
        p.clear_hit_areas();
        assert_eq!(p.open_editor_area, Rect::default());
        assert_eq!(p.filter_area, Rect::default());
        assert_eq!(p.find_area, Rect::default());
        assert_eq!(p.settings_area, Rect::default());
        assert!(!p.click_open_editor_button(open_area.x, open_area.y));
    }

    #[test]
    fn find_matches_uses_hash_prefixes_case_insensitively() {
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![
            commit_with_short(
                "abc0000000000000000000000000000000000000",
                "abc0000",
                "a",
                0,
                &[],
            ),
            commit_with_short(
                "ABC1000000000000000000000000000000000000",
                "ABC1000",
                "b",
                0,
                &[],
            ),
            commit_with_short(
                "deadbeef00000000000000000000000000000000",
                "deadbee",
                "c",
                0,
                &[],
            ),
            commit_with_short(
                "0000abc000000000000000000000000000000000",
                "0000abc",
                "d",
                0,
                &[],
            ),
        ]));
        assert!(p.find_matches("").is_empty(), "空查询不匹配");
        assert!(p.find_matches("   ").is_empty(), "纯空白不匹配");
        assert!(p.find_matches("#").is_empty(), "只有 # 前缀不匹配");
        assert_eq!(
            p.find_matches("abc"),
            vec![0, 1],
            "大小写不敏感且保持图顺序"
        );
        assert_eq!(p.find_matches("  #ABC  "), vec![0, 1]);
        assert_eq!(p.find_matches("dead"), vec![2]);
        assert_eq!(p.find_matches("abc000"), vec![0]);
        assert_eq!(p.find_matches("0000"), vec![3]);
        assert!(p.find_matches("zzz").is_empty());
        assert_eq!(
            p.commit_row(2).map(|c| c.short_hash.as_str()),
            Some("deadbee")
        );
        assert!(p.commit_row(4).is_none());

        // set_find_active / clear 的查找状态在面板自身上维护。
        p.set_find_active(true);
        assert!(p.find_active);
        p.clear();
        assert!(!p.find_active);
        assert_eq!(p.find_area, Rect::default());
    }

    #[test]
    fn find_matches_searches_messages_terms_and_hash_only_queries() {
        let mut p = CommitGraphPanel::new();
        p.set_rows(layout_graph(vec![
            commit_with_short(
                "aa11000000000000000000000000000000000000",
                "aa11000",
                "Fix Login aa11",
                0,
                &[],
            ),
            commit_with_short(
                "bb22000000000000000000000000000000000000",
                "bb22000",
                "feature: add search",
                0,
                &[],
            ),
            commit_with_short(
                "cc33000000000000000000000000000000000000",
                "cc33000",
                "fix tests and docs",
                0,
                &[],
            ),
            commit_with_short(
                "dd44000000000000000000000000000000000000",
                "dd44000",
                "修复中文提交信息",
                0,
                &[],
            ),
            commit_with_short(
                "ee55000000000000000000000000000000000000",
                "ee55000",
                "AA11 docs",
                0,
                &[],
            ),
        ]));

        assert!(p.find_matches("").is_empty(), "空查询不匹配");
        assert!(p.find_matches("   ").is_empty(), "纯空白不匹配");
        assert!(p.find_matches("#").is_empty(), "只有 # 前缀不匹配");
        assert!(p.find_matches("zzz").is_empty());

        // 不带 #：hash 前缀与 message 子串合并，去重并保持图行顺序；第 0 行
        // 同时命中 hash 前缀与摘要里的 aa11，第 4 行只命中摘要。
        assert_eq!(p.find_matches("aa11"), vec![0, 4]);
        assert_eq!(p.find_matches("aa"), vec![0, 4]);
        // 带 #：强制只按 hash 前缀，大小写不敏感，摘要命中不计入。
        assert_eq!(p.find_matches("#aa11"), vec![0]);
        assert_eq!(p.find_matches("#AA11"), vec![0]);
        assert!(p.find_matches("#fix").is_empty(), "# 不匹配 message");

        // message 搜索：不区分大小写、子串、空格分隔多词且词序无关、忽略
        // 多余空白；两个词必须出现在同一条提交摘要里。
        assert_eq!(p.find_matches("fix"), vec![0, 2]);
        assert_eq!(p.find_matches("LOGIN"), vec![0]);
        assert_eq!(p.find_matches("docs fix"), vec![2]);
        assert_eq!(p.find_matches("fix   docs"), vec![2]);
        assert_eq!(p.find_matches("docs"), vec![2, 4]);
        assert!(p.find_matches("search fix").is_empty());
        assert_eq!(p.find_matches("中文"), vec![3]);
        assert_eq!(p.find_matches("提交信息"), vec![3]);
    }

    /// 鼠标命中分支连线：节点行与下一行 `│` 都按所在 lane 返回分支候选；
    /// 摘要文字区、空白 lane 列、working tree 行、折叠状态都不命中；返回的
    /// color_lane 反映当前颜色固定。
    #[test]
    fn rail_branch_at_hits_graph_lines_in_character_mode() {
        crate::commit_graph_image::begin_frame(false);
        let mut main = commit("m", &["a"]);
        main.refs = vec!["main".to_string()];
        let mut feature = commit("f", &["b"]);
        feature.refs = vec!["feature".to_string()];
        let rows = layout_graph(vec![
            main,
            feature,
            commit("a", &["base"]),
            commit("b", &["base"]),
            commit("base", &[]),
        ]);
        let mut p = CommitGraphPanel::new();
        p.set_rows(rows);
        let area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 16,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        assert_eq!(p.lane_of_branch("feature"), Some(1));
        assert_eq!(p.lane_of_branch("main"), Some(0));
        assert_eq!(p.lane_of_branch("missing"), None);

        let feature_y = row_y(&p, area, 1);
        let main_y = row_y(&p, area, 0);
        // inner.x = area.x + 1（CONTENT_INDENT）：lane 0 在 x=1，lane 1 在 x=2。
        let node_hit = p
            .rail_branch_at(2, feature_y)
            .expect("feature 节点行应命中");
        assert_eq!(node_hit.candidates, vec!["feature"]);
        assert_eq!(node_hit.color_lane, 1);
        assert_eq!(node_hit.commit_hash, "f");
        let connector_hit = p
            .rail_branch_at(2, feature_y + 1)
            .expect("feature 连线行应命中");
        assert_eq!(connector_hit.candidates, vec!["feature"]);
        assert_eq!(
            connector_hit.commit_hash, "f",
            "连线行也指向分支节点提交，而非鼠标所在行的提交"
        );
        let main_hit = p.rail_branch_at(1, main_y).expect("main 节点行应命中");
        assert_eq!(main_hit.candidates, vec!["main"]);
        assert_eq!(main_hit.commit_hash, "m");
        let main_connector = p
            .rail_branch_at(1, main_y + 1)
            .expect("main 连线行应命中");
        assert_eq!(main_connector.candidates, vec!["main"]);
        assert_eq!(main_connector.commit_hash, "m");
        // 键盘选中 commit 行时按节点 lane 得到同样的分支线与目标提交。
        assert!(p.selected_rail_branch().is_none());
        p.select(1);
        let selected = p.selected_rail_branch().expect("选中 feature 行应识别分支");
        assert_eq!(selected.candidates, vec!["feature"]);
        assert_eq!(selected.commit_hash, "f");
        assert_eq!(selected.color_lane, 1);
        p.select(0);
        assert_eq!(
            p.selected_rail_branch()
                .map(|hit| (hit.candidates, hit.commit_hash)),
            Some((vec!["main".to_string()], "m".to_string()))
        );
        p.select_working_tree();
        assert!(p.selected_rail_branch().is_none());
        assert!(
            p.rail_branch_at(8, feature_y).is_none(),
            "摘要文字区不命中"
        );
        assert!(
            p.rail_branch_at(2, main_y).is_none(),
            "main 行该列尚无 lane 1 线"
        );
        assert!(
            p.rail_branch_at(1, main_y - 2).is_none(),
            "working tree 行不当作分支连线"
        );
        // 颜色固定后命中返回固定后的线色。
        p.select(1);
        p.set_lane_color_override(1, 4);
        assert_eq!(
            p.rail_branch_at(2, feature_y).unwrap().color_lane,
            4,
            "命中返回当前固定后的分支线颜色"
        );
        assert_eq!(
            p.selected_rail_branch().unwrap().color_lane,
            4,
            "键盘路径同样使用当前固定后的分支线颜色"
        );
        p.collapsed = true;
        let mut collapsed_buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut collapsed_buf);
        assert!(
            p.rail_branch_at(1, main_y).is_none(),
            "折叠后不命中分支连线"
        );
    }

    /// 分支线颜色固定把新图 lane 0 的节点、连线行 `│` 与 working tree
    /// 下方连线都画成原颜色；图片渲染请求的节点与边颜色同样使用固定颜色；
    /// `set_rows` 重新布局时清掉旧固定。
    #[test]
    fn lane_color_override_recolors_character_draw_and_image_request() {
        crate::commit_graph_image::begin_frame(false);
        let mut feature = commit("f", &["a"]);
        feature.refs = vec!["feature".to_string()];
        let rows = layout_graph(vec![feature, commit("a", &[])]);
        let mut p = CommitGraphPanel::new();
        p.set_rows(rows);
        p.set_lane_color_override(0, 1);
        assert_eq!(p.lane_color_override(), Some((0, 1)));
        let area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 10,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        let node_y = row_y(&p, area, 0);
        let green = lane_color(1);
        assert_eq!(buf[(1, node_y)].symbol(), "●");
        assert_eq!(buf[(1, node_y)].style().fg, Some(green));
        assert_eq!(buf[(1, node_y + 1)].symbol(), "│");
        assert_eq!(buf[(1, node_y + 1)].style().fg, Some(green));
        // working tree 节点下方连向首条提交的竖线同样使用固定颜色。
        let wt_connector_y = p.working_tree_area.bottom().saturating_sub(1);
        assert_eq!(buf[(1, wt_connector_y)].symbol(), "│");
        assert_eq!(buf[(1, wt_connector_y)].style().fg, Some(green));

        let overrides = BTreeMap::from([(0, 1)]);
        let req = build_graph_image_request(
            &p.rows,
            0,
            2,
            0,
            0,
            3,
            (0, 0, 0),
            &overrides,
        );
        assert_eq!(req.nodes[1].rgb, lane_rgb(1));
        assert!(!req.edges.is_empty());
        assert!(
            req.edges.iter().all(|edge| edge.rgb == lane_rgb(1)),
            "图片渲染的 lane0 边也应使用固定颜色"
        );

        p.set_rows(layout_graph(vec![commit("next", &[])]));
        assert_eq!(p.lane_color_override(), None, "新布局清掉旧 lane 固定");
    }

    /// 一次过滤可同时固定多条分支线的颜色：lane 0 与 lane 1 分别映射回不同
    /// 原色，字符绘制与图片请求的节点/边都按多映射着色。
    #[test]
    fn lane_color_overrides_recolor_multiple_lanes_in_draw_and_image_request() {
        crate::commit_graph_image::begin_frame(false);
        let mut main = commit("m", &["a"]);
        main.refs = vec!["main".to_string()];
        let mut feature = commit("f", &["b"]);
        feature.refs = vec!["feature".to_string()];
        let rows = layout_graph(vec![
            main,
            feature,
            commit("a", &["base"]),
            commit("b", &["base"]),
            commit("base", &[]),
        ]);
        let mut p = CommitGraphPanel::new();
        p.set_rows(rows);
        let overrides = BTreeMap::from([(0, 2), (1, 4)]);
        p.set_lane_color_overrides(overrides.clone());
        assert_eq!(p.cell_color_index(0, 0), 2);
        assert_eq!(p.cell_color_index(1, 1), 4);
        let area = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 12,
        };
        let mut buf = Buffer::empty(area);
        p.draw(&ViewCx::default(), area, &mut buf);
        let main_y = row_y(&p, area, 0);
        let feature_y = row_y(&p, area, 1);
        // lane 0 在 x=1，lane 1 在 x=2（CONTENT_INDENT）。
        assert_eq!(buf[(1, main_y)].style().fg, Some(lane_color(2)));
        assert_eq!(buf[(2, feature_y)].style().fg, Some(lane_color(4)));

        let req = build_graph_image_request(
            &p.rows,
            0,
            2,
            0,
            0,
            4,
            (0, 0, 0),
            &overrides,
        );
        assert_eq!(req.nodes[1].rgb, lane_rgb(2));
        assert_eq!(req.nodes[2].rgb, lane_rgb(4));
        assert!(
            req.edges.iter().any(|edge| edge.rgb == lane_rgb(2)),
            "lane 0 的边使用原色 2"
        );
        assert!(
            req.edges.iter().any(|edge| edge.rgb == lane_rgb(4)),
            "lane 1 的边使用原色 4"
        );

        p.set_rows(layout_graph(vec![commit("next", &[])]));
        assert_eq!(p.cell_color_index(0, 0), 0, "新布局清掉全部旧映射");
        assert_eq!(p.cell_color_index(1, 1), 1, "新布局清掉全部旧映射");
    }
}
