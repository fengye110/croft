//! CHANGES 文件列表的显示方式：平铺（每个文件一行，当前默认）与按目录
//! 嵌套的 tree，以及 tree 行的构建、选中行匹配与目录折叠状态。

use std::collections::BTreeMap;

use super::*;

/// CHANGES 文件列表的显示方式；默认平铺，点击标题行图标或列表焦点按 `t`
/// 在两种方式间切换。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChangesListView {
    /// 平铺：沿用当前顺序，每个文件一行并保留完整路径/目录后缀。
    #[default]
    Flat,
    /// Tree：按路径拆分为目录层级，目录行可折叠/展开，文件缩进显示。
    Tree,
}

/// CHANGES 列表中可被上下移动选中的一行（section 标题不参与选择）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ActiveChangeLine {
    Entry(usize),
    Dir { section: ChangeSection, path: String },
}

/// 路径是否位于目录 `dir` 内（包含目录本身）。条目 path 末尾的 `/` 先去掉。
pub(super) fn path_under_dir(path: &str, dir: &str) -> bool {
    let path = path.trim_end_matches('/');
    let dir = dir.trim_end_matches('/');
    if dir.is_empty() {
        return false;
    }
    path == dir
        || (path.len() > dir.len()
            && path.starts_with(dir)
            && path.as_bytes().get(dir.len()) == Some(&b'/'))
}

/// `path` 的祖先目录（从最外层到直接父目录）；顶层文件没有祖先。
pub(super) fn ancestor_dirs(path: &str) -> Vec<String> {
    let trimmed = path.trim_end_matches('/');
    let parts: Vec<&str> = trimmed
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() <= 1 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(parts.len() - 1);
    let mut cur = String::new();
    for part in &parts[..parts.len() - 1] {
        if !cur.is_empty() {
            cur.push('/');
        }
        cur.push_str(part);
        out.push(cur.clone());
    }
    out
}

/// 条目显示名：去掉末尾 `/` 后取最后一段（tree 模式文件行只显示名字）。
pub(super) fn entry_basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

#[derive(Default)]
struct TreeDir {
    dirs: BTreeMap<String, TreeDir>,
    entries: Vec<usize>,
}

impl TreeDir {
    fn insert(&mut self, idx: usize, components: &[&str]) {
        match components {
            [] | [_] => self.entries.push(idx),
            [name, rest @ ..] => {
                self.dirs
                    .entry((*name).to_string())
                    .or_default()
                    .insert(idx, rest);
            }
        }
    }
}

fn collect_tree_lines(
    section: ChangeSection,
    dir: &TreeDir,
    prefix: &str,
    depth: usize,
    collapsed_dirs: &BTreeSet<(ChangeSection, String)>,
    out: &mut Vec<ListLine>,
) {
    // 目录在前、按名称升序（BTreeMap 顺序）；同一目录内的文件保留输入顺序。
    for (name, child) in &dir.dirs {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let open = !collapsed_dirs.contains(&(section, path.clone()));
        out.push(ListLine::Dir {
            section,
            path: path.clone(),
            name: name.clone(),
            depth,
            open,
        });
        if open {
            collect_tree_lines(section, child, &path, depth + 1, collapsed_dirs, out);
        }
    }
    for &idx in &dir.entries {
        out.push(ListLine::TreeEntry { idx, depth });
    }
}

/// 将一个 section 的条目索引按路径构造成目录树；折叠渲染与 F2/F3 逻辑
/// 顺序共用这一份构建逻辑，保证两者的顺序一致。
fn build_tree(
    entries: &[ChangeEntry],
    indices: impl IntoIterator<Item = usize>,
) -> TreeDir {
    let mut root = TreeDir::default();
    for idx in indices {
        let Some(entry) = entries.get(idx) else {
            continue;
        };
        let trimmed = entry.path.trim_end_matches('/');
        let parts: Vec<&str> = trimmed
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        root.insert(idx, &parts);
    }
    root
}

/// 按当前视图模式把 `indices` 对应的条目排成行：平铺时每个条目一行；
/// tree 时按目录嵌套（目录节点在前，文件按输入顺序）。
pub(super) fn change_list_lines(
    view: ChangesListView,
    section: ChangeSection,
    entries: &[ChangeEntry],
    indices: impl IntoIterator<Item = usize>,
    collapsed_dirs: &BTreeSet<(ChangeSection, String)>,
) -> Vec<ListLine> {
    match view {
        ChangesListView::Flat => indices.into_iter().map(ListLine::Entry).collect(),
        ChangesListView::Tree => {
            let root = build_tree(entries, indices);
            let mut out = Vec::new();
            collect_tree_lines(section, &root, "", 0, collapsed_dirs, &mut out);
            out
        }
    }
}

