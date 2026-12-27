use std::path::{Path, PathBuf};

use crate::diff::{DIFF_DEADLINE, DiffRow, build_diff_rows_within, build_rows_with_budget};
use crate::find::{line_matches, line_matches_with_zero_width};
use crate::search::SearchOpts;
use ratatui::layout::Rect;

/// Max selected-text length that still drives occurrence highlighting,
/// matching VS Code's default `editor.selectionHighlightMaxLength`. Kept in
/// sync with the plain editor's constant of the same purpose.
const SELECTION_HIGHLIGHT_MAX_LEN: usize = 200;

type HunkSpan = (usize, usize);

/// Consume a line without letting a malformed or exhausted range invent
/// a number on the next row (including a trailing patch footer).
fn take_patch_line(span: &mut HunkSpan) -> Option<usize> {
    let (next, remaining) = span;
    if *remaining == 0 {
        return None;
    }
    let line = *next;
    *remaining -= 1;
    *next = next.saturating_add(1);
    Some(line)
}

/// Parse `(old_range, new_range)` as `(start, count)` pairs from a unified
/// `@@ -a,b +c,d @@` or combined `@@@ -a,b -x,y +c,d @@@` hunk header (#964).
/// Only inspects the header between the opening and closing `@` delimiters so
/// trailing function-context text cannot affect parsing.
fn parse_hunk_ranges(text: &str) -> Option<(Option<HunkSpan>, Option<HunkSpan>)> {
    let prefix_ats = text.bytes().take_while(|&b| b == b'@').count();
    if prefix_ats < 2 {
        return None;
    }
    let delim = &text[..prefix_ats];
    let rest = &text[prefix_ats..];
    let close = rest.find(delim)?;
    let inside = rest[..close].trim();
    let parse_span = |s: &str| -> Option<(usize, usize)> {
        if let Some((a, b)) = s.split_once(',') {
            Some((a.parse().ok()?, b.parse().ok()?))
        } else {
            Some((s.parse().ok()?, 1))
        }
    };
    let mut ranges = inside.split_ascii_whitespace();
    let old = parse_span(ranges.next()?.strip_prefix('-')?)?;
    for _ in 2..prefix_ats {
        parse_span(ranges.next()?.strip_prefix('-')?)?;
    }
    let new = parse_span(ranges.next()?.strip_prefix('+')?)?;
    if ranges.next().is_some() {
        return None;
    }
    let old_range = (prefix_ats == 2).then_some(old);
    let new_range = Some(new);
    Some((old_range, new_range))
}

/// How the diff view treats whitespace-only differences (VS Code's
/// `diffEditor.ignoreTrimWhitespace`, made explicit with two levels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffWhitespace {
    /// Every byte counts; the diff is exactly what git reports.
    #[default]
    Off,
    /// Ignore indentation: lines that differ only in their leading
    /// whitespace read as unchanged. The common case — a block wrapped in
    /// an `if`, or a function extracted and re-indented.
    Leading,
    /// Ignore all whitespace: leading, trailing, and internal runs.
    All,
}

impl DiffWhitespace {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Leading => "leading",
            Self::All => "all",
        }
    }

    /// Cycle for the header toggle and the palette command.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Leading,
            Self::Leading => Self::All,
            Self::All => Self::Off,
        }
    }

    pub fn from_config(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "leading" => Self::Leading,
            "all" => Self::All,
            _ => Self::Off,
        }
    }

    /// The comparison key for one line under this mode. Two lines are
    /// "the same" to the differ exactly when their keys match.
    fn key(self, line: &str) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Off => line.into(),
            Self::Leading => line.trim_start().into(),
            Self::All if line.contains(char::is_whitespace) => line
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .into(),
            Self::All => line.into(),
        }
    }
}

/// Where a diff view's two sides come from, recorded at open so the view can
/// be rebuilt when either side moves (#471): an agent or a save rewrites the
/// working file, a commit moves HEAD, the index changes under a staged view.
/// `App::refresh_open_diff_views` reads this; the openers set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSource {
    /// Nothing to re-read (a deletion tombstone, a one-off text diff).
    Static,
    /// Source Control's HEAD-vs-working-tree view: the left side is
    /// `git show HEAD:<rel>` in `root`, the right side is `right_path` on
    /// disk. Both can move.
    HeadVsWorking { root: PathBuf, rel: String },
    /// A fixed left text (a TIMELINE local snapshot) against `right_path` on
    /// disk. Only the right side can move.
    FixedLeft { left_text: String },
    /// Two real files (`left_path`, `right_path`), both re-read from disk.
    TwoFiles,
    /// 左侧固定的历史/commit 文本 ↔ 右侧 working 目录中的同一个文件：由
    /// 标题栏比较图标打开的视图，或 Compare with Working Tree 详情中点击
    /// CHANGES 文件打开的单文件 diff。只有右侧会随磁盘变化重建；右侧可以
    /// 由左侧 hunk 写回。`root` 是打开时确定的仓库/工作区根，用于校验
    /// 缺失 working 文件的创建与写回不得经由符号链接越出根目录。
    WorkingCompare { left_text: String, root: PathBuf },
    /// A raw `git diff` re-run in `root`; the whole view is rebuilt from
    /// the command's output.
    GitCommand { root: PathBuf, kind: GitDiffKind },
}

/// 某一侧内容的来源，用于“把该侧文件与 working 目录中的同路径文件比较”。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSideSource {
    /// 从磁盘读取该文件；不存在时按 0 字节处理。
    File(PathBuf),
    /// 读取 git 中某个版本的路径；该版本确实没有这个路径时按 0 字节处理，
    /// 非 UTF-8 内容或 git 读取失败则报错。
    Git {
        root: PathBuf,
        rev: String,
        rel: String,
    },
    /// 已持有的固定文本。
    Text(String),
    /// 该侧不存在（按 0 字节处理）。
    Empty,
}

/// 单个 diff 侧与 working 目录同路径文件比较所需的信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffCompareSide {
    /// 打开比较视图时左栏显示的标签。
    pub label: PathBuf,
    /// working 目录中的同路径文件（缺失时递归建目录并创建 0 字节文件）。
    pub working_path: PathBuf,
    /// 该侧内容从哪里读取。
    pub source: DiffSideSource,
}

/// 标题栏左右两个“与 working 目录比较”图标所需的显式来源（用于 git patch
/// 文本等无法从路径直接推导两侧版本的 diff，以及工作区删除视图）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffWorkingCompare {
    pub left: DiffCompareSide,
    pub right: DiffCompareSide,
}

/// diff 标签页/标题栏中显示的 commit 短号对应的提交元数据，悬停时以多行
/// tips 展示提交信息：第一行是提交人与北京时间，之后是 commit 消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffCommitInfo {
    /// 标签/标题中显示的短 hash。
    pub short: String,
    /// 完整提交消息（`git log %B`，已去除首尾空白）。
    pub message: String,
    /// 提交人（`%an`）。
    pub author: String,
    /// 提交时间（Unix 秒）。
    pub timestamp: i64,
}

impl DiffCommitInfo {
    /// 悬停 tips 的文本：第一行提交人与北京时间（`+08:00`），其后是 commit
    /// 消息（不截断）。
    pub fn hover_tip(&self) -> String {
        let mut lines = vec![format!(
            "Author: {}  Date: {}",
            self.author.trim(),
            crate::git::commit_datetime_label(self.timestamp)
        )];
        let message = self.message.trim();
        if message.is_empty() {
            lines.push(String::from("(no message)"));
        } else {
            lines.extend(message.lines().map(str::to_string));
        }
        lines.join("\n")
    }
}

/// Which `git diff` a [`DiffSource::GitCommand`] view shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitDiffKind {
    Staged,
    AgainstBranch(String),
    PreviousCommit,
    /// 某个 commit 与当前工作区的比较（`git diff <commit>`）。
    AgainstCommit(String),
    /// 两个 commit 之间的比较：`left` 为左栏，`right` 为右栏。
    BetweenCommits {
        left: String,
        right: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffData {
    pub left_path: PathBuf,
    pub right_path: PathBuf,
    /// True only when `left_path` is a real file on disk (a two-file
    /// `open_diff`), so Enter on a `Removed` row can open it at that line.
    /// False for synthetic-left diffs (the HEAD-vs-working view, where the
    /// left side is a `"foo (HEAD)"` label) so a `Removed` row falls back to
    /// the real working file on the right instead of a path that ENOENTs.
    pub left_is_real_file: bool,
    pub left_lines: Vec<String>,
    pub right_lines: Vec<String>,
    /// Explicit 1-based line numbers for each entry in `left_lines` and
    /// `right_lines` when built from a raw git patch
    /// (`build_side_by_side_from_git_text`, #964). `None` at an index marks an
    /// unnumbered metadata / banner row (commit header, `diff --git`, `@@`
    /// hunk header, placeholder). Empty for whole-file diffs, which number
    /// lines sequentially `1..=len`.
    left_line_nums: Vec<Option<usize>>,
    right_line_nums: Vec<Option<usize>>,
    /// Cache these once to keep paint, scrolling and hit testing independent of patch length.
    patch_max: (usize, usize),
    /// The REAL diff: rows computed from the untouched line text. This is the
    /// single source of truth for staging — `hunk_range_at` and `hunk_patch`
    /// read it and nothing else, so what reaches the index never depends on
    /// how the view is currently classified. See [`Self::display_rows`].
    pub rows: Vec<DiffRow>,
    /// How the view classifies whitespace-only differences. Affects rendering
    /// and hunk *navigation* only; never staging.
    pub ws_mode: DiffWhitespace,
    /// Rows recomputed over whitespace-normalised text, present only when
    /// `ws_mode` is not `Off`. A line that differs from its counterpart only
    /// under the active normalisation classifies `Equal` here and paints as
    /// unchanged, while `rows` still records the real change.
    ///
    /// Deliberately a SEPARATE field rather than an in-place reclassification:
    /// `hunk_patch` emits an `Equal` row as a context line taken from the LEFT
    /// side, so folding a real change into `Equal` in the staging input would
    /// emit HEAD's bytes as context for a line the working tree spells
    /// differently — a patch `git apply` rejects or, worse, misapplies.
    display_rows: Option<Vec<DiffRow>>,
    /// While realigned, the original row of each right-hand line. Keeps the
    /// authorship bar lookup constant time even at the end of a large diff.
    right_to_raw: Vec<usize>,
    /// Top-most row index visible in the viewport. Mirrors `Editor.scroll_y`
    /// for non-diff tabs.
    pub scroll: usize,
    /// Number of leading characters to skip on each rendered row so the
    /// user can pan horizontally past long lines. Same value applies to
    /// both columns so the side-by-side rows stay aligned.
    pub scroll_x: usize,
    /// Left column width in cells when the user has dragged the centre seam
    /// of a side-by-side diff. `None` keeps the historical half-and-half
    /// split; `Some` is clamped to the pane (and both columns' minimum
    /// widths) by [`Self::split_half`], so it survives a resize without
    /// stranding either column.
    pub split_left: Option<u16>,
    /// Height of the diff body (rows between the header and the footer) from
    /// the last frame that laid this view out. Hunk-to-hunk navigation
    /// centres the landed change in this height; 0 means no frame has laid
    /// the view out yet and keeps the historical two-row context.
    pub viewport_rows: usize,
    /// Row waiting for the first laid-out frame to centre it (see
    /// [`Self::center_on_row_at_render`]).
    center_target: Option<usize>,
    /// True when the raw byte contents differ but `build_diff_rows`
    /// produced zero non-Equal rows — meaning the difference is invisible
    /// at the line level (trailing newline, CRLF↔LF, BOM, or whitespace
    /// the `.lines()` splitter normalises). Surfaces in the diff header
    /// so the user understands why no red/green bands are painted even
    /// though git reports the file as modified.
    pub bytes_differ_but_lines_equal: bool,
    /// True when the line diff ran out of [`DIFF_DEADLINE`] (#1152): the
    /// rows are exact but coarser than the smallest diff, and the header
    /// says so, as VS Code does when it stops a diff early.
    pub coarse: bool,
    /// True when the diff should render as a single-column unified view
    /// instead of the two-column side-by-side. Set by
    /// `build_unified_deletion` so a tombstone for a file the source-
    /// control panel reports as deleted can show every removed line with
    /// a `-` sign and a red band — visually identical to `git diff` for a
    /// removed file.
    pub unified: bool,
    /// Active drag-select on one of the two columns. None when no
    /// selection is in flight; anchor==head is a zero-area selection
    /// (just a click). Side stays fixed for the lifetime of the
    /// selection so dragging across the seam doesn't flip sides
    /// mid-stream.
    pub selection: Option<DiffSelection>,
    /// Read-only keyboard / Vim cursor. Kept alongside the drag selection
    /// because a Normal-mode cursor has no visible range; `caret()` uses
    /// this position when present and falls back to the selection head.
    /// Vertical motions preserve `goal_col` so `j`/`k` keep a preferred
    /// column across short lines.
    pub cursor: Option<DiffCursor>,
    /// Inline-find state for the diff view. Holds the active needle, its
    /// search options, and the currently-selected match so the renderer
    /// can light up every occurrence and paint the active one in a
    /// stronger colour, mirroring the plain-text editor's Cmd+F highlight.
    pub find: DiffFindState,
    /// Row of the hunk the last `↑`/`↓` (or Alt+Up / Alt+Down) jump landed on, or
    /// the first change hunk a diff opened on. Hunk-to-hunk navigation
    /// anchors on THIS, not on `scroll`, because `render_diff` clamps
    /// `scroll` to `max_scroll` and writes it back: once the last hunk sits
    /// in the bottom-clamped region, a scroll-derived anchor lands below it
    /// and the forward arrow re-selects the same hunk forever instead of
    /// wrapping. Cleared on any manual vertical scroll so the next jump
    /// re-anchors on what the user is actually looking at.
    pub nav_anchor: Option<usize>,
    /// True only for the Source Control HEAD-vs-working-tree view, the one
    /// diff whose left side is the git blob hunk patches are verified
    /// against. Gates stage/unstage/revert: a Timeline snapshot diff is
    /// built by the same opener and must not reach the git index.
    pub left_is_git_head: bool,
    /// True when the right side is an open tab's unsaved text rather than
    /// the file on disk (#1572). Hunk actions patch the saved file, so they
    /// refuse this view until a save (whose disk write rebuilds it) lines the
    /// two up again.
    pub right_is_unsaved: bool,
    /// The text tab behind the editable column and the revision rendered
    /// here. The tab alone owns undo history, dirty state and disk stamps.
    pub right_buffer: Option<(u64, u64)>,

    /// The encoding both sides were decoded with: UTF-8 unless the file's tab
    /// was reopened with another (#1242). Hunk patches are built from the
    /// decoded text, so stage/unstage/revert are refused for any other.
    pub text_encoding: &'static encoding_rs::Encoding,
    /// Per-line CRLF flags and final-newline facts for byte-exact hunk
    /// patches: the display lines are `str::lines()`-cleaned, which erases
    /// both. Empty/false when raw text was not supplied (hunk actions are
    /// gated to the builder that supplies it).
    pub left_crlf: Vec<bool>,
    pub right_crlf: Vec<bool>,
    pub left_no_final_nl: bool,
    pub right_no_final_nl: bool,
    /// How to rebuild this view when a side changes (#471). `Static` for
    /// builders that have nothing to re-read; the openers overwrite it.
    pub source: DiffSource,
    /// 标题栏比较图标的显式来源；`None` 时由 [`DiffSource`] 推导
    /// （`TwoFiles`/`HeadVsWorking`/`FixedLeft`/`WorkingCompare` 可推导，
    /// `Static`/`GitCommand` 无图标）。
    pub working_compare: Option<DiffWorkingCompare>,
    /// 用户是否点击标题栏 `↔` 交换过左右顺序（相对 `source` 的原始方向）。
    pub swapped: bool,
    /// 标题/标签中出现的 commit 短号对应的提交元数据，悬停显示消息、作者与
    /// 北京时间。空列表时不提供 commit 悬停 tips。
    pub commit_infos: Vec<DiffCommitInfo>,
    /// 最近一帧 diff 标题栏中 commit 短号的屏幕命中区域 `(short, rect)`，
    /// 每帧刷新；鼠标悬停其一时显示对应 commit 的 tips。
    pub commit_hover_regions: Vec<(String, Rect)>,
    /// 标签页/diff 标题栏优先显示的左右名称（例如 commit 详情单文件 patch
    /// 的 `file @ parent` 与 `file @ commit`）。`None` 时按左右路径文件名
    /// 显示；左右路径本身仍保留给跳转和条目匹配使用。
    pub left_title: Option<String>,
    pub right_title: Option<String>,
    /// Who typed each line of the RIGHT side (#349), for the group-by-seat
    /// lens: the working tree's provenance map, keyed on the same 0-based
    /// line index `DiffRow`'s `right` carries. Empty for every diff whose
    /// right side is not the working tree, and empty when nothing is
    /// recorded - an added line with no seat reads as unrecorded, never as
    /// anyone's.
    pub seats: crate::provenance::Provenance,
    /// Whether the group-by-seat lens is on for this view.
    pub group_by_seat: bool,
    /// `(mtime, len)` of each side's file when the view was last built, so
    /// the per-tick refresh can tell "moved on disk" from a stat instead of
    /// re-reading and re-diffing the file. `None` for a side that is not a
    /// file (a HEAD blob, a snapshot, a git command's output).
    pub left_stamp: Option<(std::time::SystemTime, u64)>,
    pub right_stamp: Option<(std::time::SystemTime, u64)>,
    /// Each side's syntax colours (#2020), worked out on a worker thread the
    /// first time the view is painted. See [`Self::colour_syntax`].
    pub syntax: crate::widgets::diff_syntax::DiffSyntax,
}

/// A single occurrence of the find needle inside a diff, located by the
/// visual row index (into `rows`), the column it lives in, and the
/// character span it covers. `col_chars`/`len_chars` are character
/// offsets into that side's source line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffMatch {
    pub row: usize,
    pub side: DiffSide,
    pub col_chars: usize,
    pub len_chars: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffFindState {
    pub needle: Option<String>,
    pub opts: SearchOpts,
    pub active: Option<DiffMatch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffSide {
    Left,
    Right,
}

/// The file and one-based line a diff row points at, used by Enter in the
/// diff view to open the underlying file at the right place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffJump {
    pub path: PathBuf,
    pub line: usize,
}

/// A read-only diff cursor: which column, which diff row, and which
/// character column on that row's text. `goal_col` is the preferred column
/// kept by vertical motions; `None` means "use `col`". It may exceed the
/// current row's length while moving through short lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffCursor {
    pub side: DiffSide,
    pub row: usize,
    pub col: usize,
    pub goal_col: Option<usize>,
}

