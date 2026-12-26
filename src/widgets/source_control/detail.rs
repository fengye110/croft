//! 历史详情态：单个 commit 或两个 commit 比较的只读 message(s) 与改动文件列表。
//!
//! 详情数据与工作区的 `entries`、提交草稿分开保存，后台 `set_status` 刷新
//! 工作区状态时不会覆盖详情；退出详情后回到最新工作区视图。

use super::*;

/// Source Control 当前只读查看的对象：单个 commit、两个 commit 的比较，或
/// 单个 commit 与当前 working tree 的比较。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitDetailMode {
    Single {
        hash: String,
        short: String,
    },
    Compare {
        left: String,
        left_short: String,
        right: String,
        right_short: String,
    },
    /// 当前 commit 与 working tree 的比较（差异列表来自 `git diff <hash>`）。
    WorkingTree {
        hash: String,
        short: String,
    },
}

impl CommitDetailMode {
    /// COMMIT 标题右侧与 diff 标签使用的短标识（比较为 `左短 hash..右短 hash`，
    /// 与 working tree 比较为 `<短 hash>..working tree`）。
    pub fn short_label(&self) -> String {
        match self {
            Self::Single { short, .. } => short.clone(),
            Self::Compare {
                left_short,
                right_short,
                ..
            } => format!("{left_short}..{right_short}"),
            Self::WorkingTree { short, .. } => format!("{short}..working tree"),
        }
    }
}

/// 详情里只读显示的一条 commit message。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetailMessage {
    /// 该条 message 对应的 commit 短 hash。
    pub short: String,
    /// 完整 message（subject 与 body，可能为空）。
    pub text: String,
}

/// 单个 commit 详情（及与 working tree 比较）在 COMMIT 标题显示的提交人
/// 与提交时间（Unix 秒，按北京时间显示）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetailMeta {
    pub author: String,
    pub timestamp: i64,
}

/// 历史详情视图的数据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetail {
    /// 读取 diff 时运行的仓库根目录（toplevel）。
    pub root: std::path::PathBuf,
    pub mode: CommitDetailMode,
    /// 按显示顺序排列的 message：单个 commit 一条，比较两端两条。
    pub messages: Vec<CommitDetailMessage>,
    /// 单个 commit 的提交人与提交时间；两 commit 比较没有单一来源，为 `None`。
    pub meta: Option<CommitDetailMeta>,
    /// 该详情中改动的文件列表；顺序沿用 git 输出。
    pub entries: Vec<ChangeEntry>,
}

/// 只读消息区里的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DetailMessageLine {
    /// 比较模式下每条 message 前的短 hash 标签。
    Label(String),
    /// message 原文的某一行。
    Text(String),
    /// 空 message 的占位提示。
    Placeholder(&'static str),
    /// 比较两条 message 之间的空行。
    Blank,
}

impl CommitDetail {
    /// 把详情排成只读消息区的行：单个 commit 直接显示 message 正文；比较时
    /// 每条前加短 hash 标签、两条之间空一行，用户能分辨左右两条 message。
    pub(super) fn message_lines(&self) -> Vec<DetailMessageLine> {
        let compare = matches!(self.mode, CommitDetailMode::Compare { .. });
        let mut lines = Vec::new();
        for (i, message) in self.messages.iter().enumerate() {
            if i > 0 {
                lines.push(DetailMessageLine::Blank);
            }
            if compare {
                lines.push(DetailMessageLine::Label(message.short.clone()));
            }
            if message.text.is_empty() {
                lines.push(DetailMessageLine::Placeholder("(no message)"));
            } else {
                for line in message.text.split('\n') {
                    lines.push(DetailMessageLine::Text(line.to_string()));
                }
            }
        }
        if lines.is_empty() {
            lines.push(DetailMessageLine::Placeholder("(no message)"));
        }
        lines
    }
}