/// Tree 模式下完整展开（不受目录折叠影响）的深度优先条目索引顺序：目录
/// 按名称升序，同一目录内文件保持输入顺序。用于 F2/F3 与跨文件 hunk 导航，
/// 使“上一个/下一个文件”与 tree 的实际显示顺序一致。
pub(super) fn tree_entry_order(
    entries: &[ChangeEntry],
    indices: impl IntoIterator<Item = usize>,
) -> Vec<usize> {
    let root = build_tree(entries, indices);
    fn collect(dir: &TreeDir, out: &mut Vec<usize>) {
        for child in dir.dirs.values() {
            collect(child, out);
        }
        out.extend(dir.entries.iter().copied());
    }
    let mut out = Vec::new();
    collect(&root, &mut out);
    out
}

/// 行是否匹配当前选中的行（文件或目录）。
pub(super) fn line_matches_active(line: &ListLine, active: &ActiveChangeLine) -> bool {
    match (line, active) {
        (ListLine::Entry(a), ActiveChangeLine::Entry(b)) => a == b,
        (ListLine::TreeEntry { idx, .. }, ActiveChangeLine::Entry(b)) => idx == b,
        (
            ListLine::Dir { section, path, .. },
            ActiveChangeLine::Dir {
                section: wanted_section,
                path: wanted_path,
            },
        ) => section == wanted_section && path == wanted_path,
        _ => false,
    }
}

/// 从一段布局中取出可被上下移动选中的行（不含 section 标题）。
pub(super) fn selectable_lines(lines: &[ListLine]) -> Vec<ListLine> {
    lines
        .iter()
        .filter(|line| !matches!(line, ListLine::Header(_)))
        .cloned()
        .collect()
}

impl SourceControlPanel {
    /// 在平铺与 tree 之间切换 CHANGES 显示方式（标题行图标点击或列表焦点
    /// 按 `t`）。
    pub fn toggle_changes_view(&mut self) {
        let next = match self.changes_view {
            ChangesListView::Flat => ChangesListView::Tree,
            ChangesListView::Tree => ChangesListView::Flat,
        };
        self.set_changes_view(next);
    }

    /// 设置 CHANGES 列表显示方式并保持选区合理：切回平铺时把选中的目录折算
    /// 为该目录下第一个文件；切到 tree 时展开当前选中文件的祖先目录，保证
    /// 它在树中仍可见。
    pub fn set_changes_view(&mut self, view: ChangesListView) {
        if self.changes_view == view {
            return;
        }
        match view {
            ChangesListView::Flat => {
                if let Some((section, dir)) = self.selected_dir.take() {
                    self.selected_change = self
                        .entries
                        .iter()
                        .enumerate()
                        .find(|(_, e)| {
                            e.kind.section() == section && path_under_dir(&e.path, &dir)
                        })
                        .map(|(i, _)| i);
                    if let Some(idx) = self.selected_change {
                        self.multi_selection.clear();
                        self.multi_selection.insert(idx);
                    }
                }
                if let Some(dir) = self.detail_selected_dir.take() {
                    self.detail_selected = self.detail.as_ref().and_then(|detail| {
                        detail
                            .entries
                            .iter()
                            .position(|e| path_under_dir(&e.path, &dir))
                    });
                }
            }
            ChangesListView::Tree => {
                let workspace = self
                    .selected_change
                    .and_then(|idx| self.entries.get(idx))
                    .map(|e| (e.kind.section(), e.path.clone()));
                if let Some((section, path)) = workspace {
                    self.expand_tree_ancestors(section, &path);
                }
                let detail = self
                    .detail
                    .as_ref()
                    .zip(self.detail_selected)
                    .and_then(|(detail, idx)| detail.entries.get(idx))
                    .map(|e| e.path.clone());
                if let Some(path) = detail {
                    self.expand_tree_ancestors(ChangeSection::Changes, &path);
                }
            }
        }
        self.changes_view = view;
        if self.detail.is_some() {
            self.detail_reveal_selected();
        } else {
            self.reveal_selected();
        }
    }