impl DiffCursor {
    pub fn new(side: DiffSide, row: usize, col: usize) -> Self {
        Self {
            side,
            row,
            col,
            goal_col: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffSelection {
    pub side: DiffSide,
    pub anchor_row: usize,
    pub anchor_col: usize,
    pub head_row: usize,
    pub head_col: usize,
}

impl DiffSelection {
    pub fn has_area(&self) -> bool {
        !(self.anchor_row == self.head_row && self.anchor_col == self.head_col)
    }

    pub fn normalized(&self) -> ((usize, usize), (usize, usize)) {
        let a = (self.anchor_row, self.anchor_col);
        let h = (self.head_row, self.head_col);
        if a <= h { (a, h) } else { (h, a) }
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Background of the changed characters within a removed line (#1351),
/// stronger than the line's own tint, as VS Code's
/// `diffEditor.removedTextBackground`.
pub const INTRALINE_REMOVED_BG: (u8, u8, u8) = (0x8c, 0x2f, 0x2f);
/// Background of the changed characters within an added line (#1351), as
/// VS Code's `diffEditor.insertedTextBackground`.
pub const INTRALINE_ADDED_BG: (u8, u8, u8) = (0x2f, 0x7a, 0x45);

/// 可作为“working 目录中同路径文件”的真实文件路径：空路径与 `/dev/null`
/// 不是文件。
fn is_compare_file_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path != Path::new("/dev/null")
}

impl DiffData {
    /// 当前视图指定侧是否可与 working 目录中的同路径文件比较。
    pub fn can_compare_with_working(&self, side: DiffSide) -> bool {
        if self.working_compare.is_some() {
            return true;
        }
        // 交换后（非两文件对比）：原来源方向不再描述当前左右，无法比较。
        if self.swapped && !matches!(self.source, DiffSource::TwoFiles) {
            return false;
        }
        match &self.source {
            DiffSource::TwoFiles => {
                let path = match side {
                    DiffSide::Left => &self.left_path,
                    DiffSide::Right => &self.right_path,
                };
                is_compare_file_path(path)
            }
            DiffSource::HeadVsWorking { .. } => match side {
                DiffSide::Left => true,
                DiffSide::Right => is_compare_file_path(&self.right_path),
            },
            DiffSource::FixedLeft { .. } | DiffSource::WorkingCompare { .. } => {
                is_compare_file_path(&self.right_path)
            }
            DiffSource::Static | DiffSource::GitCommand { .. } => false,
        }
    }

    /// 标题栏是否显示左右两个“与 working 目录比较”图标。两侧都有来源时
    /// 才显示，避免只显示半边而误导用户。
    pub fn shows_working_compare_buttons(&self) -> bool {
        self.can_compare_with_working(DiffSide::Left)
            && self.can_compare_with_working(DiffSide::Right)
    }

    /// 当前 diff 可用于“在 working tree 打开文件”的候选 working 路径。
    /// 右侧优先（通常是当前/新路径），左侧兜底；去重并排除空路径与
    /// `/dev/null`。为空时标题栏不显示打开文件图标。
    pub fn working_open_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for side in [DiffSide::Right, DiffSide::Left] {
            if let Some(item) = self.working_compare_side(side)
                && is_compare_file_path(&item.working_path)
                && !paths.contains(&item.working_path)
            {
                paths.push(item.working_path);
            }
        }
        paths
    }

    /// 标题栏是否显示“在 working tree 打开当前比较文件”的图标。
    pub fn shows_working_open_button(&self) -> bool {
        !self.working_open_paths().is_empty()
    }

    /// 指定侧与 working 目录同路径文件比较所需的来源与路径；不可用时
    /// 返回 `None`。
    pub fn working_compare_side(&self, side: DiffSide) -> Option<DiffCompareSide> {
        if let Some(compare) = &self.working_compare {
            return Some(match side {
                DiffSide::Left => compare.left.clone(),
                DiffSide::Right => compare.right.clone(),
            });
        }
        if self.swapped && !matches!(self.source, DiffSource::TwoFiles) {
            return None;
        }
        let file_side = |path: &Path| {
            is_compare_file_path(path).then(|| DiffCompareSide {
                label: path.to_path_buf(),
                working_path: path.to_path_buf(),
                source: DiffSideSource::File(path.to_path_buf()),
            })
        };
        match &self.source {
            DiffSource::TwoFiles => match side {
                DiffSide::Left => file_side(&self.left_path),
                DiffSide::Right => file_side(&self.right_path),
            },
            DiffSource::HeadVsWorking { root, rel } => match side {
                DiffSide::Left => Some(DiffCompareSide {
                    label: self.left_path.clone(),
                    working_path: root.join(rel),
                    source: DiffSideSource::Git {
                        root: root.clone(),
                        rev: String::from("HEAD"),
                        rel: rel.clone(),
                    },
                }),
                DiffSide::Right => file_side(&self.right_path),
            },
            DiffSource::FixedLeft { left_text } | DiffSource::WorkingCompare { left_text, .. } => {
                match side {
                    DiffSide::Left => {
                        is_compare_file_path(&self.right_path).then(|| DiffCompareSide {
                            label: self.left_path.clone(),
                            working_path: self.right_path.clone(),
                            source: DiffSideSource::Text(left_text.clone()),
                        })
                    }
                    DiffSide::Right => file_side(&self.right_path),
                }
            }
            DiffSource::Static | DiffSource::GitCommand { .. } => None,
        }
    }

    /// 交换 diff 的左右两侧（标题栏中间 `↔` 点击）：交换文本、路径、标题、
    /// 行尾事实与比较来源，重建 diff 行与显示分类，清除与旧行列绑定的选择、
    /// 光标与查找结果。`swapped` 记录交换状态，刷新时保持当前方向；非两文件
    /// 对比在交换后关闭方向敏感的写回（需交换回来）。
    pub fn swap_sides(&mut self) {
        let left_side = self.working_compare_side(DiffSide::Left);
        let right_side = self.working_compare_side(DiffSide::Right);
        let two_files = matches!(self.source, DiffSource::TwoFiles);
        std::mem::swap(&mut self.left_path, &mut self.right_path);
        std::mem::swap(&mut self.left_title, &mut self.right_title);
        std::mem::swap(&mut self.left_lines, &mut self.right_lines);
        std::mem::swap(&mut self.left_crlf, &mut self.right_crlf);
        std::mem::swap(&mut self.left_no_final_nl, &mut self.right_no_final_nl);
        std::mem::swap(&mut self.left_stamp, &mut self.right_stamp);
        let (rows, coarse) =
            build_diff_rows_within(&self.left_lines, &self.right_lines, DIFF_DEADLINE);
        self.rows = rows;
        self.coarse = coarse;
        self.display_rows = Self::normalised_rows(
            &self.rows,
            &self.left_lines,
            &self.right_lines,
            self.ws_mode,
            self.unified,
            self.right_path.as_os_str().is_empty(),
            DIFF_DEADLINE,
        );
        self.right_to_raw.clear();
        if self.display_rows.is_some() {
            self.right_to_raw.extend(
                self.rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| row_has_right(row).then_some(i)),
            );
        }
        // 两文件对比交换后仍是左右两个真实文件，双向 hunk 覆盖照旧可用；
        // 其余来源交换后新左侧不再是可写的原角色（右为历史版本/合成标签），
        // 关闭左写回并阻止按旧方向操作磁盘。
        self.left_is_real_file = two_files && self.left_is_real_file;
        self.right_is_unsaved = false;
        self.group_by_seat = false;
        self.seats = crate::provenance::Provenance::new();
        // 显式保存交换后的可比较来源，供标题栏图标、打开 working 文件与
        // 与 working 目录比较使用；原本不是两侧都可比较的视图保持不可比较。
        self.working_compare = match (left_side, right_side) {
            (Some(left), Some(right)) => Some(DiffWorkingCompare {
                left: right,
                right: left,
            }),
            _ => None,
        };
        self.selection = None;
        self.cursor = None;
        self.nav_anchor = None;
        self.center_target = None;
        self.find.active = None;
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(1));
        self.syntax = Default::default();
        self.commit_hover_regions.clear();
        self.swapped = !self.swapped;
        self.stamp_sides();
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn build(
        left_path: PathBuf,
        right_path: PathBuf,
        left_lines: Vec<String>,
        right_lines: Vec<String>,
    ) -> Self {
        Self::build_with_byte_check(left_path, right_path, left_lines, right_lines, None, None)
    }

    /// Like `build`, but also takes the raw byte contents so the
    /// constructor can detect the "byte-different but line-identical"
    /// case (trailing newline, CRLF, BOM, etc.) and set
    /// `bytes_differ_but_lines_equal` accordingly. Pass `None` for the
    /// raw texts when the caller doesn't have them (synthetic / test
    /// diffs); the flag stays false and the renderer behaves as before.
    pub fn build_with_byte_check(
        left_path: PathBuf,
        right_path: PathBuf,
        left_lines: Vec<String>,
        right_lines: Vec<String>,
        left_raw: Option<&str>,
        right_raw: Option<&str>,
    ) -> Self {
        Self::build_with_budget(
            left_path,
            right_path,
            left_lines,
            right_lines,
            left_raw,
            right_raw,
            DIFF_DEADLINE,
        )
    }

    fn build_with_budget(
        left_path: PathBuf,
        right_path: PathBuf,
        left_lines: Vec<String>,
        right_lines: Vec<String>,
        left_raw: Option<&str>,
        right_raw: Option<&str>,
        budget: std::time::Duration,
    ) -> Self {
        let computed =
            build_rows_with_budget(&left_lines, &right_lines, left_raw, right_raw, budget);
        Self {
            source: DiffSource::Static,
            working_compare: None,
            swapped: false,
            commit_infos: Vec::new(),
            commit_hover_regions: Vec::new(),
            left_title: None,
            right_title: None,
            seats: crate::provenance::Provenance::new(),
            group_by_seat: false,
            left_stamp: None,
            right_stamp: None,
            left_path,
            right_path,
            left_is_real_file: false,
            left_lines,
            right_lines,
            left_line_nums: Vec::new(),
            right_line_nums: Vec::new(),
            patch_max: (0, 0),
            rows: computed.rows,
            ws_mode: DiffWhitespace::Off,
            display_rows: None,
            right_to_raw: Vec::new(),
            scroll: 0,
            scroll_x: 0,
            split_left: None,
            viewport_rows: 0,
            center_target: None,
            bytes_differ_but_lines_equal: computed.bytes_differ_but_lines_equal,
            coarse: computed.coarse,
            unified: false,
            selection: None,
            cursor: None,
            find: DiffFindState::default(),
            nav_anchor: None,
            left_is_git_head: false,
            right_is_unsaved: false,
            right_buffer: None,

            text_encoding: encoding_rs::UTF_8,
            left_crlf: computed.left_crlf,
            right_crlf: computed.right_crlf,
            left_no_final_nl: computed.left_no_final_nl,
            right_no_final_nl: computed.right_no_final_nl,
            syntax: Default::default(),
        }
    }

    /// Build a single-column unified diff that represents a fully-deleted
    /// file: every line of `text` becomes a `Removed` row keyed off
    /// `left_lines`. The right side is empty; the renderer keys off
    /// `unified == true` to draw a one-column view instead of two.
    pub fn build_unified_deletion(label: PathBuf, text: &str) -> Self {
        let left_lines: Vec<String> = text.lines().map(str::to_string).collect();
        let rows: Vec<DiffRow> = (0..left_lines.len())
            .map(|i| DiffRow::Removed { left: i })
            .collect();
        Self {
            source: DiffSource::Static,
            working_compare: None,
            swapped: false,
            commit_infos: Vec::new(),
            commit_hover_regions: Vec::new(),
            left_title: None,
            right_title: None,
            seats: crate::provenance::Provenance::new(),
            group_by_seat: false,
            left_stamp: None,
            right_stamp: None,
            left_path: label,
            right_path: PathBuf::from("/dev/null"),
            left_is_real_file: false,
            left_lines,
            right_lines: Vec::new(),
            left_line_nums: Vec::new(),
            right_line_nums: Vec::new(),
            patch_max: (0, 0),
            rows,
            ws_mode: DiffWhitespace::Off,
            display_rows: None,
            right_to_raw: Vec::new(),
            scroll: 0,
            scroll_x: 0,
            split_left: None,
            viewport_rows: 0,
            center_target: None,
            bytes_differ_but_lines_equal: false,
            coarse: false,
            unified: true,
            selection: None,
            cursor: None,
            find: DiffFindState::default(),
            nav_anchor: None,
            left_is_git_head: false,
            right_is_unsaved: false,
            right_buffer: None,

            text_encoding: encoding_rs::UTF_8,
            left_crlf: Vec::new(),
            right_crlf: Vec::new(),
            left_no_final_nl: false,
            right_no_final_nl: false,
            syntax: Default::default(),
        }
    }

    /// Build a side-by-side diff from the raw stdout of `git diff` (or
    /// `git show`, `git diff --staged`, etc.) by separating the parsed text
    /// into a left (old) and right (new) stream and emitting the same
    /// Equal/Removed/Added/Replaced rows the two-column renderer uses for
    /// file-vs-file diffs. Real per-side line numbers are parsed from each
    /// `@@ -a,b +c,d @@` header while commit metadata, `diff --git` file
    /// headers, and `@@` hunk headers stay unnumbered banners (#964).
    ///
    /// Empty `raw` produces a single unnumbered Equal row carrying
    /// "(no changes)" so the renderer always has something to paint.
    pub fn build_side_by_side_from_git_text(label: PathBuf, raw: &str) -> Self {
        let mut left_lines: Vec<String> = Vec::new();
        let mut right_lines: Vec<String> = Vec::new();
        let mut left_line_nums: Vec<Option<usize>> = Vec::new();
        let mut right_line_nums: Vec<Option<usize>> = Vec::new();
        let mut rows: Vec<DiffRow> = Vec::new();
        if raw.trim().is_empty() {
            left_lines.push(String::from("(no changes)"));
            right_lines.push(String::from("(no changes)"));
            left_line_nums.push(None);
            right_line_nums.push(None);
            rows.push(DiffRow::Equal { left: 0, right: 0 });
            return Self {
                source: DiffSource::Static,
                working_compare: None,
                swapped: false,
                commit_infos: Vec::new(),
                commit_hover_regions: Vec::new(),
                left_title: None,
                right_title: None,
                seats: crate::provenance::Provenance::new(),
                group_by_seat: false,
                left_stamp: None,
                right_stamp: None,
                left_path: label,
                right_path: PathBuf::new(),
                left_is_real_file: false,
                left_lines,
                right_lines,
                left_line_nums,
                right_line_nums,
                patch_max: (0, 0),
                rows,
                ws_mode: DiffWhitespace::Off,
                display_rows: None,
                right_to_raw: Vec::new(),
                scroll: 0,
                scroll_x: 0,
                split_left: None,
                viewport_rows: 0,
                center_target: None,
                bytes_differ_but_lines_equal: false,
                coarse: false,
                unified: false,
                selection: None,
                cursor: None,
                find: DiffFindState::default(),
                nav_anchor: None,
                left_is_git_head: false,
                right_is_unsaved: false,
                right_buffer: None,

                text_encoding: encoding_rs::UTF_8,
                left_crlf: Vec::new(),
                right_crlf: Vec::new(),
                left_no_final_nl: false,
                right_no_final_nl: false,
                // The placeholder is not code.
                syntax: crate::widgets::diff_syntax::DiffSyntax::with_runs(Vec::new(), Vec::new()),
            };
        }
        let mut pending_remove: Vec<usize> = Vec::new();
        let mut pending_add: Vec<usize> = Vec::new();
        let flush = |pending_remove: &mut Vec<usize>,
                     pending_add: &mut Vec<usize>,
                     rows: &mut Vec<DiffRow>| {
            let pair = pending_remove.len().min(pending_add.len());
            for k in 0..pair {
                rows.push(DiffRow::Replaced {
                    left: pending_remove[k],
                    right: pending_add[k],
                });
            }
            for &left in pending_remove.iter().skip(pair) {
                rows.push(DiffRow::Removed { left });
            }
            for &right in pending_add.iter().skip(pair) {
                rows.push(DiffRow::Added { right });
            }
            pending_remove.clear();
            pending_add.clear();
        };
        // `---` / `+++` / `index` are file headers only before a file's
        // first hunk. Inside one, `--- x` is a removed `-- x` (an SQL, Lua
        // or Haskell comment) and must be shown, not skipped as noise.
        // Commit preamble lines before the first `diff --git` also stay in
        // header mode so bullet points (`- fix`) are not parsed as removed code.
        let mut in_header = true;
        let mut parents = 1;
        let mut old = (0, 0);
        let mut new = (0, 0);
        // The language of the file whose hunks follow (#2020), and each
        // side's line's language: `None` for a header, a commit message or
        // a file with no grammar, so each hunk is coloured on its own.
        let mut lang: Option<crate::highlight::LangKind> = None;
        let mut left_langs: Vec<Option<crate::highlight::LangKind>> = Vec::new();
        let mut right_langs: Vec<Option<crate::highlight::LangKind>> = Vec::new();
        for line in raw.split('\n') {
            // A merge commit's combined diff (`git show <merge>`) starts each
            // file with `diff --cc` / `diff --combined`: headers follow it too.
            // Its lines carry a sign per parent, so they are not coloured.
            let is_combined_hdr =
                line.starts_with("diff --cc ") || line.starts_with("diff --combined ");
            let is_git_hdr = line.starts_with("diff --git ");
            if is_combined_hdr || is_git_hdr || (old.1 == 0 && new.1 == 0) {
                in_header = true;
            }
            if is_combined_hdr || is_git_hdr {
                old = (0, 0);
                new = (0, 0);
                parents = if is_combined_hdr { 2 } else { 1 };
                lang = None;
            }
            if is_git_hdr {
                // `diff.noprefix`, `diff.mnemonicPrefix` and custom prefixes
                // write the paths without `a/` and `b/`; the header's last
                // word still ends in the new file's name.
                let last_word = line.rsplit(' ').next().map(|w| w.trim_matches('"'));
                lang = parse_diff_git_new_path(line)
                    .and_then(|p| crate::highlight::lang_for_path(Path::new(&p)))
                    .or_else(|| crate::highlight::lang_for_path(Path::new(last_word?)));
            }
            let code = if in_header { None } else { lang };
            if is_git_hdr || is_combined_hdr || line.starts_with("@@") {
                if line.starts_with("@@") {
                    in_header = false;
                    parents = line.bytes().take_while(|&b| b == b'@').count() - 1;
                    let (left, right) = parse_hunk_ranges(line).unwrap_or_default();
                    old = left.unwrap_or_default();
                    new = right.unwrap_or_default();
                }
                flush(&mut pending_remove, &mut pending_add, &mut rows);
                let i = left_lines.len();
                let j = right_lines.len();
                left_lines.push(line.to_string());
                right_lines.push(line.to_string());
                left_line_nums.push(None);
                right_line_nums.push(None);
                left_langs.push(None);
                right_langs.push(None);
                rows.push(DiffRow::Equal { left: i, right: j });
            } else if line.starts_with("\\ No newline")
                || (in_header
                    && (line.starts_with("index ")
                        || line.starts_with("--- ")
                        || line.starts_with("+++ ")
                        || line == "---"
                        || line == "+++"
                        || line.starts_with("new file mode")
                        || line.starts_with("deleted file mode")
                        || line.starts_with("old mode")
                        || line.starts_with("new mode")
                        || line.starts_with("similarity index")
                        || line.starts_with("dissimilarity index")
                        || line.starts_with("rename from")
                        || line.starts_with("rename to")
                        || line.starts_with("copy from")
                        || line.starts_with("copy to")))
            {
                // Header / metadata noise — skip; the `diff --git` line
                // already names the file pair.
                continue;
            } else if !in_header
                && parents == 1
                && let Some(rest) = line.strip_prefix('-')
            {
                let i = left_lines.len();
                let l_num = take_patch_line(&mut old);
                left_lines.push(rest.to_string());
                left_line_nums.push(l_num);
                left_langs.push(code);
                pending_remove.push(i);
            } else if !in_header
                && parents == 1
                && let Some(rest) = line.strip_prefix('+')
            {
                let j = right_lines.len();
                let r_num = take_patch_line(&mut new);
                right_lines.push(rest.to_string());
                right_line_nums.push(r_num);
                right_langs.push(code);
                pending_add.push(j);
            } else {
                flush(&mut pending_remove, &mut pending_add, &mut rows);
                let (body, l_num, r_num) = if in_header {
                    (line, None, None)
                } else if parents > 1 {
                    // Combined rows have a sign per parent. A minus in any
                    // parent column means the line is absent from the result.
                    let removed = line.as_bytes().iter().take(parents).any(|&b| b == b'-');
                    let result = if removed {
                        None
                    } else {
                        take_patch_line(&mut new)
                    };
                    (line, None, result)
                } else if line.is_empty() || line.starts_with(' ') {
                    let ctx = line.strip_prefix(' ').unwrap_or(line);
                    (ctx, take_patch_line(&mut old), take_patch_line(&mut new))
                } else {
                    (line, None, None)
                };
                let i = left_lines.len();
                let j = right_lines.len();
                left_lines.push(body.to_string());
                right_lines.push(body.to_string());
                left_line_nums.push(l_num);
                right_line_nums.push(r_num);
                let row_lang = if l_num.is_some() || r_num.is_some() {
                    code
                } else {
                    None
                };
                left_langs.push(row_lang);
                right_langs.push(row_lang);
                rows.push(DiffRow::Equal { left: i, right: j });
            }
        }
        flush(&mut pending_remove, &mut pending_add, &mut rows);
        Self {
            source: DiffSource::Static,
            working_compare: None,
            swapped: false,
            commit_infos: Vec::new(),
            commit_hover_regions: Vec::new(),
            left_title: None,
            right_title: None,
            seats: crate::provenance::Provenance::new(),
            group_by_seat: false,
            left_stamp: None,
            right_stamp: None,
            left_path: label,
            right_path: PathBuf::new(),
            left_is_real_file: false,
            left_lines,
            right_lines,
            patch_max: (
                left_line_nums.iter().flatten().copied().max().unwrap_or(0),
                right_line_nums.iter().flatten().copied().max().unwrap_or(0),
            ),
            left_line_nums,
            right_line_nums,
            rows,
            ws_mode: DiffWhitespace::Off,
            display_rows: None,
            right_to_raw: Vec::new(),
            scroll: 0,
            scroll_x: 0,
            split_left: None,
            viewport_rows: 0,
            center_target: None,
            bytes_differ_but_lines_equal: false,
            coarse: false,
            unified: false,
            selection: None,
            cursor: None,
            find: DiffFindState::default(),
            nav_anchor: None,
            left_is_git_head: false,
            right_is_unsaved: false,
            right_buffer: None,

            text_encoding: encoding_rs::UTF_8,
            left_crlf: Vec::new(),
            right_crlf: Vec::new(),
            left_no_final_nl: false,
            right_no_final_nl: false,
            syntax: crate::widgets::diff_syntax::DiffSyntax::with_runs(
                crate::widgets::diff_syntax::runs_of(&left_langs),
                crate::widgets::diff_syntax::runs_of(&right_langs),
            ),
        }
    }

    /// 1-based line number for `left_lines[idx]`, or `None` for an unnumbered
    /// metadata / header row in a raw git patch diff (#964).
    pub fn left_line_number(&self, idx: usize) -> Option<usize> {
        if self.left_line_nums.is_empty() {
            Some(idx + 1)
        } else {
            self.left_line_nums.get(idx).copied().flatten()
        }
    }

    /// 1-based line number for `right_lines[idx]`, or `None` for an unnumbered
    /// metadata / header row in a raw git patch diff (#964).
    pub fn right_line_number(&self, idx: usize) -> Option<usize> {
        if self.right_line_nums.is_empty() {
            Some(idx + 1)
        } else {
            self.right_line_nums.get(idx).copied().flatten()
        }
    }

    /// Largest 1-based line number shown in the left gutter (drives gutter width).
    pub fn max_left_line_number(&self) -> usize {
        if self.left_line_nums.is_empty() {
            self.left_lines.len()
        } else {
            self.patch_max.0
        }
    }

    /// Largest 1-based line number shown in the right gutter (drives gutter width).
    pub fn max_right_line_number(&self) -> usize {
        if self.right_line_nums.is_empty() {
            self.right_lines.len()
        } else {
            self.patch_max.1
        }
    }

    /// Width in cells of the left line-number gutter (digits + 1 trailing space).
    pub fn left_gutter_width(&self) -> u16 {
        self.max_left_line_number().saturating_add(1).ilog10() as u16 + 2
    }

    /// Width in cells of the right line-number gutter (digits + 1 trailing space).
    pub fn right_gutter_width(&self) -> u16 {
        self.max_right_line_number().saturating_add(1).ilog10() as u16 + 2
    }

    /// True when `row_idx` is an unnumbered metadata / file-header / hunk-header
    /// banner row in a raw patch diff (painted once full-width instead of as a
    /// duplicated numbered file row, #964).
    pub fn is_meta_row(&self, row_idx: usize) -> bool {
        if self.left_line_nums.is_empty() {
            return false;
        }
        matches!(
            self.display_rows().get(row_idx),
            Some(DiffRow::Equal { left, right })
                if self.left_line_number(*left).is_none()
                    && self.right_line_number(*right).is_none()
        )
    }

    /// Every occurrence of `needle` across both columns, in reading order
    /// (top to bottom, left column before right within a row). An Equal
    /// row carries the same text on both sides, so a hit there is reported
    /// twice — once per visible column — matching what the user sees.
    /// Unnumbered metadata/banner rows are painted once, so they report once.
    pub fn find_matches(&self, needle: &str, opts: SearchOpts) -> Vec<DiffMatch> {
        let mut out: Vec<DiffMatch> = Vec::new();
        if needle.is_empty() {
            return out;
        }
        for (row_idx, row) in self.display_rows().iter().enumerate() {
            let left_idx = match row {
                DiffRow::Equal { left, .. }
                | DiffRow::Removed { left }
                | DiffRow::Replaced { left, .. } => Some(*left),
                DiffRow::Added { .. } => None,
            };
            if let Some(line) = left_idx.and_then(|i| self.left_lines.get(i)) {
                for (col, len) in line_matches(line, opts, needle) {
                    out.push(DiffMatch {
                        row: row_idx,
                        side: DiffSide::Left,
                        col_chars: col,
                        len_chars: len,
                    });
                }
            }
            if self.is_meta_row(row_idx) {
                continue;
            }
            let right_idx = match row {
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. } => Some(*right),
                DiffRow::Removed { .. } => None,
            };
            if let Some(line) = right_idx.and_then(|i| self.right_lines.get(i)) {
                for (col, len) in line_matches(line, opts, needle) {
                    out.push(DiffMatch {
                        row: row_idx,
                        side: DiffSide::Right,
                        col_chars: col,
                        len_chars: len,
                    });
                }
            }
        }
        out
    }

    /// [`Self::find_matches`] restricted to one column, in row order. Diff
    /// Vim search navigates with this so its hits and the painted find
    /// highlight come from the same matcher instead of drifting apart;
    /// `include_zero_width` keeps `^`, `$`, `\<` hits that Vim hops onto,
    /// while the highlight pass leaves it false because they cover no cells.
    pub fn find_matches_on(
        &self,
        side: DiffSide,
        needle: &str,
        opts: SearchOpts,
        include_zero_width: bool,
    ) -> Vec<DiffMatch> {
        let mut out: Vec<DiffMatch> = Vec::new();
        if needle.is_empty() {
            return out;
        }
        for (row_idx, row) in self.display_rows().iter().enumerate() {
            if side == DiffSide::Right && self.is_meta_row(row_idx) {
                continue;
            }
            self.find_matches_in_row(
                row_idx,
                row,
                side,
                needle,
                opts,
                include_zero_width,
                &mut out,
            );
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn find_matches_in_row(
        &self,
        row_idx: usize,
        row: &DiffRow,
        side: DiffSide,
        needle: &str,
        opts: SearchOpts,
        include_zero_width: bool,
        out: &mut Vec<DiffMatch>,
    ) {
        let idx = match (side, row) {
            (
                DiffSide::Left,
                DiffRow::Equal { left, .. }
                | DiffRow::Removed { left }
                | DiffRow::Replaced { left, .. },
            ) => Some(*left),
            (
                DiffSide::Right,
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. },
            ) => Some(*right),
            _ => None,
        };
        let line = idx.and_then(|i| match side {
            DiffSide::Left => self.left_lines.get(i),
            DiffSide::Right => self.right_lines.get(i),
        });
        if let Some(line) = line {
            let hits = if include_zero_width {
                line_matches_with_zero_width(line, opts, needle)
            } else {
                line_matches(line, opts, needle)
            };
            for (col, len) in hits {
                out.push(DiffMatch {
                    row: row_idx,
                    side,
                    col_chars: col,
                    len_chars: len,
                });
            }
        }
    }

    /// Scroll the viewport so `m` is visible both vertically (its row lands
    /// inside `viewport_rows`) and horizontally (its char span lands inside
    /// `text_cols`). Mirrors the plain-editor `jump_editor_to_match` logic.
    pub fn scroll_to_match(&mut self, m: DiffMatch, viewport_rows: usize, text_cols: usize) {
        // A find jump relocates the viewport independently of hunk
        // navigation, so the next ↑/↓ should re-anchor on the match, not
        // on the stale hunk we last stepped to.
        self.nav_anchor = None;
        if viewport_rows > 0 {
            if m.row < self.scroll {
                self.scroll = m.row;
            } else if m.row >= self.scroll + viewport_rows {
                self.scroll = m.row + 1 - viewport_rows;
            }
        }
        if text_cols > 0 {
            let end = m.col_chars + m.len_chars;
            if m.col_chars < self.scroll_x {
                self.scroll_x = m.col_chars;
            } else if end > self.scroll_x + text_cols {
                self.scroll_x = end - text_cols;
            }
        }
    }

    /// A raw patch can mention many files. Only whole-file comparisons
    /// have a one-to-one mapping to a writable buffer (#1604).
    pub fn right_is_editable(&self) -> bool {
        !self.unified
            && !self.right_path.as_os_str().is_empty()
            && matches!(
                self.source,
                DiffSource::HeadVsWorking { .. }
                    | DiffSource::FixedLeft { .. }
                    | DiffSource::TwoFiles
            )
    }

    pub fn is_editing_right(&self) -> bool {
        self.right_is_editable() && self.selection.is_some_and(|s| s.side == DiffSide::Right)
    }

    /// Map through the visible alignment, including ignore-whitespace
    /// modes. A deletion gap is not a position in the next line of text.
    pub fn right_position(&self, row: usize, col: usize) -> Option<(usize, usize)> {
        if self.right_lines.is_empty() {
            return Some((0, 0));
        }
        let &right = match self.display_rows().get(row)? {
            DiffRow::Equal { right, .. }
            | DiffRow::Added { right }
            | DiffRow::Replaced { right, .. } => right,
            DiffRow::Removed { .. } => return None,
        };
        Some((right, col.min(self.right_lines[right].chars().count())))
    }

    pub fn right_display_row(&self, line: usize) -> usize {
        self.display_rows()
            .iter()
            .position(|row| match row {
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. } => *right == line,
                DiffRow::Removed { .. } => false,
            })
            .unwrap_or(0)
    }

    /// Keep the left snapshot byte-exact across right-side edits. Use
    /// the same comparison, newline metadata and display lenses as opening
    /// the diff, even when saving normalises line endings.
    pub fn replace_right(&mut self, lines: Vec<String>, text: &str, dirty: bool) {
        let mut left = String::new();
        for (i, line) in self.left_lines.iter().enumerate() {
            left.push_str(line);
            if self.left_crlf.get(i) == Some(&true) {
                left.push('\r');
            }
            if i + 1 < self.left_lines.len() || !self.left_no_final_nl {
                left.push('\n');
            }
        }
        // Keep pathological replacements out of the keystroke path.
        // Save and Undo back to clean get the full comparison budget.
        let budget = if dirty {
            std::time::Duration::from_millis(12)
        } else {
            DIFF_DEADLINE
        };
        let mut next = Self::build_with_budget(
            self.left_path.clone(),
            self.right_path.clone(),
            self.left_lines.clone(),
            lines,
            Some(&left),
            Some(text),
            budget,
        );
        next.carry_view_with_budget(self, budget);
        next.source = std::mem::replace(&mut self.source, DiffSource::Static);
        next.text_encoding = self.text_encoding;
        next.left_stamp = self.left_stamp;
        next.right_stamp = self.right_stamp;
        *self = next;
    }

    pub fn start_selection(&mut self, side: DiffSide, row: usize, col: usize) {
        let row = row.min(self.display_rows().len().saturating_sub(1));
        let side = if self.unified { DiffSide::Left } else { side };
        // A click is also a hunk-action/jump anchor, like a landed jump; a
        // later jump or scroll then supersedes it (see `action_row`).
        self.nav_anchor = Some(row);
        self.selection = Some(DiffSelection {
            side,
            anchor_row: row,
            anchor_col: col,
            head_row: row,
            head_col: col,
        });
        self.cursor = Some(DiffCursor::new(side, row, col));
    }

    pub fn extend_selection_to(&mut self, row: usize, col: usize) {
        let max_row = self.display_rows().len().saturating_sub(1);
        let row = row.min(max_row);
        if let Some(sel) = self.selection.as_mut() {
            sel.head_row = row;
            sel.head_col = col;
            self.cursor = Some(DiffCursor::new(sel.side, row, col));
        }
    }

    pub fn clear_selection(&mut self) {
        // Leaving a selection keeps the cursor where it already is: Visual
        // `Esc` in the diff view must not make the caret vanish, and the
        // selection head is exclusive so deriving from it would move the
        // caret one column to the right. Only a selection with no cursor at
        // all (legacy drag paths) falls back to its head.
        let selection = self.selection.take();
        if let Some(sel) = selection
            && self.cursor.is_none()
        {
            self.cursor = Some(DiffCursor::new(sel.side, sel.head_row, sel.head_col));
        }
        self.cursor = self.cursor.and_then(|c| self.clamp_cursor(c));
    }

    /// Clear both selection and cursor (a click outside the text area).
    pub fn clear_caret(&mut self) {
        self.selection = None;
        self.cursor = None;
    }

    /// The text on one side of a diff row, `""` when that side has no line
    /// on the row (an Added/Removed row's blank half).
    pub fn side_line(&self, row_idx: usize, side: DiffSide) -> &str {
        let (left, right) = match self.display_rows().get(row_idx) {
            Some(DiffRow::Equal { left, right } | DiffRow::Replaced { left, right }) => {
                (Some(*left), Some(*right))
            }
            Some(DiffRow::Removed { left }) => (Some(*left), None),
            Some(DiffRow::Added { right }) => (None, Some(*right)),
            None => (None, None),
        };
        let (lines, idx) = match side {
            DiffSide::Left => (&self.left_lines, left),
            DiffSide::Right => (&self.right_lines, right),
        };
        idx.and_then(|i| lines.get(i)).map_or("", String::as_str)
    }

    /// Length in characters of the side text on a diff row.
    pub fn side_line_len(&self, row_idx: usize, side: DiffSide) -> usize {
        self.side_line(row_idx, side).chars().count()
    }

    /// Highest valid Normal-mode cursor column on a row: the last character
    /// (or 0 on an empty / blank-side row).
    pub fn side_max_col(&self, row_idx: usize, side: DiffSide) -> usize {
        self.side_line_len(row_idx, side).saturating_sub(1)
    }

    /// Clamp a cursor to the diff's existing rows and the active side's
    /// text; keeps `goal_col` intact so vertical motions can restore it.
    pub fn clamp_cursor(&self, cursor: DiffCursor) -> Option<DiffCursor> {
        let rows_len = self.display_rows().len();
        if rows_len == 0 {
            return None;
        }
        let side = if self.unified {
            DiffSide::Left
        } else {
            cursor.side
        };
        let row = cursor.row.min(rows_len - 1);
        let col = cursor.col.min(self.side_max_col(row, side));
        Some(DiffCursor {
            side,
            row,
            col,
            goal_col: cursor.goal_col,
        })
    }

    /// Return the active Normal/Vim cursor, creating one at the top of the
    /// viewport (right column, or the only column of a unified deletion
    /// view) when the view has none yet.
    pub fn ensure_cursor(&mut self) -> Option<DiffCursor> {
        if self.display_rows().is_empty() {
            return None;
        }
        if let Some(c) = self.cursor
            && let Some(clamped) = self.clamp_cursor(c)
        {
            self.cursor = Some(clamped);
            return Some(clamped);
        }
        if let Some(sel) = self.selection {
            let c = DiffCursor::new(sel.side, sel.head_row, sel.head_col);
            let c = self.clamp_cursor(c)?;
            self.cursor = Some(c);
            return Some(c);
        }
        let side = if self.unified {
            DiffSide::Left
        } else {
            DiffSide::Right
        };
        let row = self.scroll.min(self.rows.len() - 1);
        let c = self.clamp_cursor(DiffCursor::new(side, row, 0))?;
        self.cursor = Some(c);
        Some(c)
    }

    /// Immutable twin of [`Self::ensure_cursor`]: returns the clamped
    /// active cursor when one exists (or can be derived from a selection),
    /// without allocating a new one at the top of the viewport.
    pub fn ensure_cursor_copy(&self) -> Option<DiffCursor> {
        if !self.rows.is_empty() {
            if let Some(c) = self.cursor
                && let Some(clamped) = self.clamp_cursor(c)
            {
                return Some(clamped);
            }
            if let Some(sel) = self.selection {
                return self.clamp_cursor(DiffCursor::new(sel.side, sel.head_row, sel.head_col));
            }
        }
        None
    }

    /// Place a Normal-mode cursor, clearing any drag/Visual selection.
    pub fn set_normal_cursor(&mut self, cursor: DiffCursor) {
        let Some(c) = self.clamp_cursor(cursor) else {
            return;
        };
        self.selection = None;
        self.cursor = Some(c);
        self.nav_anchor = None;
    }

    /// Place the keyboard cursor without touching the selection (Visual
    /// mode updates its selection bands separately, in one sync step).
    pub fn set_cursor(&mut self, cursor: DiffCursor) {
        if let Some(c) = self.clamp_cursor(cursor) {
            self.cursor = Some(c);
        }
    }

    /// Replace the visible selection range for Vim Visual mode. `anchor` is
    /// the inclusive start and `head` the inclusive cursor end; both are
    /// converted to the exclusive head [`DiffSelection`] stores. The actual
    /// cursor stays at `cursor` so the terminal caret paints on the right
    /// character.
    pub fn set_visual_selection(
        &mut self,
        side: DiffSide,
        anchor: (usize, usize),
        cursor: DiffCursor,
    ) {
        let side = if self.unified { DiffSide::Left } else { side };
        let (lo, hi) = if anchor <= (cursor.row, cursor.col) {
            (anchor, (cursor.row, cursor.col))
        } else {
            ((cursor.row, cursor.col), anchor)
        };
        let last_row = self.rows.len().saturating_sub(1);
        let lo_row = lo.0.min(last_row);
        let lo_col = lo.1.min(self.side_line_len(lo_row, side));
        let hi_row = hi.0.min(last_row);
        let hi_len = self.side_line_len(hi_row, side);
        let inclusive_end = if hi_len == 0 {
            0
        } else {
            (hi.1 + 1).min(hi_len)
        };
        self.selection = Some(DiffSelection {
            side,
            anchor_row: lo_row,
            anchor_col: lo_col,
            head_row: hi_row,
            head_col: inclusive_end,
        });
        self.cursor = self.clamp_cursor(cursor);
    }

    /// Replace the visible selection range as whole lines (Vim Visual Line
    /// mode), from `anchor_row` through `cursor_row` inclusive.
    pub fn set_visual_line_selection(
        &mut self,
        side: DiffSide,
        anchor_row: usize,
        cursor_row: usize,
    ) {
        let side = if self.unified { DiffSide::Left } else { side };
        let (lo, hi) = (anchor_row.min(cursor_row), anchor_row.max(cursor_row));
        let hi = hi.min(self.rows.len().saturating_sub(1));
        let len = self.side_line_len(hi, side);
        self.selection = Some(DiffSelection {
            side,
            anchor_row: lo.min(hi),
            anchor_col: 0,
            head_row: hi,
            head_col: len,
        });
    }

    /// Double-click word selection. Snaps the selection to the word
    /// boundaries containing `col` on the source line that backs
    /// `row` on the chosen side. Same word-boundary semantics as the
    /// regular text editor: a "word" is a maximal run of
    /// alphanumeric-or-underscore characters. A click on whitespace
    /// or punctuation clears the selection and returns without anchoring
    /// anything, matching VS Code / standard text-editor behaviour.
    pub fn select_word_at(&mut self, side: DiffSide, row: usize, col: usize) {
        let Some(row_data) = self.display_rows().get(row).copied() else {
            self.selection = None;
            self.cursor = None;
            return;
        };
        let line_idx = match (side, row_data) {
            (DiffSide::Left, DiffRow::Equal { left, .. })
            | (DiffSide::Left, DiffRow::Removed { left })
            | (DiffSide::Left, DiffRow::Replaced { left, .. }) => Some(left),
            (DiffSide::Right, DiffRow::Equal { right, .. })
            | (DiffSide::Right, DiffRow::Added { right })
            | (DiffSide::Right, DiffRow::Replaced { right, .. }) => Some(right),
            _ => None,
        };
        let lines = match side {
            DiffSide::Left => &self.left_lines,
            DiffSide::Right => &self.right_lines,
        };
        let chars: Vec<char> = line_idx
            .and_then(|i| lines.get(i))
            .map(|text| text.chars().collect())
            .unwrap_or_default();
        let c = col.min(chars.len());
        let pivot = if !chars.is_empty() && c < chars.len() && is_word_char(chars[c]) {
            Some(c)
        } else if c == chars.len() && c > 0 && is_word_char(chars[c - 1]) {
            Some(c - 1)
        } else {
            None
        };
        let Some(p) = pivot else {
            // Double-click on punctuation, whitespace or the blank side of a
            // change: no word selection, but the caret still lands there.
            self.selection = None;
            self.cursor = self.clamp_cursor(DiffCursor::new(side, row, c));
            return;
        };
        let mut start = p;
        while start > 0 && is_word_char(chars[start - 1]) {
            start -= 1;
        }
        let mut end = p + 1;
        while end < chars.len() && is_word_char(chars[end]) {
            end += 1;
        }
        self.nav_anchor = Some(row);
        self.selection = Some(DiffSelection {
            side,
            anchor_row: row,
            anchor_col: start,
            head_row: row,
            head_col: end,
        });
        // The diff selection half is exclusive, but the Normal-mode cursor
        // sits on the last selected character (Vim's inclusive Visual end).
        let cursor_col = end.saturating_sub(1).max(start);
        self.cursor = self.clamp_cursor(DiffCursor::new(side, row, cursor_col));
    }

    /// Linearise `side`'s text between `start` (inclusive) and `end`
    /// (exclusive) across diff rows, inserting newlines between rows.
    /// Rows with no text on that side contribute an empty line, matching
    /// the visible row geometry. Returns `None` only when there are no rows.
    pub fn side_text_between(
        &self,
        side: DiffSide,
        start: (usize, usize),
        end: (usize, usize),
    ) -> Option<String> {
        let last_row = self.display_rows().len().checked_sub(1)?;
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let sr = start.0.min(last_row);
        let er = end.0.min(last_row);
        let mut out = String::new();
        for (emitted, row_idx) in (sr..=er).enumerate() {
            let text = self.side_line(row_idx, side);
            let chars: Vec<char> = text.chars().collect();
            let (cs, ce) = if sr == er {
                (start.1.min(chars.len()), end.1.min(chars.len()))
            } else if row_idx == sr {
                (start.1.min(chars.len()), chars.len())
            } else if row_idx == er {
                (0, end.1.min(chars.len()))
            } else {
                (0, chars.len())
            };
            if ce < cs {
                continue;
            }
            if emitted > 0 {
                out.push('\n');
            }
            out.extend(chars[cs..ce].iter());
        }
        Some(out)
    }

    /// Linearise the active selection into a copyable string. Walks the
    /// chosen side's source-line texts for the selected `diff.rows` range,
    /// clipping the first and last lines to the selection's char bounds.
    /// Rows that are blank on the selected side (Added rows when Left is
    /// selected, or Removed rows when Right is selected) contribute an
    /// empty line so the row geometry the user sees matches the copied
    /// payload.
    pub fn selection_text(&self) -> Option<String> {
        let sel = self.selection?;
        if !sel.has_area() {
            return None;
        }
        let (start, end) = sel.normalized();
        let lines = match sel.side {
            DiffSide::Left => &self.left_lines,
            DiffSide::Right => &self.right_lines,
        };
        let mut out = String::new();
        for (emitted, row_idx) in (start.0..=end.0).enumerate() {
            let Some(row) = self.display_rows().get(row_idx).copied() else {
                break;
            };
            let line_idx = match (sel.side, row) {
                (DiffSide::Left, DiffRow::Equal { left, .. })
                | (DiffSide::Left, DiffRow::Removed { left })
                | (DiffSide::Left, DiffRow::Replaced { left, .. }) => Some(left),
                (DiffSide::Right, DiffRow::Equal { right, .. })
                | (DiffSide::Right, DiffRow::Added { right })
                | (DiffSide::Right, DiffRow::Replaced { right, .. }) => Some(right),
                _ => None,
            };
            let text = line_idx
                .and_then(|i| lines.get(i).cloned())
                .unwrap_or_default();
            let chars: Vec<char> = text.chars().collect();
            let (cs, ce) = if start.0 == end.0 {
                (start.1.min(chars.len()), end.1.min(chars.len()))
            } else if row_idx == start.0 {
                (start.1.min(chars.len()), chars.len())
            } else if row_idx == end.0 {
                (0, end.1.min(chars.len()))
            } else {
                (0, chars.len())
            };
            if emitted > 0 {
                out.push('\n');
            }
            out.extend(chars[cs..ce].iter());
        }
        if out.is_empty() { None } else { Some(out) }
    }

    /// The literal substring an active single-row selection covers, used to
    /// drive the "highlight every other occurrence" box (VS Code's
    /// `editor.selectionHighlight`). Returns `None` for a zero-area click,
    /// a multi-row selection (VS Code only highlights occurrences for
    /// single-line selections), a whitespace-only selection, or one past the
    /// `editor.selectionHighlightMaxLength` ceiling — mirroring the plain
    /// editor's `selection_occurrence_needle` exactly.
    pub fn selection_occurrence_needle(&self) -> Option<String> {
        let sel = self.selection?;
        if !sel.has_area() {
            return None;
        }
        let (start, end) = sel.normalized();
        if start.0 != end.0 {
            return None;
        }
        let line_idx = match (sel.side, *self.display_rows().get(start.0)?) {
            (DiffSide::Left, DiffRow::Equal { left, .. })
            | (DiffSide::Left, DiffRow::Removed { left })
            | (DiffSide::Left, DiffRow::Replaced { left, .. }) => left,
            (DiffSide::Right, DiffRow::Equal { right, .. })
            | (DiffSide::Right, DiffRow::Added { right })
            | (DiffSide::Right, DiffRow::Replaced { right, .. }) => right,
            _ => return None,
        };
        let lines = match sel.side {
            DiffSide::Left => &self.left_lines,
            DiffSide::Right => &self.right_lines,
        };
        let chars: Vec<char> = lines.get(line_idx)?.chars().collect();
        let cs = start.1.min(chars.len());
        let ce = end.1.min(chars.len());
        if ce <= cs {
            return None;
        }
        let text: String = chars[cs..ce].iter().collect();
        if text.trim().is_empty() || text.chars().count() > SELECTION_HIGHLIGHT_MAX_LEN {
            return None;
        }
        Some(text)
    }

    /// Length (in chars) of the longest line across both files. Used to
    /// clamp horizontal scrolling so the user can't pan into empty space
    /// past the end of the longest content.
    pub fn longest_line_chars(&self) -> usize {
        self.left_lines
            .iter()
            .chain(self.right_lines.iter())
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0)
    }

    pub fn total_rows(&self) -> usize {
        self.display_rows().len()
    }

    /// The active caret cell: the keyboard/Vim cursor when one exists,
    /// else the head of the active selection. A single click leaves both
    /// at the clicked cell, so this doubles as the read-only text cursor
    /// the renderer blinks and Enter/hunk actions anchor on.
    pub fn caret(&self) -> Option<(DiffSide, usize, usize)> {
        if let Some(c) = self.cursor {
            return Some((c.side, c.row, c.col));
        }
        self.selection.map(|s| (s.side, s.head_row, s.head_col))
    }

    pub fn caret_row(&self) -> Option<usize> {
        self.caret().map(|(_, row, _)| row)
    }

    fn row_left_text(&self, row_idx: usize) -> Option<&str> {
        match self.display_rows().get(row_idx)? {
            DiffRow::Equal { left, .. }
            | DiffRow::Removed { left }
            | DiffRow::Replaced { left, .. } => self.left_lines.get(*left).map(String::as_str),
            DiffRow::Added { .. } => None,
        }
    }

    /// Resolve a diff row to the file and one-based line it represents so
    /// Enter can open the working-tree file there.
    ///
    /// A single-file diff (built from two real paths) stores real file
    /// line numbers in each row, so the answer is `right_path` plus the
    /// row's new-side index. A multi-file `git diff` view stores the
    /// `diff --git` and `@@` headers as ordinary rows and indexes into a
    /// synthetic line array, so the file comes from the nearest preceding
    /// `diff --git` header and the line from the nearest `@@` hunk header
    /// plus a count of the right-bearing rows down to `row_idx`.
    fn nearest_right_line0(&self, row_idx: usize) -> Option<usize> {
        let rows = self.display_rows();
        let right_of = |r: &DiffRow| match r {
            DiffRow::Equal { right, .. }
            | DiffRow::Added { right }
            | DiffRow::Replaced { right, .. } => Some(*right),
            DiffRow::Removed { .. } => None,
        };
        (row_idx + 1..rows.len())
            .find_map(|i| rows.get(i).and_then(right_of))
            .or_else(|| {
                (0..row_idx)
                    .rev()
                    .find_map(|i| rows.get(i).and_then(right_of))
            })
    }

    pub fn jump_target(&self, row_idx: usize, root: &Path) -> Option<DiffJump> {
        let rows = self.display_rows();
        let row = *rows.get(row_idx)?;
        // 交换后工作文件在左（右为合成标签）：按住工作文件的左行号跳转。
        if self.swapped
            && matches!(
                self.source,
                DiffSource::HeadVsWorking { .. }
                    | DiffSource::FixedLeft { .. }
                    | DiffSource::WorkingCompare { .. }
            )
        {
            let (path, line0) = match row {
                DiffRow::Equal { left, .. }
                | DiffRow::Removed { left }
                | DiffRow::Replaced { left, .. } => (self.left_path.clone(), left),
                DiffRow::Added { .. } => return None,
            };
            return Some(DiffJump {
                path,
                line: line0 + 1,
            });
        }
        if !self.right_path.as_os_str().is_empty() {
            let (path, line0) = match row {
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. } => (self.right_path.clone(), right),
                // A removed line lives only on the left. When the left side
                // is a real file (two-file compare) open it there; when it's
                // a synthetic HEAD label the line is gone from the working
                // tree, so open the real right file at the nearest surviving
                // line instead of a label path that ENOENTs.
                DiffRow::Removed { left } => {
                    if self.left_is_real_file {
                        (self.left_path.clone(), left)
                    } else if self.right_path != Path::new("/dev/null") {
                        (self.right_path.clone(), self.nearest_right_line0(row_idx)?)
                    } else {
                        return None;
                    }
                }
            };
            return Some(DiffJump {
                path,
                line: line0 + 1,
            });
        }
        let mut file: Option<PathBuf> = None;
        let mut hunk_row: Option<usize> = None;
        let mut hunk_start: usize = 1;
        for i in (0..=row_idx).rev() {
            if !self.is_meta_row(i) {
                continue;
            }
            let Some(text) = self.row_left_text(i) else {
                continue;
            };
            if hunk_row.is_none() && text.starts_with("@@") {
                hunk_row = Some(i);
                if let Some(n) = parse_hunk_new_start(text) {
                    hunk_start = n;
                }
            }
            if let Some(rel) = parse_diff_git_new_path(text) {
                file = Some(root.join(rel));
                break;
            }
        }
        let path = file?;
        if let DiffRow::Equal { right, .. }
        | DiffRow::Added { right }
        | DiffRow::Replaced { right, .. } = row
            && let Some(line) = self.right_line_number(right)
        {
            return Some(DiffJump { path, line });
        }
        let start = hunk_row.unwrap_or(row_idx);
        let right_count = (start + 1..=row_idx)
            .filter(|&i| rows.get(i).is_some_and(row_has_right))
            .count();
        let line = if right_count == 0 {
            hunk_start
        } else {
            hunk_start.saturating_add(right_count - 1)
        };
        Some(DiffJump { path, line })
    }