impl SourceControlPanel {
    /// 详情只读消息框的完整文本（供悬浮 tips 显示所有消息，不因框高或滚动
    /// 截断）；非详情态返回 `None`。内容与框内行一致：单个 commit 直接是
    /// message 原文，比较模式带短 hash 标签并在两条之间留空行。
    pub fn detail_message_hover_text(&self) -> Option<String> {
        let detail = self.detail.as_ref()?;
        let text = detail
            .message_lines()
            .into_iter()
            .map(|line| match line {
                DetailMessageLine::Label(short) => short,
                DetailMessageLine::Text(text) => text,
                DetailMessageLine::Placeholder(text) => text.to_string(),
                DetailMessageLine::Blank => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        Some(text)
    }

    /// 安装一份已完成加载的历史详情，并重置列表选择与滚动。
    pub fn set_detail(&mut self, detail: CommitDetail) {
        self.detail = Some(detail);
        self.detail_selected = None;
        self.detail_scroll = 0;
        self.detail_message_scroll = 0;
        self.detail_close_area = Rect::default();
        // 详情之间切换时保留 CHANGES 折叠状态与用户拖拽的 COMMIT 高度，
        // 与工作区折叠/调高在刷新和切换后保持、以及 COMMIT 折叠状态跨详情
        // 保留一致；退出详情时再恢复默认。
        self.settle_keys();
    }

    /// 退出历史详情态，并让仍在进行的详情加载请求过期。
    pub fn clear_detail(&mut self) {
        self.detail = None;
        self.detail_selected = None;
        self.detail_scroll = 0;
        self.detail_changes_collapsed = false;
        self.detail_message_scroll = 0;
        self.detail_close_area = Rect::default();
        self.detail_message_rows = None;
        self.detail_request = self.detail_request.wrapping_add(1);
        self.settle_keys();
    }

    /// 发起一次详情加载，返回请求编号；回调只有在该编号仍是当前值时才可
    /// 写入详情（点击其他 commit / 比较、Esc 退出或切换仓库会使它过期）。
    pub fn begin_detail_load(&mut self) -> u64 {
        self.detail_request = self.detail_request.wrapping_add(1);
        self.detail_request
    }

    /// 当前详情加载请求编号。
    pub fn detail_request(&self) -> u64 {
        self.detail_request
    }

    /// 详情列表当前顶部的滚动位置对应的文件条目。
    pub(super) fn detail_entry_at_y(&self, y: u16) -> Option<usize> {
        let detail = self.detail.as_ref()?;
        if self.detail_changes_collapsed {
            return None;
        }
        let area = self.last_list_area;
        // 第一行始终是 CHANGES 标题，文件行从下一行开始。
        let rows_y = area.y.saturating_add(1);
        if area.height <= 1 || y < rows_y || y >= area.y + area.height {
            return None;
        }
        let row = (y - rows_y) as usize;
        let viewport = area.height.saturating_sub(1) as usize;
        if row >= viewport {
            return None;
        }
        let idx = self.detail_scroll + row;
        (idx < detail.entries.len()).then_some(idx)
    }

    /// 详情态把键盘交给文件列表：空列表不接手，有文件时选中第一行。
    pub(super) fn detail_focus_list(&mut self) -> bool {
        let len = self
            .detail
            .as_ref()
            .map_or(0, |detail| detail.entries.len());
        if len == 0 {
            return false;
        }
        self.keys = KeyStop::List;
        if self.detail_changes_collapsed {
            return true;
        }
        if self.detail_selected.is_none_or(|idx| idx >= len) {
            self.detail_selected = Some(0);
        }
        self.detail_reveal_selected();
        true
    }

    /// 详情列表上下移动选择；Up 在第一行时返回 false，交给调用方把焦点
    /// 交回只读消息区。
    pub(super) fn detail_move_selection(&mut self, up: bool) -> bool {
        let len = self
            .detail
            .as_ref()
            .map_or(0, |detail| detail.entries.len());
        if len == 0 {
            return false;
        }
        // 折叠时没有可见文件行，与工作区折叠所有 section 时一样不移动选择。
        if self.detail_changes_collapsed {
            return true;
        }
        let current = self.detail_selected.filter(|&idx| idx < len);
        let next = match (current, up) {
            (None, _) => 0,
            (Some(0), true) => return false,
            (Some(idx), true) => idx - 1,
            (Some(idx), false) => (idx + 1).min(len - 1),
        };
        self.detail_selected = Some(next);
        self.detail_reveal_selected();
        true
    }

    /// 让详情列表的选中行滚入可见区域（CHANGES 标题固定在列表顶部）。
    pub(super) fn detail_reveal_selected(&mut self) {
        let Some(selected) = self.detail_selected else {
            return;
        };
        if self.detail_changes_collapsed {
            return;
        }
        let area = self.last_list_area;
        let viewport = area.height.saturating_sub(1) as usize;
        if viewport == 0 {
            return;
        }
        if selected < self.detail_scroll {
            self.detail_scroll = selected;
        } else if selected >= self.detail_scroll + viewport {
            self.detail_scroll = selected + 1 - viewport;
        }
        let len = self
            .detail
            .as_ref()
            .map_or(0, |detail| detail.entries.len());
        self.detail_scroll = self.detail_scroll.min(len.saturating_sub(viewport));
    }

    /// 详情文件列表向上滚动 `rows` 行。
    pub(super) fn detail_scroll_up(&mut self, rows: usize) {
        if self.detail_changes_collapsed {
            return;
        }
        self.detail_scroll = self.detail_scroll.saturating_sub(rows);
    }

    /// 详情文件列表向下滚动 `rows` 行。
    pub(super) fn detail_scroll_down(&mut self, rows: usize) {
        if self.detail_changes_collapsed {
            return;
        }
        let len = self
            .detail
            .as_ref()
            .map_or(0, |detail| detail.entries.len());
        let viewport = self.last_list_area.height.saturating_sub(1) as usize;
        let max = len.saturating_sub(viewport);
        self.detail_scroll = (self.detail_scroll + rows).min(max);
    }

    /// 详情文件列表滚动条跳到鼠标所在行。
    pub(super) fn detail_scroll_to_bar_y(&mut self, y: u16) -> bool {
        if self.detail_changes_collapsed {
            return false;
        }
        let len = self
            .detail
            .as_ref()
            .map_or(0, |detail| detail.entries.len());
        let viewport = self.last_list_area.height.saturating_sub(1) as usize;
        let Some(metrics) =
            scrollbar::vertical_metrics(self.last_scrollbar, len, viewport, self.detail_scroll)
        else {
            return false;
        };
        self.detail_scroll = scrollbar::scroll_for_y(metrics, y);
        true
    }

    /// 只读消息区当前可见的内容行数（由上一次渲染的消息框高度决定）。
    pub(super) fn detail_message_viewport(&self) -> usize {
        self.last_input_area.height.saturating_sub(2) as usize
    }

    /// 只读消息区当前的总行数。
    fn detail_message_total(&self) -> usize {
        self.detail
            .as_ref()
            .map_or(0, |detail| detail.message_lines().len())
    }

    /// 在只读消息区上下滚动 `delta` 行，不越过首尾。
    pub fn scroll_detail_message(&mut self, delta: isize) {
        let viewport = self.detail_message_viewport();
        if viewport == 0 {
            return;
        }
        let max = self.detail_message_total().saturating_sub(viewport);
        let current = self.detail_message_scroll as isize;
        self.detail_message_scroll = current.saturating_add(delta).clamp(0, max as isize) as usize;
    }

    /// 只读消息区回到顶部。
    pub fn detail_message_home(&mut self) {
        self.detail_message_scroll = 0;
    }

    /// 只读消息区滚动到底部。
    pub fn detail_message_end(&mut self) {
        let viewport = self.detail_message_viewport();
        let max = self.detail_message_total().saturating_sub(viewport.max(1));
        self.detail_message_scroll = max;
    }

    /// 只读消息区翻页步长。
    pub fn detail_message_page(&self) -> usize {
        self.detail_message_viewport().max(1)
    }
}