    /// 详情 CHANGES 列表的逻辑文件顺序：tree 模式下按完整展开的目录树
    /// 深度优先顺序，否则沿用 `detail.entries` 原序（供 F2/F3 与跨文件
    /// hunk 导航使用）。
    pub fn logical_detail_entry_order(&self) -> Vec<usize> {
        let Some(detail) = self.detail.as_ref() else {
            return Vec::new();
        };
        let indices: Vec<usize> = (0..detail.entries.len()).collect();
        match self.changes_view {
            ChangesListView::Flat => indices,
            ChangesListView::Tree => tree_entry_order(&detail.entries, indices),
        }
    }

    /// 指定目录行当前是否可见（所在 section / 详情 CHANGES 区域未折叠，且
    /// 目录本身在布局中）。折叠隐藏的行不响应目录键盘操作。
    pub fn dir_visible(&self, section: ChangeSection, path: &str) -> bool {
        if self.detail.is_some() {
            if self.detail_changes_collapsed {
                return false;
            }
            return self.detail_change_lines().iter().any(|line| {
                matches!(line, ListLine::Dir { path: p, .. } if p == path)
            });
        }
        self.list_layout().iter().any(|line| {
            matches!(
                line,
                ListLine::Dir { section: s, path: p, .. } if *s == section && p == path
            )
        })
    }

    /// 展开 `path` 的所有祖先目录，使该条目在 tree 模式下可见。
    pub(super) fn expand_tree_ancestors(&mut self, section: ChangeSection, path: &str) {
        for dir in ancestor_dirs(path) {
            self.collapsed_change_dirs.remove(&(section, dir));
        }
    }

    /// 目录在指定 section 的 tree 中是否折叠。
    pub fn change_dir_collapsed(&self, section: ChangeSection, path: &str) -> bool {
        self.collapsed_change_dirs
            .contains(&(section, path.to_string()))
    }

    /// 选中 tree 模式下的目录行（工作区或历史详情）。
    pub(super) fn select_change_dir(&mut self, section: ChangeSection, path: &str) {
        if self.detail.is_some() {
            self.detail_selected = None;
            self.detail_selected_dir = Some(path.to_string());
        } else {
            self.selected_change = None;
            self.multi_selection.clear();
            self.selected_dir = Some((section, path.to_string()));
        }
    }

    /// 折叠目录；若当前选中的条目/后代目录正位于该目录内，则把选中改为
    /// 该目录行（目录行折叠后仍可见）。
    pub fn collapse_change_dir(&mut self, section: ChangeSection, path: &str) {
        let key = (section, path.to_string());
        if !self.collapsed_change_dirs.insert(key) {
            return;
        }
        self.select_dir_if_hidden(section, path);
    }

    /// 展开目录并保留当前选中行。
    pub fn expand_change_dir(&mut self, section: ChangeSection, path: &str) {
        self.collapsed_change_dirs
            .remove(&(section, path.to_string()));
    }

    /// 切换目录折叠状态（键盘 `Enter` 或鼠标点击目录行）。
    pub fn toggle_change_dir(&mut self, section: ChangeSection, path: &str) {
        if self.change_dir_collapsed(section, path) {
            self.expand_change_dir(section, path);
        } else {
            self.collapse_change_dir(section, path);
        }
    }

    /// 鼠标点击目录行：选中该目录并切换其折叠状态。
    pub fn toggle_change_dir_selected(&mut self, section: ChangeSection, path: &str) {
        self.select_change_dir(section, path);
        self.toggle_change_dir(section, path);
        if self.detail.is_some() {
            self.detail_reveal_selected();
        } else {
            self.reveal_selected();
        }
    }

    /// 折叠目录后，把落在其子树内的选中项改为目录本身（目录行仍可见）。
    fn select_dir_if_hidden(&mut self, section: ChangeSection, dir: &str) {
        if self.detail.is_some() {
            let hidden_entry = self
                .detail_selected
                .and_then(|idx| self.detail.as_ref()?.entries.get(idx))
                .is_some_and(|e| path_under_dir(&e.path, dir));
            let hidden_dir = self
                .detail_selected_dir
                .as_deref()
                .is_some_and(|p| path_under_dir(p, dir));
            if hidden_entry || hidden_dir {
                self.select_change_dir(section, dir);
            }
            return;
        }
        let hidden_entry = self
            .selected_change
            .and_then(|idx| self.entries.get(idx))
            .is_some_and(|e| e.kind.section() == section && path_under_dir(&e.path, dir));
        let hidden_dir = self
            .selected_dir
            .as_ref()
            .is_some_and(|(s, p)| *s == section && path_under_dir(p, dir));
        if hidden_entry || hidden_dir {
            self.select_change_dir(section, dir);
        }
    }
}