    /// Manual scrolling drops a zero-area caret (the old behaviour, so a
    /// stale click cannot steer a later hunk action) while keeping an area
    /// selection alive for copying.
    fn drop_stale_caret_for_scroll(&mut self) {
        if self.selection.is_some_and(|s| !s.has_area()) {
            self.selection = None;
        }
        self.cursor = None;
    }

    pub fn scroll_up_by(&mut self, n: usize) {
        self.scroll = self.scroll.saturating_sub(n);
        self.nav_anchor = None;
        self.drop_stale_caret_for_scroll();
    }

    pub fn scroll_down_by(&mut self, n: usize) {
        let max = self.display_rows().len();
        // Clamp loosely here; render_diff also re-clamps against the live
        // viewport, so we don't need to know it at scroll time.
        self.scroll = (self.scroll + n).min(max);
        self.nav_anchor = None;
        self.drop_stale_caret_for_scroll();
    }

    pub fn scroll_home(&mut self) {
        self.scroll = 0;
        self.nav_anchor = None;
        self.drop_stale_caret_for_scroll();
    }

    pub fn scroll_end(&mut self) {
        self.scroll = self.display_rows().len();
        self.nav_anchor = None;
        self.drop_stale_caret_for_scroll();
    }

    pub fn scroll_left_by(&mut self, n: usize) {
        self.scroll_x = self.scroll_x.saturating_sub(n);
    }

    pub fn scroll_right_by(&mut self, n: usize) {
        let max = self.longest_line_chars();
        self.scroll_x = (self.scroll_x + n).min(max);
    }

    /// Indices into `rows` where each contiguous change hunk begins (an
    /// Added / Removed / Replaced row preceded by either start-of-file or
    /// an Equal row). Drives Next / Prev change navigation in the diff
    /// view and the "jump to first change on open" behaviour the Source
    /// Control panel relies on.
    pub fn hunk_starts(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut in_hunk = false;
        // Navigation follows the VIEW: with ignore-whitespace on, `↓` should
        // skip the hunks the user cannot see. Staging is unaffected — it reads
        // `self.rows` directly.
        for (i, r) in self.display_rows().iter().enumerate() {
            let is_change = !matches!(r, DiffRow::Equal { .. });
            if is_change && !in_hunk {
                out.push(i);
                in_hunk = true;
            } else if !is_change {
                in_hunk = false;
            }
        }
        out
    }

    /// First-row index of the first change hunk, or `None` when the two
    /// sides are identical.
    pub fn first_change_row(&self) -> Option<usize> {
        self.hunk_starts().into_iter().next()
    }

    /// First-row index of the next hunk strictly past `current`, or
    /// `None` when `current` is already in/past the last hunk.
    pub fn next_change_row(&self, current: usize) -> Option<usize> {
        self.hunk_starts().into_iter().find(|&s| s > current)
    }

    /// First-row index of the hunk that starts strictly before `current`,
    /// or `None` when `current` is already at/before the first hunk.
    pub fn prev_change_row(&self, current: usize) -> Option<usize> {
        self.hunk_starts().into_iter().rev().find(|&s| s < current)
    }

    /// Like `next_change_row`, but wraps around to the first hunk when
    /// `current` is at/past the last one. Used by the diff-pane ↓
    /// arrow and Alt+Down so a user reading bottom-to-top can keep clicking
    /// the same arrow to cycle through every hunk. Returns `None` only
    /// when the diff has no change rows at all.
    pub fn next_change_row_wrap(&self, current: usize) -> Option<usize> {
        let starts = self.hunk_starts();
        if starts.is_empty() {
            return None;
        }
        starts
            .iter()
            .find(|&&s| s > current)
            .copied()
            .or_else(|| starts.first().copied())
    }

    /// Mirror of `next_change_row_wrap` going the other way: when
    /// `current` sits at/before the first hunk, the next call wraps to
    /// the last hunk instead of stalling.
    ///
    /// A row inside a hunk (a multi-line change under a Vim caret or a
    /// click) skips that whole hunk: "previous" is the hunk before the
    /// caret's own, not the caret's hunk start, which would make
    /// Alt+Up look dead until pressed twice.
    pub fn prev_change_row_wrap(&self, current: usize) -> Option<usize> {
        let starts = self.hunk_starts();
        if starts.is_empty() {
            return None;
        }
        self.prev_change_row_before(current)
            .or_else(|| starts.last().copied())
    }

    /// 上一个 hunk 的非回绕版本：已位于第一个 hunk（或它之前）时返回
    /// `None`，让调用方切换到 CHANGES 的上一个差异文件的最后一个 hunk。
    /// 位于多行 hunk 内部时与 [`Self::prev_change_row_wrap`] 一样跳过当前
    /// hunk；该 hunk 是第一个时返回 `None`。
    fn prev_change_row_before(&self, current: usize) -> Option<usize> {
        let starts = self.hunk_starts();
        if starts.is_empty() {
            return None;
        }
        let inside = |row: usize| {
            self.display_rows()
                .get(row)
                .is_some_and(|r| !matches!(r, DiffRow::Equal { .. }))
        };
        let limit = if inside(current) {
            starts
                .iter()
                .rev()
                .copied()
                .find(|&s| s <= current)
                .unwrap_or(current)
        } else {
            current
        };
        starts.iter().rev().find(|&&s| s < limit).copied()
    }

    /// Park `scroll` two rows above `target` so the change row lands with
    /// a slice of context above it. Used before the diff body has been laid
    /// out (and as the pre-position before [`Self::center_on_row_at_render`]
    /// moves the row to the middle).
    pub fn scroll_to_row(&mut self, target: usize) {
        self.scroll = target.saturating_sub(2);
    }

    /// Offset from the top of the viewport that puts a row at its vertical
    /// middle: half the laid-out body height, rounded down. Before the view
    /// has been laid out (`viewport_rows == 0`) this keeps the historical
    /// two-row context.
    fn center_offset(&self) -> usize {
        if self.viewport_rows == 0 {
            2
        } else {
            (self.viewport_rows - 1) / 2
        }
    }

    /// Park `scroll` so `target` sits in the vertical middle of the last
    /// laid-out diff body, clamped to the scrollable range. Before the view
    /// has been laid out this fills in the two-row context of
    /// [`Self::scroll_to_row`].
    pub fn scroll_to_row_centered(&mut self, target: usize) {
        let scroll = target.saturating_sub(self.center_offset());
        let max_scroll = self.rows.len().saturating_sub(self.viewport_rows);
        self.scroll = scroll.min(max_scroll);
    }

    /// Park the viewport on `target` for a diff whose body height is not
    /// known yet: keep the two-row pre-position, anchor the hunk there so
    /// the first jump steps past it even when the body is too short to
    /// centre it, then centre the row once the first laid-out frame calls
    /// [`Self::apply_pending_center`].
    pub fn center_on_row_at_render(&mut self, target: usize) {
        self.scroll_to_row(target);
        self.nav_anchor = Some(target);
        self.center_target = Some(target);
    }

    /// Centre the row remembered by [`Self::center_on_row_at_render`] in the
    /// freshly laid-out body. A no-op when nothing is pending.
    pub fn apply_pending_center(&mut self) {
        if let Some(target) = self.center_target.take() {
            self.scroll_to_row_centered(target);
        }
    }

    /// Row to anchor the next hunk-to-hunk jump on. Prefers the active
    /// caret (a Vim move or click), then the last landed jump, then the row
    /// in the vertical middle of the viewport (where a centred hunk jump
    /// leaves the active change) when nothing has been focused yet.
    fn jump_anchor(&self) -> usize {
        self.caret_row()
            .or(self.nav_anchor)
            .unwrap_or_else(|| self.scroll.saturating_add(self.center_offset()))
    }

    /// After a hunk jump, keep the keyboard cursor on the landed row so
    /// Enter, Vim motions and the next jump agree with the action target.
    fn focus_jump_row(&mut self, row: usize) {
        let side = self.cursor.map(|c| c.side).unwrap_or(if self.unified {
            DiffSide::Left
        } else {
            DiffSide::Right
        });
        let col = self.cursor.map(|c| c.col).unwrap_or(0);
        self.selection = None;
        self.set_cursor(DiffCursor::new(side, row, col));
        self.nav_anchor = Some(row);
    }

    /// Scroll to the next change hunk, wrapping from the last hunk back to
    /// the first, and centre the landed hunk in the viewport. Tracks the
    /// landed row in `nav_anchor` so repeated forward jumps keep advancing
    /// even after the renderer clamps `scroll`. The shared backend for the
    /// diff-pane ↓ arrow and Alt+Down.
    pub fn jump_next_change(&mut self) {
        if let Some(row) = self.next_change_row_wrap(self.jump_anchor()) {
            if self.is_editing_right() {
                self.clear_selection();
            }
            self.scroll_to_row_centered(row);
            self.focus_jump_row(row);
        }
    }

    /// Mirror of `jump_next_change`: previous hunk, wrapping from the first
    /// back to the last and centring it. Backs the ↑ arrow and Alt+Up.
    pub fn jump_prev_change(&mut self) {
        if let Some(row) = self.prev_change_row_wrap(self.jump_anchor()) {
            if self.is_editing_right() {
                self.clear_selection();
            }
            self.scroll_to_row_centered(row);
            self.focus_jump_row(row);
        }
    }

    /// 是否已有真实定位（光标或上一次落点）。都没有时 `jump_anchor` 只是
    /// 视口中线，不能据此认为已经到文件末尾。
    fn has_navigation_anchor(&self) -> bool {
        self.caret_row().is_some() || self.nav_anchor.is_some()
    }

    /// 在当前文件内跳到下一个 hunk（已定位时不回绕），已到最后一个 hunk
    /// 时返回 `false`，让调用方继续切换到 CHANGES 的下一个差异文件。
    /// 尚未定位时（刚打开的非居中 diff）仍落到下一个 hunk 或首个 hunk。
    pub fn jump_next_change_within(&mut self) -> bool {
        let anchor = self.jump_anchor();
        let row = if self.has_navigation_anchor() {
            self.next_change_row(anchor)
        } else {
            self.next_change_row(anchor)
                .or_else(|| self.first_change_row())
        };
        let Some(row) = row else {
            return false;
        };
        self.scroll_to_row_centered(row);
        self.focus_jump_row(row);
        true
    }

    /// 在当前文件内跳到上一个 hunk（已定位时不回绕），已到第一个 hunk
    /// 时返回 `false`，让调用方切换到上一个差异文件的最后一个 hunk。
    /// 尚未定位时仍落到上一个 hunk 或末尾 hunk。
    pub fn jump_prev_change_within(&mut self) -> bool {
        let anchor = self.jump_anchor();
        let row = if self.has_navigation_anchor() {
            self.prev_change_row_before(anchor)
        } else {
            self.prev_change_row_before(anchor)
                .or_else(|| self.hunk_starts().last().copied())
        };
        let Some(row) = row else {
            return false;
        };
        self.scroll_to_row_centered(row);
        self.focus_jump_row(row);
        true
    }

    /// Jump to one specific hunk start row (a click on the diff's right-hand
    /// overview ruler), centring it and moving the diff caret there exactly
    /// like Alt+Down/Up and the header arrows. Out-of-range rows are ignored.
    pub fn jump_to_change_row(&mut self, row: usize) {
        if row >= self.display_rows().len() {
            return;
        }
        self.scroll_to_row_centered(row);
        self.focus_jump_row(row);
    }

    /// The row hunk actions (stage / unstage / revert) anchor on: the active
    /// caret first (a Normal-mode cursor or a click/Visual head), then the
    /// last hunk jump/target, then the top of the viewport — `hunk_range_at`
    /// falls forward to the first visible hunk. Manual scrolling drops a
    /// stale zero-area caret (see [`Self::drop_stale_caret_for_scroll`]) so
    /// `R` never destroys a hunk the user has not seen.
    pub fn action_row(&self) -> usize {
        self.caret_row().or(self.nav_anchor).unwrap_or(self.scroll)
    }

    /// The 1-based index of the change hunk at or following `row` among the
    /// hunks the VIEW navigates, and the total hunk count. `(0, 0)` when the
    /// diff has no change. An equal row belongs to the next hunk (the hunk
    /// an action there would run on), and a row after the last hunk keeps
    /// the last hunk's index.
    pub fn hunk_position_at(&self, row: usize) -> (usize, usize) {
        let starts = self.hunk_starts();
        let total = starts.len();
        if total == 0 {
            return (0, 0);
        }
        let rows = self.display_rows();
        if rows.is_empty() {
            return (0, total);
        }
        let row = row.min(rows.len().saturating_sub(1));
        let start = if matches!(rows[row], DiffRow::Equal { .. }) {
            starts
                .iter()
                .copied()
                .find(|&s| s >= row)
                .unwrap_or(starts[total - 1])
        } else {
            starts
                .iter()
                .copied()
                .rev()
                .find(|&s| s <= row)
                .unwrap_or(starts[0])
        };
        let index = starts.iter().position(|&s| s == start).unwrap_or(0) + 1;
        (index, total)
    }

    /// The rows the VIEW should paint and navigate: the whitespace-realigned
    /// diff when the toggle is on (#1014), the real diff otherwise. Staging
    /// and hunk patches always read [`Self::rows`] (mapping display rows back
    /// through their source line indices), so git patches stay byte-exact.
    pub fn display_rows(&self) -> &[DiffRow] {
        self.display_rows.as_deref().unwrap_or(&self.rows)
    }

    /// True when `right_idx` is an added or replaced line in the real
    /// un-normalised diff (`Self::rows`), independent of how `display_rows`
    /// realigns or classifies it (#1014).
    pub fn right_line_is_real_change(&self, display_row: usize, right_idx: usize) -> bool {
        let i = self
            .right_to_raw
            .get(right_idx)
            .copied()
            .unwrap_or(display_row);
        matches!(
            self.rows.get(i),
            Some(DiffRow::Added { .. } | DiffRow::Replaced { .. })
        )
    }

    /// Colour each side's code by its language (#2020), starting the pass if
    /// none has run for this text and theme and waiting up to `wait` (`None`:
    /// however long it takes) for it. A side takes its own path's language.
    /// A side whose path is only a label takes the other side's: the left of
    /// a Source Control diff is `foo.rs (HEAD)`, and a deleted file's right
    /// is `/dev/null`. A real file with no grammar stays plain, even beside
    /// one that has one.
    pub fn colour_syntax(&mut self, wait: Option<std::time::Duration>) {
        let (left_path, right_path) = (&self.left_path, &self.right_path);
        let left_is_label = !self.left_is_real_file;
        let right_is_label = right_path.as_os_str().is_empty()
            || right_path == Path::new("/dev/null")
            || (self.swapped && !matches!(self.source, DiffSource::TwoFiles));
        let langs = || {
            let left = crate::highlight::lang_for_path(left_path);
            let right = crate::highlight::lang_for_path(right_path);
            (
                if left_is_label { left.or(right) } else { left },
                if right_is_label {
                    right.or(left)
                } else {
                    right
                },
            )
        };
        self.syntax
            .ensure(&self.left_lines, &self.right_lines, langs, wait);
    }

    /// Narrowest column width that still leaves one text cell and keeps the
    /// renderer's side-by-side floor (its left half is gated at `>= 8`; the
    /// right column mirrors that floor).
    ///
    /// The two sides' text-width formulas differ: `left_text_w` subtracts
    /// `left_gutter + 3` from the left column width (the extra cell pads the
    /// seam), while `right_text_w` subtracts `right_gutter + 2` (the seam
    /// already separates the right column). So the left column needs
    /// `gutter + 4` cells for one text cell and the right column needs
    /// `gutter + 3`.
    fn split_min_width(&self, side_is_right: bool) -> u16 {
        let lines = if side_is_right {
            self.right_lines.len()
        } else {
            self.left_lines.len()
        };
        let gutter = (lines + 1).to_string().len() as u16 + 1;
        let text_cell_floor = if side_is_right {
            gutter + 3
        } else {
            gutter + 4
        };
        text_cell_floor.max(8)
    }

    /// Inclusive `(min, max)` range for the left column's width in a pane
    /// `width` cells wide: `min` keeps the left column above its minimum
    /// text cell, and `max` leaves the right column plus the one-cell seam
    /// its minimum. `None` when both minima cannot fit.
    fn split_bounds(&self, width: u16) -> Option<(u16, u16)> {
        let left_min = self.split_min_width(false);
        let right_min = self.split_min_width(true);
        let max = width.checked_sub(1)?.saturating_sub(right_min);
        (left_min <= max).then_some((left_min, max))
    }

    /// The number of body cells left of the centre seam for a pane `width`
    /// cells wide: `split_left` clamped to the current pane, or the
    /// historical floor-half split when the user has never dragged the seam
    /// (or the pane is too narrow to move it).
    pub fn split_half(&self, width: u16) -> u16 {
        match (self.split_left, self.split_bounds(width)) {
            (Some(left), Some((min, max))) => left.clamp(min, max),
            _ => width / 2,
        }
    }

    /// Whether the centre seam can be dragged at `width`: both columns can
    /// keep their minimum widths so the drag has somewhere to go.
    pub fn can_drag_split(&self, width: u16) -> bool {
        self.split_bounds(width).is_some()
    }

    /// Move the centre seam so the left column is `left` cells wide in a
    /// pane `width` cells wide, clamped to both columns' minimum widths.
    /// Sets `split_left`, replacing the default half split.
    pub fn set_split_left(&mut self, width: u16, left: u16) {
        let Some((min, max)) = self.split_bounds(width) else {
            return;
        };
        self.split_left = Some(left.clamp(min, max));
    }

    /// Take over the reader's view state from the version of this diff being
    /// replaced (#471): the whitespace mode, the viewport (clamped to the new
    /// row count), the horizontal pan, the centre-seam width, the cursor and
    /// hunk-navigation anchor (both only while the rows are unchanged) and
    /// the find needle. A rebuild must read as "the rows updated under me",
    /// never as "the tab reopened at the first hunk".
    pub fn carry_view_from(&mut self, old: &DiffData) {
        self.carry_view_with_budget(old, DIFF_DEADLINE);
    }

    fn carry_view_with_budget(&mut self, old: &DiffData, budget: std::time::Duration) {
        self.set_whitespace_with_budget(old.ws_mode, budget);
        self.scroll = old.scroll.min(self.display_rows().len().saturating_sub(1));
        self.scroll_x = old.scroll_x;
        self.split_left = old.split_left;
        // The cursor and the hunk-navigation anchor both name a row of the
        // old diff, and `action_row` reads them before falling back to the
        // viewport. Across rebuilt rows the same index names whatever now
        // sits there -- `hunk_range_at` would even walk forward from a row
        // that became Equal to the next change, so `S`/`U`/`R` could act on
        // a hunk the reader never chose. Keep the clamped cursor only when
        // the rows are the same rows; otherwise drop both and let the hunk
        // actions fall back to `scroll`, as after a manual scroll.
        let same_rows = self.rows == old.rows;
        let old_cursor = old.cursor.or_else(|| {
            old.selection
                .map(|s| DiffCursor::new(s.side, s.head_row, s.head_col))
        });
        self.cursor = if same_rows {
            old_cursor.and_then(|c| self.clamp_cursor(c))
        } else {
            None
        };
        self.selection = None;
        self.nav_anchor = old.nav_anchor.filter(|&row| {
            row < self.display_rows().len()
                && same_rows
                && self.display_rows() == old.display_rows()
        });
        // The needle and its options survive; the active match is recomputed
        // against the new rows rather than carried, since it names a row and
        // a span of the old ones. Done here, not only by the app, so a view
        // rebuilt in a background tab or split keeps its band; the app's own
        // `diff_find_apply` still runs for the active tab, which additionally
        // owes the find bar a count, an index and a scroll.
        let active = old
            .find
            .needle
            .as_deref()
            .and_then(|needle| self.find_matches(needle, old.find.opts).first().copied());
        self.find = DiffFindState {
            needle: old.find.needle.clone(),
            opts: old.find.opts,
            active,
        };
        self.left_is_git_head = old.left_is_git_head;
        self.left_is_real_file = old.left_is_real_file;
        self.swapped = old.swapped;
        self.working_compare = old.working_compare.clone();
        self.commit_infos = old.commit_infos.clone();
        self.left_title = old.left_title.clone();
        self.right_title = old.right_title.clone();
        // The lens survives, its MAP does not (#349): the map is keyed on
        // line indices the rebuilt rows have renumbered, so carrying it
        // would credit whatever now sits at those lines. The app reloads it
        // against the new right side; until it does, the lens is on with
        // nothing claimed, which reads as unrecorded rather than as wrong.
        self.group_by_seat = old.group_by_seat;
        // A side whose lines did not change keeps its colours while the
        // pass for the other side runs, rather than flashing plain.
        self.syntax.carry_from(
            &old.syntax,
            self.left_lines == old.left_lines,
            self.right_lines == old.right_lines,
        );
        // `source` is not carried here: the rebuild set it before stamping
        // the sides, since which sides are files depends on it.
    }

    /// `(mtime, len)` of a real file, or `None` when it cannot be stat'ed.
    fn stamp_of(path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    }

    /// Record the on-disk stamps of whichever sides are files: the right
    /// side for every source but a git command, the left side only when it
    /// is a real file. Called by the openers and after every rebuild so the
    /// next `sides_moved_on_disk` compares against what is on screen.
    pub fn stamp_sides(&mut self) {
        let right_is_file = !matches!(
            self.source,
            DiffSource::Static | DiffSource::GitCommand { .. }
        );
        if self.swapped && !matches!(self.source, DiffSource::TwoFiles) {
            // 交换后工作文件在左、合成标签在右：只给左文件打 stamp。
            self.left_stamp = right_is_file
                .then(|| Self::stamp_of(&self.left_path))
                .flatten();
            self.right_stamp = None;
            return;
        }
        self.right_stamp = right_is_file
            .then(|| Self::stamp_of(&self.right_path))
            .flatten();
        self.left_stamp = self
            .left_is_real_file
            .then(|| Self::stamp_of(&self.left_path))
            .flatten();
    }

    /// True when a file-backed side's stamp no longer matches the one taken
    /// at the last build: something rewrote it. A side that was never
    /// stamped but exists now counts as moved, so the first refresh after an
    /// opener that forgot to stamp self-corrects. A side whose file is gone
    /// does not count: there is nothing to rebuild from, and the reader
    /// keeps the last good view.
    pub fn sides_moved_on_disk(&self) -> bool {
        let right_is_file = !matches!(
            self.source,
            DiffSource::Static | DiffSource::GitCommand { .. }
        );
        let moved = |stamp: Option<(std::time::SystemTime, u64)>, path: &std::path::Path| {
            match Self::stamp_of(path) {
                Some(now) => stamp != Some(now),
                None => false,
            }
        };
        if self.swapped && !matches!(self.source, DiffSource::TwoFiles) {
            return right_is_file && moved(self.left_stamp, &self.left_path);
        }
        (right_is_file && moved(self.right_stamp, &self.right_path))
            || (self.left_is_real_file && moved(self.left_stamp, &self.left_path))
    }

    /// True when a rebuild produced exactly what the reader already has:
    /// the same line texts, rows, and BYTE facts on both sides. The byte
    /// facts matter because they feed things the lines do not show -- the
    /// "bytes differ, lines equal" banner, and the `\r` / `\ No newline at
    /// end of file` handling in the hunk patches stage and revert send to
    /// git. A rewrite that only adds a final newline changes no line text,
    /// and skipping it would leave a patch built from bytes no longer on
    /// disk. Used to skip a redraw-and-reset when nothing at all changed.
    pub fn same_content_as(&self, other: &DiffData) -> bool {
        self.left_lines == other.left_lines
            && self.right_lines == other.right_lines
            && self.rows == other.rows
            && self.unified == other.unified
            && self.left_crlf == other.left_crlf
            && self.right_crlf == other.right_crlf
            && self.left_no_final_nl == other.left_no_final_nl
            && self.right_no_final_nl == other.right_no_final_nl
            && self.bytes_differ_but_lines_equal == other.bytes_differ_but_lines_equal
    }

    /// Whether this view still shows `left` and `right` line for line, line
    /// endings and final newlines included. A hunk action reads both texts
    /// again before it writes the index, and rows drawn from older text
    /// would name other lines than the reader picked (#1090).
    pub fn shows(&self, left: &str, right: &str) -> bool {
        let side = |lines: &[String], crlf: &[bool], no_final_nl: bool, text: &str| {
            text.lines().eq(lines.iter().map(String::as_str))
                && text
                    .split('\n')
                    .take(lines.len())
                    .map(|l| l.ends_with('\r'))
                    .eq(crlf.iter().copied())
                && (!text.is_empty() && !text.ends_with('\n')) == no_final_nl
        };
        side(
            &self.left_lines,
            &self.left_crlf,
            self.left_no_final_nl,
            left,
        ) && side(
            &self.right_lines,
            &self.right_crlf,
            self.right_no_final_nl,
            right,
        )
    }

    fn match_source_key(&self, m: DiffMatch) -> Option<(DiffSide, usize, usize, usize)> {
        let row = self.display_rows().get(m.row)?;
        let line_idx = match (m.side, row) {
            (
                DiffSide::Left,
                DiffRow::Equal { left, .. }
                | DiffRow::Removed { left }
                | DiffRow::Replaced { left, .. },
            ) => *left,
            (
                DiffSide::Right,
                DiffRow::Equal { right, .. }
                | DiffRow::Added { right }
                | DiffRow::Replaced { right, .. },
            ) => *right,
            _ => return None,
        };
        Some((m.side, line_idx, m.col_chars, m.len_chars))
    }

    /// Zero-based index of `self.find.active` in `find_matches`, if present.
    pub fn active_find_index(&self) -> Option<usize> {
        let active = self.find.active?;
        let needle = self.find.needle.as_deref()?;
        self.find_matches(needle, self.find.opts)
            .iter()
            .position(|&m| m == active)
    }

    /// Switch whitespace mode, recomputing the display alignment (#1014).
    /// [`Self::rows`] is never touched, so staging stays byte-exact.
    pub fn set_whitespace_mode(&mut self, mode: DiffWhitespace) {
        self.set_whitespace_with_budget(mode, DIFF_DEADLINE);
    }

    fn set_whitespace_with_budget(&mut self, mode: DiffWhitespace, budget: std::time::Duration) {
        let prev_active_key = self.find.active.and_then(|m| self.match_source_key(m));
        self.ws_mode = mode;
        self.display_rows = Self::normalised_rows(
            &self.rows,
            &self.left_lines,
            &self.right_lines,
            mode,
            self.unified,
            self.right_path.as_os_str().is_empty(),
            budget,
        );
        let len = self.display_rows().len();
        self.right_to_raw.clear();
        if self.display_rows.is_some() {
            self.right_to_raw.extend(
                self.rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| row_has_right(row).then_some(i)),
            );
            debug_assert_eq!(self.right_to_raw.len(), self.right_lines.len());
        }
        self.scroll = self.scroll.min(len.saturating_sub(1));
        self.nav_anchor = None;
        self.selection = None;
        if let Some(needle) = self.find.needle.clone() {
            let hits = self.find_matches(&needle, self.find.opts);
            self.find.active = prev_active_key
                .and_then(|key| {
                    hits.iter()
                        .copied()
                        .find(|&h| self.match_source_key(h) == Some(key))
                })
                .or_else(|| hits.first().copied());
        }
    }

    /// Who typed each ADDED line of this diff, newest-seat-first counts
    /// (#349): the summary the group-by-seat lens puts in the header, and
    /// the answer to "which part of this change is the agent's". Only rows
    /// the diff calls added or replaced count, since an unchanged line's
    /// seat describes work this change did not do. Lines with no record
    /// are counted under `None`.
    pub fn added_lines_by_seat(&self) -> Vec<(Option<crate::provenance::Seat>, usize)> {
        // The REAL rows, like staging: the whitespace lens reclassifies a
        // changed line as Equal, and a line this change wrote should not
        // drop out of the tally because of how the view is currently read.
        let mut counts: std::collections::BTreeMap<Option<crate::provenance::Seat>, usize> =
            std::collections::BTreeMap::new();
        for row in &self.rows {
            let right = match row {
                DiffRow::Added { right } | DiffRow::Replaced { right, .. } => *right,
                // An unchanged or removed line's seat describes work this
                // change did not do; a removed line has no right side at all.
                DiffRow::Equal { .. } | DiffRow::Removed { .. } => continue,
            };
            *counts.entry(self.seats.seat(right).cloned()).or_default() += 1;
        }
        // Named seats first, in the enum's own order, and the unrecorded
        // bucket last: it is the one entry that is not a claim about anyone.
        let mut out: Vec<_> = counts.into_iter().collect();
        out.sort_by(|a, b| a.0.is_none().cmp(&b.0.is_none()).then(a.0.cmp(&b.0)));
        out
    }

    /// The group-by-seat lens's header text (#349): who wrote the lines
    /// this change adds, as `you 3 \u{2022} agent (pane 2) 1`, with anything
    /// unattributed named `unrecorded` rather than left out.
    pub fn seat_summary(&self) -> String {
        let tally = self.added_lines_by_seat();
        if tally.is_empty() {
            // A change that only removes lines has no authorship to report.
            // Named, like the unrecorded bucket, rather than left empty: the
            // header and the status line both read "by seat: <this>".
            return String::from("no added lines");
        }
        tally
            .into_iter()
            .map(|(seat, n)| match seat {
                Some(s) => format!("{} {n}", s.label()),
                // Named, not omitted: a change croft did not watch being
                // written must read as unrecorded rather than as nothing.
                None => format!("unrecorded {n}"),
            })
            .collect::<Vec<_>>()
            .join(" \u{2022} ")
    }

    /// Recompute the display row alignment under `mode` (#1014) so wrapping
    /// existing code in a new block (an added/removed line plus re-indented
    /// lines) collapses the re-indented lines to `Equal` instead of showing
    /// every shifted line as changed.
    ///
    /// - Two-sided file diffs run [`build_diff_rows_within`] over the
    ///   whitespace-normalised line keys, then reuse the resulting line-index
    ///   alignment against the original `left` / `right` lines.
    /// - Multi-file `git diff` text views (`right_path_empty`) realign each
    ///   contiguous non-`Equal` change run independently so `diff --git` and
    ///   `@@` headers stay pinned as boundaries.
    /// - Unified deletion views have no right side and keep `self.rows`.
    fn normalised_rows(
        rows: &[DiffRow],
        left: &[String],
        right: &[String],
        mode: DiffWhitespace,
        unified: bool,
        right_path_empty: bool,
        budget: std::time::Duration,
    ) -> Option<Vec<DiffRow>> {
        if mode == DiffWhitespace::Off || unified {
            return None;
        }
        if !right_path_empty {
            let left_keys: Vec<_> = left.iter().map(|l| mode.key(l)).collect();
            let right_keys: Vec<_> = right.iter().map(|r| mode.key(r)).collect();
            let (realigned, _) = build_diff_rows_within(&left_keys, &right_keys, budget);
            return Some(realigned);
        }
        // All hunks share one deadline. A large series of tiny patches
        // cannot buy another 500 ms for each change run.
        let started = std::time::Instant::now();
        let mut out = Vec::with_capacity(rows.len());
        let mut i = 0;
        while i < rows.len() {
            if matches!(rows[i], DiffRow::Equal { .. }) {
                out.push(rows[i]);
                i += 1;
                continue;
            }
            let mut ls = Vec::new();
            let mut rs = Vec::new();
            while i < rows.len() && !matches!(rows[i], DiffRow::Equal { .. }) {
                match rows[i] {
                    DiffRow::Removed { left: l } => ls.push(l),
                    DiffRow::Added { right: r } => rs.push(r),
                    DiffRow::Replaced { left: l, right: r } => {
                        ls.push(l);
                        rs.push(r);
                    }
                    DiffRow::Equal { .. } => unreachable!(),
                }
                i += 1;
            }
            let l_keys: Vec<_> = ls.iter().map(|&idx| mode.key(&left[idx])).collect();
            let r_keys: Vec<_> = rs.iter().map(|&idx| mode.key(&right[idx])).collect();
            let budget = budget.saturating_sub(started.elapsed());
            let (sub, _) = build_diff_rows_within(&l_keys, &r_keys, budget);
            for row in sub {
                out.push(match row {
                    DiffRow::Equal { left: l, right: r } => DiffRow::Equal {
                        left: ls[l],
                        right: rs[r],
                    },
                    DiffRow::Removed { left: l } => DiffRow::Removed { left: ls[l] },
                    DiffRow::Added { right: r } => DiffRow::Added { right: rs[r] },
                    DiffRow::Replaced { left: l, right: r } => DiffRow::Replaced {
                        left: ls[l],
                        right: rs[r],
                    },
                });
            }
        }
        Some(out)
    }

    /// Map a display row index (into [`Self::display_rows`]) back to the
    /// corresponding row index in [`Self::rows`] via the source line indices
    /// it displays (#1014).
    fn real_row_for_display(&self, display_row: usize) -> Option<usize> {
        let Some(disp) = self.display_rows.as_deref() else {
            return (!self.rows.is_empty()).then(|| display_row.min(self.rows.len() - 1));
        };
        if disp.is_empty() || self.rows.is_empty() {
            return None;
        }
        match disp[display_row.min(disp.len() - 1)] {
            DiffRow::Equal { right, .. }
            | DiffRow::Added { right }
            | DiffRow::Replaced { right, .. } => self.right_to_raw.get(right).copied(),
            DiffRow::Removed { left } => self.rows.iter().position(|r| {
                matches!(
                    *r,
                    DiffRow::Equal { left: ll, .. }
                        | DiffRow::Removed { left: ll }
                        | DiffRow::Replaced { left: ll, .. }
                        if ll == left
                )
            }),
        }
    }

    /// Source Control stages raw rows. Both sides of the selected display
    /// span must describe one contiguous span of those same lines. Decline
    /// a partial replacement if its other half moved outside the selection.
    pub fn raw_selection(&self, lo: usize, hi: usize) -> Result<Option<(usize, usize)>, String> {
        let Some(display) = &self.display_rows else {
            let end = hi.min(self.rows.len().saturating_sub(1));
            return Ok((lo..=end)
                .any(|i| {
                    self.rows
                        .get(i)
                        .is_some_and(|r| !matches!(r, DiffRow::Equal { .. }))
                })
                .then_some((lo, end)));
        };
        let Some(selected) = display.get(lo..=hi.min(display.len().saturating_sub(1))) else {
            return Ok(None);
        };
        // Each side is in increasing source order even when the columns
        // align differently. Count source lines through each endpoint.
        let counts = |rows: &[DiffRow]| {
            let left = rows
                .iter()
                .filter(|r| !matches!(r, DiffRow::Added { .. }))
                .count();
            let right = rows.iter().filter(|r| row_has_right(r)).count();
            (left, right)
        };
        let (l, r) = counts(&display[..lo]);
        let (nl, nr) = counts(selected);
        let ls = l..l + nl;
        let rs = r..r + nr;
        let mut gap = false;
        let mut first = None;
        let mut last = 0;
        for (i, row) in self.rows.iter().enumerate() {
            let picked = match *row {
                DiffRow::Added { right } => rs.contains(&right),
                DiffRow::Removed { left } => ls.contains(&left),
                DiffRow::Equal { left, right } | DiffRow::Replaced { left, right } => {
                    if ls.contains(&left) != rs.contains(&right) {
                        return Err(
                            "Turn off Ignore Whitespace to pick part of a realigned change".into(),
                        );
                    }
                    ls.contains(&left)
                }
            };
            if matches!(row, DiffRow::Equal { .. }) {
                continue;
            }
            if picked {
                if gap {
                    return Err("Turn off Ignore Whitespace to pick disjoint changes".into());
                }
                first.get_or_insert(i);
                last = i;
            } else if first.is_some() {
                gap = true;
            }
        }
        Ok(first.map(|start| (start, last)))
    }

    /// Inclusive row range of the contiguous change hunk containing
    /// `row` (a display row index, mapped back to [`Self::rows`] when
    /// ignore-whitespace realigned the view, #1014). A `row` sitting on
    /// context falls forward to the next hunk, the same forgiving anchor
    /// Next Change uses. `None` when no change hunk exists at or after `row`.
    pub fn hunk_range_at(&self, row: usize) -> Option<(usize, usize)> {
        let anchor = self.real_row_for_display(row)?;
        // Normalizing repeated lines can change which copy Myers matches.
        // If the displayed removal/addition maps to unchanged source,
        // falling forward would stage (or revert) an unrelated hunk.
        if self
            .display_rows()
            .get(row)
            .is_some_and(|r| !matches!(r, DiffRow::Equal { .. }))
            && matches!(self.rows[anchor], DiffRow::Equal { .. })
        {
            return None;
        }
        let is_change = |i: usize| !matches!(self.rows.get(i), Some(DiffRow::Equal { .. }) | None);
        let start = if is_change(anchor) {
            anchor
        } else {
            (anchor..self.rows.len()).find(|&i| is_change(i))?
        };
        let mut s = start;
        while s > 0 && is_change(s - 1) {
            s -= 1;
        }
        let mut e = start;
        while e + 1 < self.rows.len() && is_change(e + 1) {
            e += 1;
        }
        Some((s, e))
    }

    /// A minimal unified diff containing only the hunk at `range` plus up
    /// to three lines of surrounding context, in the exact shape
    /// `git apply` accepts on stdin (`--- a/rel`, `+++ b/rel`, one `@@`
    /// header). Because `git apply` verifies a hunk against its context
    /// (with offset search), the same patch stages (`--cached`), unstages
    /// (`--cached -R`) or reverts (`-R`) that one hunk.
    pub fn hunk_patch(&self, rel_path: &str, range: (usize, usize)) -> String {
        crate::diff::hunk_patch(
            &self.rows,
            &self.left_lines,
            &self.right_lines,
            &self.left_crlf,
            self.left_no_final_nl,
            &self.right_crlf,
            self.right_no_final_nl,
            rel_path,
            range,
        )
    }
}

fn row_has_right(row: &DiffRow) -> bool {
    matches!(
        row,
        DiffRow::Equal { .. } | DiffRow::Added { .. } | DiffRow::Replaced { .. }
    )
}

/// New-file start line from a `@@ -a,b +c,d @@` header, i.e. the `c`.
fn parse_hunk_new_start(text: &str) -> Option<usize> {
    let plus = text.find('+')?;
    let after = &text[plus + 1..];
    let end = after
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after.len());
    after[..end].parse().ok()
}

/// The new-side path from a `diff --git a/<old> b/<new>` header line.
///
/// git quotes a path holding non-ASCII or special bytes (`"b/\303\244.txt"`
/// under the default `core.quotepath`), and an unquoted path may itself
/// contain ` b/`, so the first ` b/` is only the answer when nothing better
/// is known: the common unrenamed case, `a/P b/P`, is split at its middle.
fn parse_diff_git_new_path(text: &str) -> Option<String> {
    let rest = text.strip_prefix("diff --git ")?;
    if rest.ends_with('"') {
        // The new side is the last quoted token; its opening quote is the
        // last `"` not escaped and not the final one.
        let bytes = rest.as_bytes();
        let open = (0..rest.len() - 1).rev().find(|&i| {
            bytes[i] == b'"'
                && bytes[..i].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0
                && (i == 0 || bytes[i - 1] == b' ')
        })?;
        let path = crate::git::unquote_porcelain_path(&rest[open..]);
        return path.strip_prefix("b/").map(str::to_string);
    }
    if let Some(p) = rest.strip_prefix("a/")
        && p.len() >= 3
        && (p.len() - 3) % 2 == 0
    {
        let n = (p.len() - 3) / 2;
        // `get` rather than indexing: either end of the window can fall
        // inside a multi-byte character of a renamed path (#1166).
        if p.get(n..n + 3) == Some(" b/") && p[..n] == p[n + 3..] {
            return Some(p[n + 3..].to_string());
        }
    }
    let idx = rest.find(" b/")?;
    Some(rest[idx + 3..].to_string())
}

#[cfg(test)]
mod seat_group_tests {
    use super::*;
    use crate::provenance::Seat;

    fn head_diff(left: &[&str], right: &[&str]) -> DiffData {
        let mut d = DiffData::build(
            PathBuf::from("f.txt (HEAD)"),
            PathBuf::from("f.txt"),
            left.iter().map(|s| (*s).to_string()).collect(),
            right.iter().map(|s| (*s).to_string()).collect(),
        );
        d.left_is_git_head = true;
        d
    }

    /// The seat lens paints bars on seated added lines only (ignoring unchanged
    /// and unrecorded lines), and agrees with the tally under `DiffWhitespace::All` (#349).
    #[test]
    fn seat_lens_paints_bars_on_added_lines_and_agrees_with_whitespace_lens() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use ratatui::widgets::Widget as _;

        let bar_count = |e: &mut crate::widgets::editor::Editor, height: u16| {
            let area = Rect {
                x: 0,
                y: 0,
                width: 80,
                height,
            };
            let mut buf = Buffer::empty(area);
            e.render(area, &mut buf);
            (0..area.height)
                .flat_map(|y| (0..area.width).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[(x, y)].symbol() == "\u{258e}")
                .count()
        };

        let mut e = crate::widgets::editor::Editor::new();
        let mut d = head_diff(&["kept"], &["kept", "mine", "nobody's"]);
        // Line 0 is unchanged AND has a seat: must never wear a bar.
        d.seats.record(0..1, Seat::Navigator);
        d.seats.record(1..2, Seat::Me);
        e.diff = Some(d);
        assert_eq!(bar_count(&mut e, 10), 0, "off, the lens paints nothing");
        e.diff.as_mut().unwrap().group_by_seat = true;
        assert_eq!(
            bar_count(&mut e, 10),
            1,
            "exactly the one added line with a seat wears a bar"
        );

        // Under the whitespace lens, a re-indented line still counts and wears its bar.
        let mut ws = head_diff(&["  x"], &["    x"]);
        ws.seats.record(0..1, Seat::Me);
        ws.set_whitespace_mode(DiffWhitespace::All);
        ws.group_by_seat = true;
        assert_eq!(
            ws.added_lines_by_seat(),
            vec![(Some(Seat::Me), 1)],
            "staging: the tally counts the re-indented line"
        );
        e.diff = Some(ws);
        assert_eq!(
            bar_count(&mut e, 6),
            1,
            "and the renderer paints a bar for it"
        );
    }

    /// Seat tallies and summaries credit added and replaced lines per seat,
    /// isolate unrecorded lines in their own bucket, and label deletion-only diffs (#349).
    #[test]
    fn seat_tally_and_summary_cover_mixed_unrecorded_replaced_and_deletion_only() {
        let mut mixed = head_diff(&["one"], &["one", "mine", "theirs", "nobody's"]);
        // Line 0 is unchanged: its seat describes work this change did not do.
        mixed.seats.record(0..1, Seat::Navigator);
        mixed.seats.record(1..2, Seat::Me);
        mixed
            .seats
            .record(2..3, Seat::Agent(String::from("pane 2")));
        assert_eq!(
            mixed.added_lines_by_seat(),
            vec![
                (Some(Seat::Me), 1),
                (Some(Seat::Agent(String::from("pane 2"))), 1),
                (None, 1),
            ]
        );
        assert_eq!(
            mixed.seat_summary(),
            "you 1 \u{2022} agent (pane 2) 1 \u{2022} unrecorded 1"
        );

        let unrecorded = head_diff(&["one"], &["one", "two", "three"]);
        assert_eq!(unrecorded.added_lines_by_seat(), vec![(None, 2)]);
        assert_eq!(
            head_diff(&["one"], &["one", "two"]).seat_summary(),
            "unrecorded 1"
        );

        let mut replaced = head_diff(&["one", "two"], &["one", "rewritten"]);
        replaced.seats.record(1..2, Seat::Me);
        assert_eq!(replaced.added_lines_by_seat(), vec![(Some(Seat::Me), 1)]);

        let deleted_only = head_diff(&["one", "two"], &["one"]);
        assert_eq!(deleted_only.seat_summary(), "no added lines");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- A huge change is diffed within a deadline (#1152) ----

    /// The issue's lockfile, `packages` entries long, before and after an
    /// `npm install` that rewrote every version and integrity line.
    fn lockfile_bump(packages: usize) -> (Vec<String>, Vec<String>) {
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for i in 0..packages {
            let hash = format!("{:040x}", i * 7919);
            let rev: String = hash.chars().rev().collect();
            for (side, version, hash) in [(&mut before, 0, &hash), (&mut after, 1, &rev)] {
                side.push(format!("    \"node_modules/pkg-{i}\": {{"));
                side.push(format!("      \"version\": \"1.{}.{version}\",", i % 7));
                side.push(format!("      \"integrity\": \"sha512-{hash}\""));
                side.push(String::from("    },"));
            }
        }
        (before, after)
    }

    /// Both texts as the rows walk them: every line of each side exactly
    /// once and in order, and an Equal row only pairs identical lines.
    fn assert_rows_rebuild(rows: &[DiffRow], left: &[String], right: &[String]) {
        let (mut l, mut r) = (0, 0);
        for row in rows {
            let (lo, ro) = match *row {
                DiffRow::Equal { left: a, right: b } => {
                    assert_eq!(left[a], right[b]);
                    (Some(a), Some(b))
                }
                DiffRow::Replaced { left: a, right: b } => (Some(a), Some(b)),
                DiffRow::Removed { left: a } => (Some(a), None),
                DiffRow::Added { right: b } => (None, Some(b)),
            };
            if let Some(a) = lo {
                assert_eq!(a, l, "left lines skipped or repeated");
                l += 1;
            }
            if let Some(b) = ro {
                assert_eq!(b, r, "right lines skipped or repeated");
                r += 1;
            }
        }
        assert_eq!((l, r), (left.len(), right.len()));
    }

    #[test]
    fn a_lockfile_sized_change_is_diffed_within_the_deadline() {
        let (before, after) = lockfile_bump(50_000);
        let started = std::time::Instant::now();
        let data = DiffData::build(
            PathBuf::from("package-lock.json (HEAD)"),
            PathBuf::from("package-lock.json"),
            before.clone(),
            after.clone(),
        );
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_secs(5),
            "200k lines, 100k changed: the diff took {took:?}"
        );
        assert!(data.coarse, "the header must say the diff stopped early");
        assert_rows_rebuild(&data.rows, &before, &after);
    }

    /// Small edits get an exact diff, while an exhausted budget falls back to a
    /// coarser diff that still reconstructs both sides losslessly (#1152).
    #[test]
    fn diff_budget_yields_exact_for_small_and_coarse_when_expired() {
        let (before, mut after) = lockfile_bump(500);
        after.clone_from(&before);
        after[1001] = String::from("      \"version\": \"9.9.9\",");
        let data = DiffData::build(
            PathBuf::from("a (HEAD)"),
            PathBuf::from("a"),
            before.clone(),
            after.clone(),
        );
        assert!(!data.coarse);
        let changed: Vec<_> = data
            .rows
            .iter()
            .filter(|r| !matches!(r, DiffRow::Equal { .. }))
            .collect();
        assert_eq!(
            changed,
            vec![&DiffRow::Replaced {
                left: 1001,
                right: 1001
            }]
        );
        assert_rows_rebuild(&data.rows, &before, &after);

        let (before, after) = lockfile_bump(2_000);
        let (rows, coarse) = build_diff_rows_within(&before, &after, std::time::Duration::ZERO);
        assert!(coarse);
        assert_rows_rebuild(&rows, &before, &after);
        let (exact, coarse) =
            build_diff_rows_within(&before, &after, std::time::Duration::from_secs(60));
        assert!(!coarse);
        assert_rows_rebuild(&exact, &before, &after);
        let equal = |rs: &[DiffRow]| {
            rs.iter()
                .filter(|r| matches!(r, DiffRow::Equal { .. }))
                .count()
        };
        assert!(equal(&exact) >= 4_000, "names and braces are unchanged");
        assert!(equal(&rows) <= equal(&exact));
    }

    fn lines(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    /// Horizontal and vertical scroll helpers clamp at zero and bounds, and
    /// `scroll_to_row` keeps two rows of context above the target.
    #[test]
    fn scroll_helpers_clamp_horizontally_vertically_and_with_context() {
        let mut d = DiffData::build(
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            lines(&["short", "medium length", "much-much-much-much-much-longer"]),
            lines(&["short", "medium length", "much-much-much-much-much-longer"]),
        );
        assert_eq!(d.scroll_x, 0);
        d.scroll_left_by(5);
        assert_eq!(d.scroll_x, 0, "saturating sub at 0");
        d.scroll_right_by(10);
        assert_eq!(d.scroll_x, 10);
        let longest = d.longest_line_chars();
        d.scroll_right_by(99_999);
        assert_eq!(d.scroll_x, longest, "right scroll clamps at longest line");
        d.scroll_left_by(longest);
        assert_eq!(d.scroll_x, 0);

        let mut d = DiffData::build(
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            lines(&["1", "2", "3", "4", "5"]),
            lines(&["1", "2", "X", "4", "5"]),
        );
        assert_eq!(d.scroll, 0);
        d.scroll_up_by(3);
        assert_eq!(d.scroll, 0);
        d.scroll_down_by(2);
        assert_eq!(d.scroll, 2);
        d.scroll_down_by(99);
        assert_eq!(d.scroll, d.rows.len(), "clamp at total rows");
        d.scroll_home();
        assert_eq!(d.scroll, 0);
        d.scroll_end();
        assert_eq!(d.scroll, d.rows.len());

        d.scroll_to_row(2);
        assert_eq!(d.scroll, 0, "row 2 with 2-row context lands scroll at 0");
        d.scroll_to_row(7);
        assert_eq!(d.scroll, 5);
    }

    /// Hunk-to-hunk jumps centre the landed change in the height of the last
    /// laid-out body, clamping at the document ends; before a body has been
    /// laid out the historical two-row context is kept, and the first-frame
    /// centre waits for the body height.
    #[test]
    fn hunk_jumps_centre_in_the_laid_out_viewport() {
        let left: Vec<String> = (0..60).map(|i| format!("line {i:02}")).collect();
        let mut right = left.clone();
        right[20] = "HUNK 20".into();
        right[40] = "HUNK 40".into();
        let mut d = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            left.clone(),
            right.clone(),
        );
        assert_eq!(d.viewport_rows, 0);
        // No body height yet: keep the two-row pre-position.
        d.scroll_to_row_centered(40);
        assert_eq!(d.scroll, 38);

        d.viewport_rows = 20;
        d.scroll_to_row_centered(40);
        assert_eq!(
            d.scroll,
            40 - 9,
            "a 20-row body puts the target on its middle row"
        );
        d.scroll_to_row_centered(3);
        assert_eq!(d.scroll, 0, "the top end clamps at zero");
        d.scroll_to_row_centered(59);
        assert_eq!(d.scroll, 60 - 20, "the bottom end clamps to max_scroll");

        // A jump with no caret anchors on the middle of the viewport and
        // centres the next hunk; the next jumps anchor on the landed row.
        let mut jump = DiffData::build(PathBuf::new(), PathBuf::new(), left, right);
        jump.viewport_rows = 20;
        jump.jump_next_change();
        assert_eq!(jump.action_row(), 20);
        assert_eq!(jump.scroll, 20 - 9, "first jump centres the first hunk");
        jump.jump_next_change();
        assert_eq!(jump.action_row(), 40);
        assert_eq!(jump.scroll, 40 - 9, "second jump centres the second hunk");
        jump.jump_prev_change();
        assert_eq!(jump.action_row(), 20);
        assert_eq!(jump.scroll, 20 - 9, "previous jump centres the first hunk");

        // A specific hunk row (overview-ruler click) jumps straight there
        // and centres it like the wrapped jumps; rows outside the diff are
        // ignored.
        jump.jump_to_change_row(40);
        assert_eq!(jump.action_row(), 40);
        assert_eq!(jump.scroll, 40 - 9, "direct hunk jump centres row 40");
        jump.jump_to_change_row(usize::MAX);
        assert_eq!(jump.action_row(), 40, "out-of-range hunk jumps are no-ops");
        assert_eq!(jump.scroll, 40 - 9);

        // The first-frame centre waits for the laid-out body height.
        let mut first = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            jump.left_lines.clone(),
            jump.right_lines.clone(),
        );
        first.center_on_row_at_render(40);
        assert_eq!(first.scroll, 38, "pre-position before layout");
        assert_eq!(
            first.nav_anchor,
            Some(40),
            "the parked first hunk is the jump anchor"
        );
        first.viewport_rows = 20;
        first.apply_pending_center();
        assert_eq!(first.scroll, 40 - 9, "first layout centres the row");
        first.apply_pending_center();
        assert_eq!(first.scroll, 40 - 9, "applying again is a no-op");
    }

    /// `jump_target` resolves single-file right lines, multi-file git-text
    /// headers/hunks, removed rows with a real left file, and removed rows with
    /// a synthetic HEAD label falling back to the working right file.
    #[test]
    fn jump_target_resolves_paths_and_lines_across_diff_kinds() {
        let root = Path::new("/repo");

        let single = DiffData::build(
            PathBuf::from("/tmp/a.txt"),
            PathBuf::from("/tmp/b.txt"),
            lines(&["x", "y"]),
            lines(&["x", "Y"]),
        );
        let j = single.jump_target(1, root).unwrap();
        assert_eq!((j.path, j.line), (PathBuf::from("/tmp/b.txt"), 2));

        let raw = concat!(
            "diff --git a/src/foo.rs b/src/foo.rs\n",
            "index 1111111..2222222 100644\n",
            "--- a/src/foo.rs\n",
            "+++ b/src/foo.rs\n",
            "@@ -10,3 +10,4 @@ fn x() {\n",
            " keep1\n",
            "-old\n",
            "+new1\n",
            "+new2\n",
            " keep2\n",
        );
        let git_diff = DiffData::build_side_by_side_from_git_text(PathBuf::from("git diff"), raw);
        // Rows: 0 diff-header, 1 @@-header, 2 keep1(10), 3 old->new1(11), 4 +new2(12), 5 keep2(13).
        let added = git_diff.jump_target(4, root).unwrap();
        assert_eq!(
            (added.path, added.line),
            (PathBuf::from("/repo/src/foo.rs"), 12)
        );
        assert_eq!(git_diff.jump_target(2, root).unwrap().line, 10);
        assert_eq!(git_diff.jump_target(3, root).unwrap().line, 11);

        let mut real_left = DiffData::build(
            PathBuf::from("/tmp/a.txt"),
            PathBuf::from("/tmp/b.txt"),
            lines(&["keep", "gone"]),
            lines(&["keep"]),
        );
        real_left.left_is_real_file = true;
        let j = real_left.jump_target(1, root).unwrap();
        assert_eq!((j.path, j.line), (PathBuf::from("/tmp/a.txt"), 2));

        let head_label = DiffData::build(
            PathBuf::from("foo.txt (HEAD)"),
            PathBuf::from("/tmp/foo.txt"),
            lines(&["keep", "gone"]),
            lines(&["keep"]),
        );
        assert_eq!(
            head_label.jump_target(1, root).unwrap().path,
            PathBuf::from("/tmp/foo.txt"),
            "synthetic HEAD label resolves removed rows to the working right file"
        );
    }

    /// `first_change_row`, `hunk_starts`, `hunk_range_at`, and `action_row`
    /// locate contiguous change blocks and let hunk jumps override stale clicks.
    #[test]
    fn hunk_discovery_and_action_row_navigation() {
        let identical = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b"]),
            lines(&["a", "b"]),
        );
        assert_eq!(identical.first_change_row(), None);

        let d = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e", "f"]),
            lines(&["a", "B", "c", "d", "E", "F"]),
        );
        assert_eq!(d.first_change_row(), Some(1));
        assert_eq!(d.hunk_starts(), vec![1, 4]);
        assert_eq!(d.hunk_range_at(1), Some((1, 1)));
        assert_eq!(d.hunk_range_at(4), Some((4, 5)));
        assert_eq!(d.hunk_range_at(5), Some((4, 5)));
        // Context rows fall forward to the next hunk.
        assert_eq!(d.hunk_range_at(2), Some((4, 5)));
        assert_eq!(d.hunk_range_at(0), Some((1, 1)));

        // The footer's hunk position follows the same row rules: a change
        // row maps to its own hunk, an equal row to the next hunk, and a
        // row past the last hunk keeps the last one. No changes is (0, 0).
        assert_eq!(identical.hunk_position_at(0), (0, 0));
        assert_eq!(d.hunk_position_at(0), (1, 2));
        assert_eq!(d.hunk_position_at(1), (1, 2));
        assert_eq!(d.hunk_position_at(2), (2, 2));
        assert_eq!(d.hunk_position_at(4), (2, 2));
        assert_eq!(d.hunk_position_at(5), (2, 2));
        assert_eq!(d.hunk_position_at(99), (2, 2));

        // Trailing equal rows after the last hunk keep its index instead of
        // falling off to 0.
        let trailing = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d"]),
            lines(&["a", "B", "c", "d"]),
        );
        assert_eq!(trailing.hunk_starts(), vec![1]);
        assert_eq!(trailing.hunk_position_at(0), (1, 1));
        assert_eq!(trailing.hunk_position_at(1), (1, 1));
        assert_eq!(trailing.hunk_position_at(3), (1, 1));

        // Skipping multiple leading equals.
        let leading = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d"]),
            lines(&["a", "b", "X", "d"]),
        );
        assert_eq!(leading.first_change_row(), Some(2));

        // Clicking hunk 1 then jumping to hunk 2 moves `action_row` to hunk 2.
        let left: Vec<String> = (1..=20).map(|i| format!("line{i}")).collect();
        let mut right = left.clone();
        right[1] = "LINE2".into();
        right[17] = "LINE18".into();
        let mut jump = DiffData::build(PathBuf::new(), PathBuf::new(), left, right);
        jump.start_selection(DiffSide::Right, 1, 0);
        assert_eq!(jump.action_row(), 1);
        jump.jump_next_change();
        assert_eq!(
            jump.action_row(),
            17,
            "the jump target must win over the stale click"
        );
    }

    /// Next/previous change-row helpers advance across hunks, wrap at ends when
    /// requested, and return `None` when the diff has no changes.
    #[test]
    fn next_and_prev_change_row_navigation_and_wrapping() {
        let d = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e"]),
            lines(&["a", "B", "c", "d", "E"]),
        );
        assert_eq!(d.next_change_row(0), Some(1));
        assert_eq!(d.next_change_row(1), Some(4));
        assert_eq!(d.next_change_row(4), None);

        assert_eq!(d.prev_change_row(4), Some(1));
        assert_eq!(d.prev_change_row(1), None);
        assert_eq!(d.prev_change_row(0), None);

        assert_eq!(d.next_change_row_wrap(0), Some(1));
        assert_eq!(d.next_change_row_wrap(1), Some(4));
        assert_eq!(d.next_change_row_wrap(4), Some(1));
        assert_eq!(d.next_change_row_wrap(999), Some(1));

        assert_eq!(d.prev_change_row_wrap(4), Some(1));
        assert_eq!(d.prev_change_row_wrap(1), Some(4));
        assert_eq!(d.prev_change_row_wrap(0), Some(4));

        // Multi-line hunks: previous from inside a hunk skips that hunk
        // instead of landing on its own first row; next still advances past
        // it from anywhere inside.
        let multi = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e", "f"]),
            lines(&["a", "B", "C", "d", "e", "F"]),
        );
        assert_eq!(multi.prev_change_row_wrap(1), Some(5));
        assert_eq!(
            multi.prev_change_row_wrap(2),
            Some(5),
            "inside hunk 0, previous wraps to the last hunk"
        );
        assert_eq!(
            multi.prev_change_row_wrap(3),
            Some(1),
            "past hunk 0, previous lands on its start"
        );
        assert_eq!(multi.next_change_row_wrap(1), Some(5));
        assert_eq!(
            multi.next_change_row_wrap(2),
            Some(5),
            "inside hunk 0, next advances to the next hunk"
        );

        let same = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c"]),
            lines(&["a", "b", "c"]),
        );
        assert_eq!(same.next_change_row_wrap(0), None);
        assert_eq!(same.prev_change_row_wrap(0), None);
    }

    #[test]
    fn jump_within_stops_at_file_ends_instead_of_wrapping() {
        // 尚未定位（无 caret、无 nav_anchor）且视口中线落在首个 hunk 之前：
        // 向上仍按旧行为落到最后一个 hunk，不视为已到文件边界。
        let mut fresh = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e"]),
            lines(&["a", "B", "c", "d", "E"]),
        );
        fresh.viewport_rows = 1;
        assert!(fresh.jump_prev_change_within());
        assert_eq!(fresh.hunk_position_at(fresh.action_row()), (2, 2));

        let mut d = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e"]),
            lines(&["a", "B", "c", "d", "E"]),
        );
        let first = d.first_change_row().expect("first hunk");
        d.jump_to_change_row(first);
        assert_eq!(d.hunk_position_at(d.action_row()), (1, 2));
        assert!(d.jump_next_change_within());
        assert_eq!(d.hunk_position_at(d.action_row()), (2, 2));
        assert!(
            !d.jump_next_change_within(),
            "已到最后一个 hunk 时应返回 false 而不是回绕"
        );
        assert_eq!(d.hunk_position_at(d.action_row()), (2, 2));
        assert!(d.jump_prev_change_within());
        assert_eq!(d.hunk_position_at(d.action_row()), (1, 2));
        assert!(
            !d.jump_prev_change_within(),
            "已到第一个 hunk 时应返回 false 而不是回绕"
        );
        assert_eq!(d.hunk_position_at(d.action_row()), (1, 2));
    }

    #[test]
    fn jump_within_prev_skips_hunk_interior_like_the_wrap_helper() {
        let mut d = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c", "d", "e", "f"]),
            lines(&["a", "B", "C", "d", "e", "F"]),
        );
        // 位于第一个多行 hunk 内部：往前没有其他 hunk，不回绕。
        d.jump_to_change_row(2);
        assert_eq!(d.action_row(), 2);
        assert!(!d.jump_prev_change_within());
        assert_eq!(d.action_row(), 2);
        // 从第一个 hunk 内部 next 仍前进到第二个 hunk。
        assert!(d.jump_next_change_within());
        assert_eq!(d.hunk_position_at(d.action_row()), (2, 2));
        // 从第二个 hunk 起点 prev 回到第一个 hunk 起点，再往前不动。
        assert!(d.jump_prev_change_within());
        assert_eq!(d.hunk_position_at(d.action_row()), (1, 2));
        assert!(!d.jump_prev_change_within());
        assert_eq!(d.hunk_position_at(d.action_row()), (1, 2));
    }

    fn git_apply(root: &Path, patch: &str, args: &[&str]) -> Result<(), String> {
        use std::io::Write;
        let mut child = crate::test_git::test_git_command()
            .args(["-C", root.to_str().unwrap(), "apply"])
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(patch.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }

    /// Stage a croft-built hunk patch with real `git apply` — the only
    /// oracle that matters for the patch shape.
    fn git_apply_check(root: &Path, patch: &str) -> Result<(), String> {
        git_apply(root, patch, &["--cached", "--check"])
    }

    fn git_repo_with(root: &Path, content: &str) {
        let run = |args: &[&str]| {
            let ok = crate::test_git::test_git_command()
                .args(["-C", root.to_str().unwrap()])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?} failed");
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        std::fs::write(root.join("f.txt"), content).unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "init"]);
    }

    fn head_diff(root: &Path, head: &str, work: &str) -> DiffData {
        DiffData::build_with_byte_check(
            PathBuf::new(),
            root.join("f.txt"),
            head.lines().map(str::to_string).collect(),
            work.lines().map(str::to_string).collect(),
            Some(head),
            Some(work),
        )
    }

    fn staged_text(root: &Path) -> String {
        let out = crate::test_git::test_git_command()
            .args(["-C", root.to_str().unwrap(), "show", ":f.txt"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    /// `Leading` collapses reindentation while keeping real edits and trailing/
    /// internal whitespace changes; `All` collapses all whitespace; `Off`
    /// restores the real diff without ever mutating `d.rows` (#258).
    #[test]
    fn whitespace_modes_filter_display_rows_without_mutating_real_rows() {
        let changed = |rows: &[DiffRow]| {
            rows.iter()
                .filter(|r| !matches!(r, DiffRow::Equal { .. }))
                .count()
        };

        let head: Vec<String> = (0..20)
            .map(|i| {
                if i == 7 {
                    "let x = 1;".into()
                } else {
                    format!("line{i};")
                }
            })
            .collect();
        let work: Vec<String> = head
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if i == 7 {
                    "    let x = 2;".to_string()
                } else {
                    format!("    {l}")
                }
            })
            .collect();
        let mut d = DiffData::build(PathBuf::from("HEAD"), PathBuf::from("f.rs"), head, work);
        assert_eq!(changed(&d.rows), 20, "every line differs byte-wise");
        d.set_whitespace_mode(DiffWhitespace::Leading);
        assert_eq!(changed(d.display_rows()), 1, "only the real edit survives");
        assert_eq!(changed(&d.rows), 20, "real rows stay untouched for staging");

        let mut d = DiffData::build(
            PathBuf::from("HEAD"),
            PathBuf::from("f.rs"),
            lines(&["let a = 1;", "let b  =  2;"]),
            lines(&["let a = 1;   ", "let b = 2;"]),
        );
        d.set_whitespace_mode(DiffWhitespace::Leading);
        assert_eq!(changed(d.display_rows()), 2);
        d.set_whitespace_mode(DiffWhitespace::All);
        assert_eq!(changed(d.display_rows()), 0);
        d.set_whitespace_mode(DiffWhitespace::Off);
        assert_eq!(changed(d.display_rows()), 2);
    }

    /// The hard requirement from #258: what reaches the index must not depend
    /// on the view. A hunk that is part whitespace-only and part real edit
    /// must stage byte-identically with the toggle on or off, and git must
    /// accept the patch.
    #[test]
    fn staging_is_byte_identical_with_ignore_whitespace_on_or_off() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let head = "fn main() {\nlet a = 1;\nlet b = 2;\nlet c = 3;\n}\n";
        // Body reindented (whitespace-only) AND `b` genuinely changed.
        let work = "fn main() {\n    let a = 1;\n    let b = 22;\n    let c = 3;\n}\n";
        git_repo_with(&root, head);
        std::fs::write(root.join("f.txt"), work).unwrap();

        let mut d = head_diff(&root, head, work);
        let range = d.hunk_range_at(0).expect("a change hunk exists");
        let patch_off = d.hunk_patch("f.txt", range);

        d.set_whitespace_mode(DiffWhitespace::All);
        let range_on = d.hunk_range_at(0).expect("the REAL hunk is still there");
        let patch_on = d.hunk_patch("f.txt", range_on);

        assert_eq!(
            patch_off, patch_on,
            "the staged patch must not depend on the view's whitespace mode"
        );
        if let Err(e) = git_apply_check(&root, &patch_on) {
            panic!("git apply rejected the patch:\n{patch_on}\n{e}");
        }
    }

    /// #1014: wrapping existing code in a new block (`class Prices:` + indenting
    /// every line below) shifts line indices by 1; under `Leading` and `All`,
    /// ignore-whitespace must realign over normalised keys so only the inserted
    /// wrapper line shows as changed while `self.rows` and hunk staging remain
    /// byte-exact.
    #[test]
    fn ignore_whitespace_realigns_code_wrapped_in_a_new_block() {
        let head = vec![
            "def v1(): return 1".to_string(),
            "def v2(): return 2".to_string(),
            "def v3(): return 3".to_string(),
            "def v4(): return 4".to_string(),
            "def v5(): return 5".to_string(),
        ];
        let mut work = vec!["class Prices:".to_string()];
        work.extend(head.iter().map(|l| format!("    {l}")));

        let mut d = DiffData::build(
            PathBuf::from("HEAD"),
            PathBuf::from("pricing.py"),
            head,
            work,
        );
        fn changed(rows: &[DiffRow]) -> Vec<&DiffRow> {
            rows.iter()
                .filter(|r| !matches!(r, DiffRow::Equal { .. }))
                .collect()
        }
        assert!(
            changed(&d.rows).len() >= 6,
            "raw diff marks wrapper plus every shifted/indented line"
        );

        for mode in [DiffWhitespace::Leading, DiffWhitespace::All] {
            d.set_whitespace_mode(mode);
            let vis = changed(d.display_rows());
            assert_eq!(
                vis,
                vec![&DiffRow::Added { right: 0 }],
                "{mode:?}: only `class Prices:` must show as changed, got {:?}",
                d.display_rows()
            );
            assert_eq!(d.display_rows().len(), 6);
            assert_eq!(d.total_rows(), 6);
            // Jumping from a re-aligned display row opens the right-side line shown there.
            let jump = d
                .jump_target(2, Path::new("/tmp"))
                .expect("jump target on re-aligned row");
            assert_eq!(
                jump.line, 3,
                "display row 2 shows right line index 2 (1-based 3)"
            );
            // Staging still reads the real diff hunk byte-for-byte.
            let range = d.hunk_range_at(0).expect("real hunk exists");
            assert_eq!(range, (0, d.rows.len() - 1));
        }

        // Turning it back off restores the raw diff and row count.
        d.set_whitespace_mode(DiffWhitespace::Off);
        assert_eq!(d.display_rows(), d.rows.as_slice());
    }

    #[test]
    fn ignore_whitespace_all_finds_real_changes_and_keeps_hunk_anchors_safe() {
        let mut d = DiffData::build(
            "HEAD".into(),
            "f.py".into(),
            lines(&["x+y", "keep", "before"]),
            lines(&["wrap", "  x + y", "keep", "after"]),
        );
        d.set_whitespace_mode(DiffWhitespace::All);
        assert_eq!(d.hunk_starts(), [0, 3]);
        assert_eq!(d.find_matches("x + y", SearchOpts::default())[0].row, 1);
        d.start_selection(DiffSide::Right, 1, 2);
        d.extend_selection_to(1, 7);
        assert_eq!(d.selection_text().as_deref(), Some("x + y"));
        assert_eq!(d.raw_selection(0, 1).unwrap(), Some((0, 1)));
        d.set_whitespace_mode(DiffWhitespace::Off);
        assert!(d.selection.is_none());

        let mut repeated = DiffData::build(
            "HEAD".into(),
            "f.py".into(),
            lines(&["a", "keep", "before"]),
            lines(&[" a", "a", "keep", "after"]),
        );
        repeated.set_whitespace_mode(DiffWhitespace::Leading);
        assert!(matches!(
            repeated.display_rows()[1],
            DiffRow::Added { right: 1 }
        ));
        assert!(repeated.hunk_range_at(1).is_none());
    }

    /// #1014: multi-file `git diff` text views realign wrapped blocks inside each
    /// hunk without crossing `diff --git` / `@@` headers.
    #[test]
    fn ignore_whitespace_realigns_wrapped_block_in_git_diff_text_view() {
        let raw = "\
diff --git a/a.py b/a.py
--- a/a.py
+++ b/a.py
@@ -1,2 +1,3 @@
-def f():
-    return 1
+if True:
+    def f():
+        return 1
";
        let mut d = DiffData::build_side_by_side_from_git_text(PathBuf::from("git diff"), raw);
        d.set_whitespace_mode(DiffWhitespace::Leading);
        let changed: Vec<&DiffRow> = d
            .display_rows()
            .iter()
            .filter(|r| !matches!(r, DiffRow::Equal { .. }))
            .collect();
        assert_eq!(
            changed.len(),
            1,
            "only `+if True:` should remain changed, got {:?}",
            d.display_rows()
        );
        assert!(matches!(changed[0], DiffRow::Added { .. }));
    }

    /// #1232: stage the one hunk, then revert it from the work tree; the
    /// index must hold `work` and the file must go back to `head`, byte
    /// for byte.
    fn stage_and_revert_round_trip(head: &str, work: &str) {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        git_repo_with(&root, head);
        std::fs::write(root.join("f.txt"), work).unwrap();
        let d = head_diff(&root, head, work);
        let start = (0..d.rows.len())
            .find(|&i| !matches!(d.rows[i], DiffRow::Equal { .. }))
            .expect("a change row");
        let range = d.hunk_range_at(start).unwrap();
        let patch = d.hunk_patch("f.txt", range);
        if let Err(e) = git_apply(&root, &patch, &["--cached"]) {
            panic!("stage failed:\n{patch}\n{e}");
        }
        assert_eq!(staged_text(&root), work, "the index holds the work tree");
        if let Err(e) = git_apply(&root, &patch, &["-R"]) {
            panic!("revert failed:\n{patch}\n{e}");
        }
        assert_eq!(
            std::fs::read_to_string(root.join("f.txt")).unwrap(),
            head,
            "revert restores HEAD's bytes"
        );
    }

    /// Hunks touching files with or without final newlines stage into git and
    /// revert back to HEAD byte-for-byte (#1232).
    #[test]
    fn unterminated_eof_hunks_stage_and_revert_round_trip() {
        for (head, work) in [
            ("a\nb", "a\nB"),
            ("no newline end", "no newline end\nadded"),
            ("a", "a\nb\n"),
            ("a\nb\nc", "a\nb"),
            ("a\nb", "a\nb\n"),
            ("a\nb", "A\nb"),
            ("a\nb\n", "a\nb\nc\n"),
        ] {
            stage_and_revert_round_trip(head, work);
        }
    }

    /// Row classification and `\ No newline at end of file` markers distinguish
    /// single-sided termination, shared unterminated EOF, and normal EOF (#1232).
    #[test]
    fn eof_newline_classification_in_rows_and_patches() {
        let one_terminated = DiffData::build_with_byte_check(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a"]),
            lines(&["a", "b"]),
            Some("a"),
            Some("a\nb"),
        );
        assert!(
            matches!(
                one_terminated.rows[0],
                DiffRow::Replaced { left: 0, right: 0 }
            ),
            "git counts `a` as changed: {:?}",
            one_terminated.rows
        );

        let both_unterminated = DiffData::build_with_byte_check(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b"]),
            lines(&["A", "b"]),
            Some("a\nb"),
            Some("A\nb"),
        );
        assert!(matches!(both_unterminated.rows[1], DiffRow::Equal { .. }));
        let patch =
            both_unterminated.hunk_patch("f.txt", both_unterminated.hunk_range_at(0).unwrap());
        assert!(
            patch.ends_with(" b\n\\ No newline at end of file\n"),
            "{patch}"
        );

        let both_terminated = DiffData::build_with_byte_check(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b"]),
            lines(&["a", "b", "c"]),
            Some("a\nb\n"),
            Some("a\nb\nc\n"),
        );
        assert!(
            both_terminated.rows[..2]
                .iter()
                .all(|r| matches!(r, DiffRow::Equal { .. }))
        );
        assert!(
            !both_terminated
                .hunk_patch("f.txt", both_terminated.hunk_range_at(2).unwrap())
                .contains("-b")
        );
    }

    #[test]
    fn hunk_patches_apply_to_crlf_files() {
        // `str::lines()` strips `\r`, so patches must restore CRLF endings.
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (head, work) = (
            "l1\r\nl2\r\nl3\r\nl4\r\nl5\r\n",
            "l1\r\nL2\r\nl3\r\nl4\r\nl5\r\n",
        );
        git_repo_with(&root, head);
        std::fs::write(root.join("f.txt"), work).unwrap();
        let d = head_diff(&root, head, work);
        let range = d.hunk_range_at(1).unwrap();
        let patch = d.hunk_patch("f.txt", range);
        if let Err(e) = git_apply_check(&root, &patch) {
            panic!("git apply rejected the patch:\n{patch}\n{e}");
        }
    }

    /// `hunk_patch` isolates a single requested hunk with 3 context lines and
    /// formats pure additions and end-of-file deletions accurately.
    #[test]
    fn hunk_patch_formats_isolated_hunks_additions_and_eof_deletions() {
        let left: Vec<String> = (1..=20).map(|i| format!("line{i}")).collect();
        let mut right = left.clone();
        right[1] = "LINE2".into();
        right[17] = "LINE18".into();
        let d = DiffData::build(PathBuf::new(), PathBuf::new(), left, right);
        let range = d.hunk_range_at(1).unwrap();
        assert_eq!(range, (1, 1));
        assert_eq!(
            d.hunk_patch("src/x.rs", range),
            "--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1,5 +1,5 @@\n line1\n-line2\n+LINE2\n line3\n line4\n line5\n"
        );

        let add = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b"]),
            lines(&["a", "x", "b"]),
        );
        assert_eq!(
            add.hunk_patch("f.txt", add.hunk_range_at(0).unwrap()),
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,2 +1,3 @@\n a\n+x\n b\n"
        );

        let del = DiffData::build(
            PathBuf::new(),
            PathBuf::new(),
            lines(&["a", "b", "c"]),
            lines(&["a", "b"]),
        );
        assert_eq!(
            del.hunk_patch("f.txt", del.hunk_range_at(0).unwrap()),
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,2 @@\n a\n b\n-c\n"
        );
    }

    /// `build_with_byte_check` flags CRLF-only diffs while keeping the flag off
    /// for lost final newlines (marked as changed rows), real edits, and equal inputs (#1232).
    #[test]
    fn build_with_byte_check_distinguishes_crlf_lost_eof_real_edits_and_equal() {
        let build = |l: &str, r: &str| {
            DiffData::build_with_byte_check(
                PathBuf::from("/x"),
                PathBuf::from("/x"),
                l.lines().map(str::to_string).collect(),
                r.lines().map(str::to_string).collect(),
                Some(l),
                Some(r),
            )
        };

        let crlf = build("alpha\nbeta\n", "alpha\r\nbeta\r\n");
        assert!(crlf.bytes_differ_but_lines_equal);
        assert!(crlf.rows.iter().all(|r| matches!(r, DiffRow::Equal { .. })));

        // #1232: lost final newline is a changed line, not a byte-only banner.
        let lost_eof = build("alpha\nbeta\n", "alpha\nbeta");
        assert!(!lost_eof.bytes_differ_but_lines_equal);
        assert!(matches!(lost_eof.rows[0], DiffRow::Equal { .. }));
        assert!(matches!(
            lost_eof.rows[1],
            DiffRow::Replaced { left: 1, right: 1 }
        ));
        assert_eq!(lost_eof.hunk_range_at(1), Some((1, 1)));

        assert!(!build("alpha\nbeta\n", "alpha\nBETA\n").bytes_differ_but_lines_equal);
        assert!(!build("alpha\nbeta\n", "alpha\nbeta\n").bytes_differ_but_lines_equal);
    }

    /// `build_unified_deletion` sets `unified` with `Removed`-only rows, while
    /// standard side-by-side `DiffData::build` keeps `unified` off.
    #[test]
    fn build_unified_deletion_and_standard_builders_set_unified_flag() {
        let std = DiffData::build(
            PathBuf::from("/tmp/a.txt"),
            PathBuf::from("/tmp/b.txt"),
            lines(&["x", "y"]),
            lines(&["x", "Y"]),
        );
        assert!(!std.unified);
        assert_eq!(std.total_rows(), 2);
        assert_eq!(std.left_lines, lines(&["x", "y"]));
        assert_eq!(std.right_lines, lines(&["x", "Y"]));
        assert_eq!(std.scroll, 0);

        let del = DiffData::build_unified_deletion(
            PathBuf::from("doomed.rs"),
            "fn main() {\n    println!(\"bye\");\n}\n",
        );
        assert!(del.unified);
        assert_eq!(del.left_lines.len(), 3);
        assert!(del.right_lines.is_empty());
        assert_eq!(
            del.rows,
            vec![
                DiffRow::Removed { left: 0 },
                DiffRow::Removed { left: 1 },
                DiffRow::Removed { left: 2 },
            ]
        );
    }

    /// Side-by-side git-text parsing pairs remove/add runs with overflow, skips
    /// index/`---`/`+++` and combined-diff headers, preserves removed `--` lines
    /// inside hunks, and renders a placeholder row for empty input.
    #[test]
    fn build_side_by_side_from_git_text_pairs_hunks_skips_headers_and_handles_empty() {
        let raw = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n keep\n-old\n+new\n";
        let d = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), raw);
        assert!(!d.unified);
        let tags: Vec<&'static str> = d
            .rows
            .iter()
            .map(|r| match r {
                DiffRow::Equal { .. } => "eq",
                DiffRow::Added { .. } => "add",
                DiffRow::Removed { .. } => "rm",
                DiffRow::Replaced { .. } => "rep",
            })
            .collect();
        assert_eq!(tags, vec!["eq", "eq", "eq", "rep", "eq"]);
        assert!(d.left_lines.iter().any(|s| s == "old"));
        assert!(d.right_lines.iter().any(|s| s == "new"));
        for side in [&d.left_lines, &d.right_lines] {
            assert!(
                !side.iter().any(|s| s.starts_with("index ")
                    || s.starts_with("--- a/")
                    || s.starts_with("+++ b/")),
                "header noise skipped: {side:?}"
            );
        }

        // 3 removed + 1 added -> 1 Replaced + 2 Removed.
        let overflow = "diff --git a/x b/x\n@@ -1,4 +1,2 @@\n keep\n-a\n-b\n-c\n+A\n other\n";
        let d = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), overflow);
        let change_tags: Vec<&'static str> = d
            .rows
            .iter()
            .filter_map(|r| match r {
                DiffRow::Replaced { .. } => Some("rep"),
                DiffRow::Removed { .. } => Some("rm"),
                DiffRow::Added { .. } => Some("add"),
                _ => None,
            })
            .collect();
        assert_eq!(change_tags, vec!["rep", "rm", "rm"]);

        // Combined `diff --cc` headers after the first file are skipped too.
        let combined = "diff --cc a.rs\nindex 1,2..3\n--- a/a.rs\n+++ b/a.rs\n@@@ -1,1 -1,1 +1,1 @@@\n  x\ndiff --cc b.rs\nindex 4,5..6\n--- a/b.rs\n+++ b/b.rs\n@@@ -1,1 -1,1 +1,1 @@@\n  y\n";
        let d = DiffData::build_side_by_side_from_git_text(PathBuf::from("m"), combined);
        let all: Vec<&String> = d.left_lines.iter().chain(&d.right_lines).collect();
        assert!(
            !all.iter()
                .any(|l| l.contains("a/b.rs") || l.contains("index 4")),
            "{all:?}"
        );

        // A removed SQL comment (`--- old comment`) inside a hunk is preserved.
        let sql = "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -1,2 +1,1 @@\n--- old comment\n select 1;\n";
        let d = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), sql);
        assert!(d.left_lines.iter().any(|s| s == "-- old comment"));

        // Empty diff text paints a single placeholder row.
        let empty = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), "");
        assert_eq!(empty.rows.len(), 1);
        assert!(matches!(empty.rows[0], DiffRow::Equal { .. }));
        assert_eq!(empty.left_lines, vec!["(no changes)".to_string()]);
        assert!(empty.is_meta_row(0));
        assert!(!empty.unified);
    }

    /// Syntax colouring highlights each file by its own grammar across git-diff
    /// hunks (including noprefix/mnemonicPrefix), real file pairs, and HEAD
    /// labels inheriting the working file's language (#2020).
    #[test]
    fn diff_syntax_colouring_matches_file_languages_and_git_headers() {
        let raw = "diff --git a/src/a.rs b/src/a.rs\n\
                   index 1..2 100644\n\
                   --- a/src/a.rs\n\
                   +++ b/src/a.rs\n\
                   @@ -1,2 +1,2 @@\n\
                   \x20fn main() {\n\
                   -    let x = 1;\n\
                   +    let x = 2;\n\
                   diff --git a/notes.txt b/notes.txt\n\
                   @@ -1 +1 @@\n\
                   -fn not code\n\
                   +fn still not code\n";
        let mut d = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), raw);
        d.colour_syntax(None);
        let at = |ls: &[String], text: &str| ls.iter().position(|l| l == text).unwrap();
        assert!(
            d.syntax
                .left(at(&d.left_lines, "diff --git a/src/a.rs b/src/a.rs"))
                .is_empty()
        );
        assert!(
            d.syntax
                .left(at(&d.left_lines, "@@ -1,2 +1,2 @@"))
                .is_empty()
        );
        assert!(!d.syntax.left(at(&d.left_lines, "fn main() {")).is_empty());
        assert!(
            !d.syntax
                .left(at(&d.left_lines, "    let x = 1;"))
                .is_empty()
        );
        assert!(
            !d.syntax
                .right(at(&d.right_lines, "    let x = 2;"))
                .is_empty()
        );
        assert!(d.syntax.left(at(&d.left_lines, "fn not code")).is_empty());
        assert!(
            d.syntax
                .right(at(&d.right_lines, "fn still not code"))
                .is_empty()
        );

        for header in [
            "diff --git a.rs a.rs",
            "diff --git i/src/a.rs w/src/a.rs",
            "diff --git c/a.rs i/a.rs",
        ] {
            let raw = format!("{header}\n@@ -1 +1 @@\n-fn a() {{}}\n+fn b() {{}}\n");
            let mut d = DiffData::build_side_by_side_from_git_text(PathBuf::from("staged"), &raw);
            d.colour_syntax(None);
            let removed = d.left_lines.iter().position(|l| l == "fn a() {}").unwrap();
            assert!(!d.syntax.left(removed).is_empty(), "{header}");
        }

        // Two real files of different kinds colour independently.
        let mut pair = DiffData::build(
            PathBuf::from("old.rs"),
            PathBuf::from("notes.txt"),
            lines(&["fn a() {}"]),
            lines(&["fn a() {}"]),
        );
        pair.left_is_real_file = true;
        pair.colour_syntax(None);
        assert!(!pair.syntax.left(0).is_empty());
        assert!(pair.syntax.right(0).is_empty());

        // Synthetic `(HEAD)` left side inherits the working file's grammar.
        let mut head = DiffData::build(
            PathBuf::from("src/a.rs (HEAD)"),
            PathBuf::from("src/a.rs"),
            lines(&["fn a() {}"]),
            lines(&["fn b() {}"]),
        );
        head.colour_syntax(None);
        assert!(!head.syntax.left(0).is_empty());
        assert!(!head.syntax.right(0).is_empty());
    }

    /// `parse_diff_git_new_path` decodes octal-quoted paths, paths containing
    /// ` b/`, UTF-8 characters straddling midpoint splits, and rejects headers
    /// lacking a `b/` side (#1166).
    #[test]
    fn parse_diff_git_new_path_handles_quotes_spaces_utf8_midpoints_and_invalid() {
        for (header, want) in [
            (
                r#"diff --git "a/\303\244.txt" "b/\303\244.txt""#,
                Some("\u{e4}.txt"),
            ),
            ("diff --git a/my b/x b/my b/x", Some("my b/x")),
            ("diff --git a/old.rs b/new.rs", Some("new.rs")),
            ("diff --git a/aaaaa\u{1F600} b/x", Some("x")),
            ("diff --git a/a\u{e9}\u{e9}\u{e9}\u{e9} b/x", Some("x")),
            ("diff --git a/\u{1F600}\u{1F600}", None),
            ("index 0000000..1111111", None),
        ] {
            assert_eq!(parse_diff_git_new_path(header).as_deref(), want, "{header}");
        }
    }

    /// #964: commit/patch diffs parse real per-side line numbers from
    /// `@@ -a,b +c,d @@`, leave commit metadata and `diff --git` / `@@` headers
    /// unnumbered, ignore `-`/`+` bullets in commit messages, and track left
    /// and right line numbers independently across additions and multiple hunks.
    #[test]
    fn commit_patch_diff_uses_real_hunk_line_numbers_and_unnumbered_headers() {
        assert_eq!(
            parse_hunk_ranges("@@ -119,7 +119,7 @@ fn add(a - b + c)"),
            Some((Some((119, 7)), Some((119, 7))))
        );
        assert_eq!(
            parse_hunk_ranges("@@ -1 +1 @@"),
            Some((Some((1, 1)), Some((1, 1))))
        );
        assert_eq!(
            parse_hunk_ranges("@@ -0,0 +1,5 @@"),
            Some((Some((0, 0)), Some((1, 5))))
        );
        assert_eq!(
            parse_hunk_ranges("@@@ -1,1 -1,1 +4,2 @@@"),
            Some((None, Some((4, 2))))
        );

        let raw = concat!(
            "commit 1234567890abcdef\n",
            "Author: Alice <a@example.com>\n",
            "Date:   Mon Jan 1 00:00:00 2026 +0000\n",
            "\n",
            "    Double f41\n",
            "    - keep bullet as commit text\n",
            "\n",
            "diff --git a/handlers.py b/handlers.py\n",
            "index 111..222 100644\n",
            "--- a/handlers.py\n",
            "+++ b/handlers.py\n",
            "@@ -119,5 +119,5 @@ def f40():\n",
            " def f41():\n",
            "     x = 1\n",
            " \n",
            "-    return 41\n",
            "+    return 41 * 2  # doubled\n",
            " def f42():\n",
            "@@ -200,2 +200,3 @@ def f99():\n",
            "+# banner\n",
            " def f100():\n",
            "     pass\n",
        );
        let d =
            DiffData::build_side_by_side_from_git_text(PathBuf::from("handlers.py @ 1234"), raw);

        // Commit preamble (including bullet line starting with spaces/'-'),
        // `diff --git`, and `@@` headers must all be unnumbered meta rows.
        for row_idx in 0..9 {
            assert!(
                d.is_meta_row(row_idx),
                "header/meta row {row_idx} ({:?}) must be unnumbered",
                d.row_left_text(row_idx)
            );
        }
        assert!(
            !d.rows
                .iter()
                .any(|r| matches!(r, DiffRow::Removed { left } if d.left_lines[*left].contains("keep bullet"))),
            "a '-' bullet inside a commit message must never parse as a removed code line"
        );

        // Line 122 (`return 41` -> `return 41 * 2`) must carry 122 on BOTH sides.
        let rep = d
            .rows
            .iter()
            .find_map(|r| match *r {
                DiffRow::Replaced { left, right } if d.left_lines[left].contains("return 41") => {
                    Some((d.left_line_number(left), d.right_line_number(right)))
                }
                _ => None,
            })
            .expect("replaced line 122 row");
        assert_eq!(rep, (Some(122), Some(122)));

        // Second hunk starts at 200 and inserts one line, so `def f100():` is
        // left 200 and right 201 (independent per-side counters).
        let f100 = d
            .rows
            .iter()
            .find_map(|r| match *r {
                DiffRow::Equal { left, right } if d.left_lines[left] == "def f100():" => {
                    Some((d.left_line_number(left), d.right_line_number(right)))
                }
                _ => None,
            })
            .expect("second hunk context row");
        assert_eq!(f100, (Some(200), Some(201)));
        assert_eq!(d.max_right_line_number(), 202);
        assert_eq!(d.right_gutter_width(), 4);
        // Find in diff reports a hit in a meta banner once, not twice.
        let header_hits = d.find_matches("Double f41", SearchOpts::default());
        assert_eq!(header_hits.len(), 1);
    }

    /// #964: when lines are inserted at the top of a file, old and new line
    /// numbers diverge cleanly (e.g. `def price` is left 1, right 4).
    #[test]
    fn commit_patch_diff_tracks_diverging_old_and_new_line_numbers() {
        let raw = concat!(
            "commit abcdef0\n",
            "Author: Bob <b@example.com>\n",
            "\n",
            "    Extract TAX_RATE\n",
            "\n",
            "diff --git a/shop.py b/shop.py\n",
            "@@ -1,2 +1,5 @@\n",
            "+TAX_RATE = 0.08\n",
            "+\n",
            "+\n",
            " def price(x):\n",
            "     return x\n",
        );
        let d = DiffData::build_side_by_side_from_git_text(PathBuf::from("shop.py @ abcdef0"), raw);
        let price = d
            .rows
            .iter()
            .find_map(|r| match *r {
                DiffRow::Equal { left, right } if d.left_lines[left] == "def price(x):" => {
                    Some((d.left_line_number(left), d.right_line_number(right)))
                }
                _ => None,
            })
            .expect("def price row");
        assert_eq!(price, (Some(1), Some(4)));
    }

    #[test]
    fn patch_file_boundaries_zero_ranges_and_combined_signs_follow_the_result() {
        let raw = concat!(
            "diff --git a/old b/old\n@@ -4095,1 +0,0 @@\n-bye\n",
            "diff --git a/new b/new\n@@ -0,0 +1,2 @@\n+hello\n+more\n",
            "diff --cc src.rs\n@@@ -1,2 -1,2 +78,2 @@@\n -old\n++new\n  context\n"
        );
        let d = DiffData::build_side_by_side_from_git_text("branch".into(), raw);
        assert_eq!(d.left_line_number(2), Some(4095));
        assert_eq!(d.left_gutter_width(), 5);
        let number =
            |text: &str| d.right_line_number(d.right_lines.iter().position(|s| s == text).unwrap());
        assert_eq!(number("hello"), Some(1));
        assert_eq!(number(" -old"), None);
        assert_eq!(number("++new"), Some(78));
        assert_eq!(number("  context"), Some(79));
        assert_eq!(parse_hunk_ranges("@@ -1 +oops @@ a +123"), None);
    }

    #[test]
    fn patch_jump_ignores_header_like_source_text_and_lands_at_the_number_drawn() {
        let raw = "diff --git a/file b/file\n@@ -5,3 +82,3 @@\n diff --git a/wrong b/wrong\n @@ -1 +7 @@\n-old\n+new\n";
        let d = DiffData::build_side_by_side_from_git_text("file".into(), raw);
        let target = d.jump_target(4, Path::new("/repo")).unwrap();
        assert_eq!(target.path, PathBuf::from("/repo/file"));
        assert_eq!(target.line, 84);
    }

    /// Selection text and caret helpers handle single-row substrings, multi-row
    /// spans, blank opposite columns on Added rows, and zero-area clicks.
    #[test]
    fn selection_text_and_caret_cover_columns_rows_blanks_and_zero_area() {
        let mut d = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["alpha", "beta", "gamma"]),
            lines(&["alpha", "BETA", "GAMMA"]),
        );
        assert_eq!(d.caret(), None);
        d.start_selection(DiffSide::Right, 1, 3);
        assert_eq!(d.caret(), Some((DiffSide::Right, 1, 3)));
        assert_eq!(d.caret_row(), Some(1));
        assert!(
            d.selection_text().is_none(),
            "zero-area click yields no text"
        );

        // Single-row left selection on Replaced row.
        d.start_selection(DiffSide::Left, 1, 0);
        d.extend_selection_to(1, 4);
        assert_eq!(d.selection_text().as_deref(), Some("beta"));

        // Multi-row right selection concatenates right lines with newlines.
        d.start_selection(DiffSide::Right, 0, 0);
        d.extend_selection_to(2, 5);
        assert_eq!(d.selection_text().as_deref(), Some("alpha\nBETA\nGAMMA"));

        // Left selection over an Added row (blank on left) yields no text.
        let mut added = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["alpha", "gamma"]),
            lines(&["alpha", "delta", "gamma"]),
        );
        let idx = added
            .rows
            .iter()
            .position(|r| matches!(r, DiffRow::Added { .. }))
            .unwrap();
        added.start_selection(DiffSide::Left, idx, 0);
        added.extend_selection_to(idx, 999);
        assert!(matches!(added.selection_text().as_deref(), None | Some("")));
    }

    /// `select_word_at` snaps to word boundaries and clears selection on
    /// punctuation or the blank side of an Added row.
    #[test]
    fn select_word_at_snaps_to_words_and_clears_on_punctuation_or_blanks() {
        let mut d = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["alpha bravo charlie", "second"]),
            lines(&["alpha BRAVO charlie", "second"]),
        );
        d.select_word_at(DiffSide::Left, 0, 8);
        let sel = d.selection.expect("word click must produce a selection");
        assert_eq!(
            (
                sel.side,
                sel.anchor_row,
                sel.head_row,
                sel.anchor_col,
                sel.head_col
            ),
            (DiffSide::Left, 0, 0, 6, 11)
        );
        assert_eq!(d.selection_text().as_deref(), Some("bravo"));

        let mut punct = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["foo, bar"]),
            lines(&["foo, bar"]),
        );
        punct.select_word_at(DiffSide::Left, 0, 3);
        assert!(punct.selection.is_none());

        let mut added = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["alpha", "gamma"]),
            lines(&["alpha", "BETA", "gamma"]),
        );
        let idx = added
            .rows
            .iter()
            .position(|r| matches!(r, DiffRow::Added { .. }))
            .unwrap();
        added.select_word_at(DiffSide::Left, idx, 0);
        assert!(added.selection.is_none());
    }

    /// `selection_occurrence_needle` exposes a single-row word selection and
    /// returns `None` for zero-area, multi-row, and whitespace-only selections.
    #[test]
    fn selection_occurrence_needle_handles_words_zero_area_multi_row_and_whitespace() {
        let mut d = DiffData::build(
            PathBuf::from("x"),
            PathBuf::from("y"),
            lines(&["alpha   beta", "alpha gamma"]),
            lines(&["alpha   beta", "alpha gamma"]),
        );
        d.select_word_at(DiffSide::Left, 0, 0);
        assert_eq!(d.selection_occurrence_needle().as_deref(), Some("alpha"));

        // Zero-area click.
        d.start_selection(DiffSide::Left, 0, 2);
        assert_eq!(d.selection_occurrence_needle(), None);

        // Multi-row drag.
        d.start_selection(DiffSide::Left, 0, 0);
        d.extend_selection_to(1, 2);
        assert_eq!(d.selection_occurrence_needle(), None);

        // Whitespace-only selection.
        d.start_selection(DiffSide::Left, 0, 5);
        d.extend_selection_to(0, 8);
        assert_eq!(d.selection_occurrence_needle(), None);
    }

    /// 标题栏“左/右文件与 working 比较”图标来源按 diff 来源推导：
    /// TwoFiles 两侧取各自路径；HeadVsWorking 左取 git HEAD；FixedLeft 左取
    /// 内嵌快照；Static / GitCommand 不提供；WorkingCompare 只使用显式保存
    /// 的来源对；`/dev/null` 与空路径视为不可比较。
    #[test]
    fn working_compare_sources_derive_for_each_diff_source() {
        let build = || {
            DiffData::build(
                PathBuf::from("l"),
                PathBuf::from("r"),
                vec![String::from("a")],
                vec![String::from("b")],
            )
        };

        // Static: 无来源。
        let mut d = build();
        assert!(matches!(d.source, DiffSource::Static));
        assert!(!d.can_compare_with_working(DiffSide::Left));
        assert!(!d.shows_working_compare_buttons());
        assert_eq!(d.working_compare_side(DiffSide::Left), None);
        assert_eq!(d.working_compare_side(DiffSide::Right), None);

        // TwoFiles: 两侧都以该侧路径作为 working 同路径文件。
        d.source = DiffSource::TwoFiles;
        assert!(d.shows_working_compare_buttons());
        assert_eq!(
            d.working_compare_side(DiffSide::Left),
            Some(DiffCompareSide {
                label: PathBuf::from("l"),
                working_path: PathBuf::from("l"),
                source: DiffSideSource::File(PathBuf::from("l")),
            })
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right),
            Some(DiffCompareSide {
                label: PathBuf::from("r"),
                working_path: PathBuf::from("r"),
                source: DiffSideSource::File(PathBuf::from("r")),
            })
        );

        // `/dev/null`（以及空路径）不是文件：该侧不可比较，整对图标隐藏。
        d.right_path = PathBuf::from("/dev/null");
        assert!(!d.can_compare_with_working(DiffSide::Right));
        assert_eq!(d.working_compare_side(DiffSide::Right), None);
        assert!(!d.shows_working_compare_buttons());
        d.right_path = PathBuf::new();
        assert!(!d.can_compare_with_working(DiffSide::Right));
        d.right_path = PathBuf::from("r");

        // HeadVsWorking: 左侧读 git HEAD，右侧是 working 文件本身。
        d.left_path = PathBuf::from("a.txt (HEAD)");
        d.right_path = PathBuf::from("/repo/a.txt");
        d.source = DiffSource::HeadVsWorking {
            root: PathBuf::from("/repo"),
            rel: String::from("a.txt"),
        };
        assert!(d.shows_working_compare_buttons());
        assert_eq!(
            d.working_compare_side(DiffSide::Left),
            Some(DiffCompareSide {
                label: PathBuf::from("a.txt (HEAD)"),
                working_path: PathBuf::from("/repo/a.txt"),
                source: DiffSideSource::Git {
                    root: PathBuf::from("/repo"),
                    rev: String::from("HEAD"),
                    rel: String::from("a.txt"),
                },
            })
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right),
            Some(DiffCompareSide {
                label: PathBuf::from("/repo/a.txt"),
                working_path: PathBuf::from("/repo/a.txt"),
                source: DiffSideSource::File(PathBuf::from("/repo/a.txt")),
            })
        );
        // HeadVsWorking 的右侧是明确文件，但为空/`/dev/null` 时右图标不可用。
        d.right_path = PathBuf::from("/dev/null");
        assert!(!d.shows_working_compare_buttons());

        // FixedLeft: 左侧复用内嵌文本快照，右侧是 working 文件。
        let mut d = build();
        d.left_path = PathBuf::from("Saved snapshot");
        d.right_path = PathBuf::from("/repo/a.txt");
        d.source = DiffSource::FixedLeft {
            left_text: String::from("snapshot"),
        };
        assert!(d.shows_working_compare_buttons());
        assert_eq!(
            d.working_compare_side(DiffSide::Left),
            Some(DiffCompareSide {
                label: PathBuf::from("Saved snapshot"),
                working_path: PathBuf::from("/repo/a.txt"),
                source: DiffSideSource::Text(String::from("snapshot")),
            })
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right),
            Some(DiffCompareSide {
                label: PathBuf::from("/repo/a.txt"),
                working_path: PathBuf::from("/repo/a.txt"),
                source: DiffSideSource::File(PathBuf::from("/repo/a.txt")),
            })
        );

        // GitCommand: 多文件 patch 文本，没有单一文件两侧。
        d.source = DiffSource::GitCommand {
            root: PathBuf::from("/repo"),
            kind: GitDiffKind::Staged,
        };
        assert!(!d.can_compare_with_working(DiffSide::Left));
        assert!(!d.shows_working_compare_buttons());
        assert_eq!(d.working_compare_side(DiffSide::Left), None);
        assert_eq!(d.working_compare_side(DiffSide::Right), None);

        // WorkingCompare: 始终按当前显示的两栏推导：左 = 当前左栏快照文本，
        // 右 = working 同路径文件（不继承原 diff 的其他版本来源）。
        d.left_path = PathBuf::from("l");
        d.right_path = PathBuf::from("r");
        d.source = DiffSource::WorkingCompare {
            left_text: String::from("left"),
            root: PathBuf::from("/repo"),
        };
        assert!(d.shows_working_compare_buttons());
        assert!(d.can_compare_with_working(DiffSide::Left));
        assert!(d.can_compare_with_working(DiffSide::Right));
        assert_eq!(
            d.working_compare_side(DiffSide::Left),
            Some(DiffCompareSide {
                label: PathBuf::from("l"),
                working_path: PathBuf::from("r"),
                source: DiffSideSource::Text(String::from("left")),
            })
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right),
            Some(DiffCompareSide {
                label: PathBuf::from("r"),
                working_path: PathBuf::from("r"),
                source: DiffSideSource::File(PathBuf::from("r")),
            })
        );
        // 右栏路径为空或 `/dev/null` 时整对图标隐藏。
        let mut no_working = build();
        no_working.source = DiffSource::WorkingCompare {
            left_text: String::from("left"),
            root: PathBuf::from("/repo"),
        };
        no_working.right_path = PathBuf::from("/dev/null");
        assert!(!no_working.shows_working_compare_buttons());
        assert_eq!(no_working.working_compare_side(DiffSide::Left), None);
        assert_eq!(no_working.working_compare_side(DiffSide::Right), None);

        // 有显式来源对时（如 commit 详情 git patch 文本 diff）沿用保存的
        // 左右来源，整对保留原视图的两个版本。
        let pair = DiffWorkingCompare {
            left: DiffCompareSide {
                label: PathBuf::from("a @ h^1"),
                working_path: PathBuf::from("/repo/a"),
                source: DiffSideSource::Empty,
            },
            right: DiffCompareSide {
                label: PathBuf::from("a @ h"),
                working_path: PathBuf::from("/repo/a"),
                source: DiffSideSource::Empty,
            },
        };
        d.working_compare = Some(pair.clone());
        assert!(d.shows_working_compare_buttons());
        assert!(d.can_compare_with_working(DiffSide::Left));
        assert!(d.can_compare_with_working(DiffSide::Right));
        assert_eq!(
            d.working_compare_side(DiffSide::Left),
            Some(pair.left.clone())
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right),
            Some(pair.right.clone())
        );

        // 重建视图时比较来源对随视图状态保留。
        let mut fresh = build();
        fresh.carry_view_from(&d);
        assert_eq!(fresh.working_compare, Some(pair));
    }

    /// 标题栏“在 working tree 打开文件”图标的候选路径：右侧优先、左侧兜底，
    /// 去重并排除空路径与 `/dev/null`；Static / GitCommand 无目标时隐藏图标。
    #[test]
    fn working_open_paths_are_right_first_deduped_and_hidden_without_targets() {
        let build = || {
            DiffData::build(
                PathBuf::from("l"),
                PathBuf::from("r"),
                vec![String::from("a")],
                vec![String::from("b")],
            )
        };

        // Static 且无显式来源：不显示打开文件图标。
        let mut d = build();
        assert!(d.working_open_paths().is_empty());
        assert!(!d.shows_working_open_button());

        // TwoFiles：右侧优先，其次左侧；只有一侧可用时仍显示。
        d.source = DiffSource::TwoFiles;
        assert_eq!(
            d.working_open_paths(),
            vec![PathBuf::from("r"), PathBuf::from("l")]
        );
        assert!(d.shows_working_open_button());
        d.right_path = PathBuf::from("/dev/null");
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("l")]);
        assert!(d.shows_working_open_button());
        d.left_path = PathBuf::new();
        assert!(d.working_open_paths().is_empty());
        assert!(!d.shows_working_open_button());

        // HeadVsWorking：右为 working 文件，左为同路径的 HEAD 版本；同路径去重。
        let mut d = build();
        d.right_path = PathBuf::from("/repo/a.txt");
        d.source = DiffSource::HeadVsWorking {
            root: PathBuf::from("/repo"),
            rel: String::from("a.txt"),
        };
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("/repo/a.txt")]);
        // 左右路径不同时右侧在前。
        d.right_path = PathBuf::from("/repo/other.txt");
        assert_eq!(
            d.working_open_paths(),
            vec![
                PathBuf::from("/repo/other.txt"),
                PathBuf::from("/repo/a.txt")
            ]
        );

        // FixedLeft / WorkingCompare：只有右侧工作路径。
        let mut d = build();
        d.right_path = PathBuf::from("/repo/a.txt");
        d.source = DiffSource::FixedLeft {
            left_text: String::from("snapshot"),
        };
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("/repo/a.txt")]);
        d.source = DiffSource::WorkingCompare {
            left_text: String::from("left"),
            root: PathBuf::from("/repo"),
        };
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("/repo/a.txt")]);
        d.right_path = PathBuf::from("/dev/null");
        assert!(d.working_open_paths().is_empty());

        // GitCommand：多文件 patch 文本，无单一文件目标。
        d.source = DiffSource::GitCommand {
            root: PathBuf::from("/repo"),
            kind: GitDiffKind::Staged,
        };
        assert!(d.working_open_paths().is_empty());

        // 显式来源对（如历史详情单文件 diff）：右新路径优先、左旧路径兜底，
        // 即使底层 DiffSource 是 Static / GitCommand 也提供打开目标。
        let mut d = build();
        d.source = DiffSource::Static;
        d.working_compare = Some(DiffWorkingCompare {
            left: DiffCompareSide {
                label: PathBuf::from("old.txt @ p"),
                working_path: PathBuf::from("/repo/old.txt"),
                source: DiffSideSource::Empty,
            },
            right: DiffCompareSide {
                label: PathBuf::from("new.txt @ h"),
                working_path: PathBuf::from("/repo/new.txt"),
                source: DiffSideSource::Empty,
            },
        });
        assert_eq!(
            d.working_open_paths(),
            vec![
                PathBuf::from("/repo/new.txt"),
                PathBuf::from("/repo/old.txt")
            ]
        );
        assert!(d.shows_working_open_button());
        // 两侧同路径时去重为一个。
        d.working_compare = Some(DiffWorkingCompare {
            left: DiffCompareSide {
                label: PathBuf::from("a @ p"),
                working_path: PathBuf::from("/repo/a"),
                source: DiffSideSource::Empty,
            },
            right: DiffCompareSide {
                label: PathBuf::from("a @ h"),
                working_path: PathBuf::from("/repo/a"),
                source: DiffSideSource::Empty,
            },
        });
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("/repo/a")]);
        // 右侧为 `/dev/null` 时回退到左侧。
        d.working_compare = Some(DiffWorkingCompare {
            left: DiffCompareSide {
                label: PathBuf::from("a @ p"),
                working_path: PathBuf::from("/repo/a"),
                source: DiffSideSource::Empty,
            },
            right: DiffCompareSide {
                label: PathBuf::from("a @ h"),
                working_path: PathBuf::from("/dev/null"),
                source: DiffSideSource::Empty,
            },
        });
        assert_eq!(d.working_open_paths(), vec![PathBuf::from("/repo/a")]);
    }

    /// The centre seam's stored width clamps to leave a text cell on both
    /// sides (for 1001 lines the left column's floor is 9 and the right
    /// column's is 8, because only `left_text_w` pads the seam), keeps the
    /// historical half split on a pane too narrow to drag, and carries
    /// across a rebuild; shrinking the pane clamps the displayed half
    /// without discarding the stored width.
    #[test]
    fn split_left_clamps_and_carries_across_rebuild() {
        let left: Vec<String> = (0..1000).map(|i| format!("l{i}")).collect();
        let right = left.clone();
        let build = || {
            DiffData::build(
                PathBuf::from("l"),
                PathBuf::from("r"),
                left.clone(),
                right.clone(),
            )
        };
        let mut d = build();
        assert_eq!(d.split_left, None);
        assert_eq!(d.split_half(80), 40, "default stays the floor-half split");
        assert!(d.can_drag_split(80));
        d.set_split_left(80, 0);
        assert_eq!(d.split_left, Some(9));
        assert_eq!(d.split_half(80), 9);
        d.set_split_left(80, 200);
        assert_eq!(d.split_left, Some(71), "80 - seam - right minimum 8");
        assert_eq!(d.split_half(80), 71);
        assert_eq!(d.split_half(30), 21, "clamped in a narrower pane");
        assert_eq!(d.split_left, Some(71), "stored width survives the shrink");

        let mut narrow = build();
        assert!(!narrow.can_drag_split(17));
        narrow.set_split_left(17, 3);
        assert_eq!(narrow.split_left, None, "too narrow to drag");
        assert_eq!(narrow.split_half(17), 8);

        let mut fresh = build();
        fresh.carry_view_from(&d);
        assert_eq!(fresh.split_left, Some(71));
        assert_eq!(fresh.split_half(80), 71);
    }

    // ---- 左右交换与 commit 悬停 tips ----

    #[test]
    fn commit_hover_tip_formats_message_author_and_beijing_time() {
        let info = DiffCommitInfo {
            short: String::from("abc1234"),
            message: String::from("fix crash\n\nsecond line"),
            author: String::from(" Alice "),
            timestamp: 0,
        };
        let tip = info.hover_tip();
        let lines: Vec<&str> = tip.lines().collect();
        assert_eq!(
            lines,
            vec![
                "Author: Alice  Date: 1970-01-01 08:00:00 (+08:00)",
                "fix crash",
                "",
                "second line",
            ]
        );
        let empty = DiffCommitInfo {
            short: String::from("abc1234"),
            message: String::from("  \n "),
            author: String::from("Bob"),
            timestamp: 3600,
        };
        let tip = empty.hover_tip();
        assert_eq!(
            tip,
            "Author: Bob  Date: 1970-01-01 09:00:00 (+08:00)\n(no message)"
        );
    }

    #[test]
    fn swap_sides_exchanges_two_file_sides_and_restores() {
        let mut d = DiffData::build_with_byte_check(
            PathBuf::from("/repo/left.txt"),
            PathBuf::from("/repo/right.txt"),
            lines(&["a", "b"]),
            lines(&["a", "B", "c"]),
            Some("a\r\nb"),
            Some("a\r\nB\nc\n"),
        );
        d.source = DiffSource::TwoFiles;
        d.left_is_real_file = true;
        d.right_is_unsaved = true;
        d.left_title = Some(String::from("left @ 1111111"));
        d.right_title = Some(String::from("right @ 2222222"));
        d.commit_infos = vec![
            DiffCommitInfo {
                short: String::from("1111111"),
                message: String::from("old"),
                author: String::from("A"),
                timestamp: 0,
            },
            DiffCommitInfo {
                short: String::from("2222222"),
                message: String::from("new"),
                author: String::from("B"),
                timestamp: 60,
            },
        ];
        let original_rows = d.rows.clone();
        d.swap_sides();
        assert!(d.swapped);
        assert_eq!(d.left_path, PathBuf::from("/repo/right.txt"));
        assert_eq!(d.right_path, PathBuf::from("/repo/left.txt"));
        assert_eq!(d.left_lines, lines(&["a", "B", "c"]));
        assert_eq!(d.right_lines, lines(&["a", "b"]));
        assert_eq!(d.left_title.as_deref(), Some("right @ 2222222"));
        assert_eq!(d.right_title.as_deref(), Some("left @ 1111111"));
        assert!(d.left_is_real_file, "两文件对比交换后左栏仍是可写真实文件");
        assert!(!d.right_is_unsaved, "原右的未保存标记不应跟着交换到新右");
        assert!(
            matches!(d.rows.last(), Some(DiffRow::Removed { left: 2 })),
            "交换后原来的右侧新增行变成左侧移除行：{:?}",
            d.rows
        );
        assert_eq!(
            d.left_crlf,
            vec![true, false, false],
            "左侧 CRLF 元数据跟着原右交换"
        );
        assert_eq!(
            d.right_crlf,
            vec![true, false],
            "右侧 CRLF 元数据跟着原左交换"
        );
        assert!(!d.left_no_final_nl, "原右有结尾换行，交换后左无缺换行");
        assert!(d.right_no_final_nl, "原左缺结尾换行，交换后右带该标记");
        assert_eq!(d.commit_infos.len(), 2, "commit 元数据不因交换丢失");
        assert_eq!(
            d.working_open_paths(),
            vec![
                PathBuf::from("/repo/left.txt"),
                PathBuf::from("/repo/right.txt")
            ],
            "两文件对比交换后右侧（原左文件）路径优先"
        );
        // 行重算：交换后仍往返重建两侧文本。
        assert_rows_rebuild(&d.rows, &d.left_lines, &d.right_lines);

        d.swap_sides();
        assert!(!d.swapped);
        assert_eq!(d.left_path, PathBuf::from("/repo/left.txt"));
        assert_eq!(d.right_path, PathBuf::from("/repo/right.txt"));
        assert_eq!(d.left_lines, lines(&["a", "b"]));
        assert_eq!(d.right_lines, lines(&["a", "B", "c"]));
        assert_eq!(d.left_title.as_deref(), Some("left @ 1111111"));
        assert_eq!(d.right_title.as_deref(), Some("right @ 2222222"));
        assert!(d.left_is_real_file);
        assert_eq!(d.rows, original_rows, "再次交换恢复原行结构");
    }

    #[test]
    fn swap_sides_non_two_file_blocks_direction_sensitive_helpers() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let work = root.join("f.txt");
        std::fs::write(&work, "alpha\nwork\n").unwrap();
        let mut d = DiffData::build_with_byte_check(
            PathBuf::from("f.txt (HEAD)"),
            work.clone(),
            lines(&["alpha"]),
            lines(&["alpha", "work"]),
            Some("alpha\n"),
            Some("alpha\nwork\n"),
        );
        d.source = DiffSource::HeadVsWorking {
            root: root.clone(),
            rel: String::from("f.txt"),
        };
        d.left_is_git_head = true;
        d.right_is_unsaved = true;
        d.stamp_sides();
        assert!(!d.sides_moved_on_disk());
        assert_eq!(
            d.jump_target(1, &root).map(|j| (j.path, j.line)),
            Some((work.clone(), 2))
        );
        assert!(!d.working_open_paths().is_empty());

        d.swap_sides();
        assert!(d.swapped);
        assert_eq!(d.left_path, work);
        assert_eq!(d.right_path, PathBuf::from("f.txt (HEAD)"));
        assert_eq!(d.left_lines, lines(&["alpha", "work"]));
        assert_eq!(d.right_lines, lines(&["alpha"]));
        assert!(
            !d.left_is_real_file,
            "HeadVsWorking 交换后左侧是工作文件但非两文件对比"
        );
        assert!(!d.right_is_unsaved);
        // 交换后的可比较来源显式保存：左是原右工作文件、右是原左 HEAD。
        assert!(d.can_compare_with_working(DiffSide::Left));
        assert!(d.can_compare_with_working(DiffSide::Right));
        assert!(
            matches!(
                d.working_compare_side(DiffSide::Left).unwrap().source,
                DiffSideSource::File(p) if p == work
            ),
            "交换后左侧来源是工作文件"
        );
        assert!(
            matches!(
                d.working_compare_side(DiffSide::Right).unwrap().source,
                DiffSideSource::Git { rev, rel, .. } if rev == "HEAD" && rel == "f.txt"
            ),
            "交换后右侧来源是 HEAD 版本"
        );
        assert_eq!(
            d.working_open_paths(),
            vec![work.clone()],
            "交换后仍可在 working tree 打开工作文件"
        );
        // 交换后工作文件在左：跳转指向工作文件及左侧行号。
        let change = (0..d.rows.len())
            .find(|&i| !matches!(d.rows[i], DiffRow::Equal { .. }))
            .expect("a change row");
        let jump = d.jump_target(change, &root).expect("working file jump");
        assert_eq!(jump.path, work);
        assert_eq!(jump.line, 2);
        // 只跟踪左（工作）文件的变化。
        std::fs::write(&work, "alpha\nwork\nmore\n").unwrap();
        assert!(d.sides_moved_on_disk());
        d.stamp_sides();
        assert!(!d.sides_moved_on_disk());

        // 交换回来恢复原方向属性。
        d.swap_sides();
        assert!(!d.swapped);
        assert_eq!(d.left_path, PathBuf::from("f.txt (HEAD)"));
        assert_eq!(d.right_path, work);
        assert!(!d.left_is_real_file);
        assert_eq!(
            d.jump_target(1, &root).map(|j| (j.path, j.line)),
            Some((work.clone(), 2))
        );
    }

    #[test]
    fn swap_sides_with_working_compare_swaps_both_sides_and_restores() {
        let left = DiffCompareSide {
            label: PathBuf::from("f.txt @ aaaaaaa"),
            working_path: PathBuf::from("/repo/f.txt"),
            source: DiffSideSource::Git {
                root: PathBuf::from("/repo"),
                rev: String::from("aaaaaaa"),
                rel: String::from("f.txt"),
            },
        };
        let right = DiffCompareSide {
            label: PathBuf::from("f.txt @ bbbbbbb"),
            working_path: PathBuf::from("/repo/f.txt"),
            source: DiffSideSource::Git {
                root: PathBuf::from("/repo"),
                rev: String::from("bbbbbbb"),
                rel: String::from("f.txt"),
            },
        };
        let mut d = DiffData::build(
            PathBuf::from("f.txt @ aaaaaaa"),
            PathBuf::from("f.txt @ bbbbbbb"),
            lines(&["old"]),
            lines(&["new"]),
        );
        d.source = DiffSource::GitCommand {
            root: PathBuf::from("/repo"),
            kind: GitDiffKind::BetweenCommits {
                left: String::from("aaaaaaa"),
                right: String::from("bbbbbbb"),
            },
        };
        d.working_compare = Some(DiffWorkingCompare {
            left: left.clone(),
            right: right.clone(),
        });

        d.swap_sides();
        assert!(d.swapped);
        assert!(d.can_compare_with_working(DiffSide::Left));
        assert!(d.can_compare_with_working(DiffSide::Right));
        assert_eq!(
            d.working_compare_side(DiffSide::Left).unwrap().source,
            right.source,
            "交换后左侧来源变为原右侧"
        );
        assert_eq!(
            d.working_compare_side(DiffSide::Right).unwrap().source,
            left.source,
            "交换后右侧来源变为原左侧"
        );

        d.swap_sides();
        assert!(!d.swapped);
        let compare = d.working_compare.as_ref().unwrap();
        assert_eq!(compare.left, left);
        assert_eq!(compare.right, right);
    }
}
