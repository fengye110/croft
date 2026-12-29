//! 汇编编辑视图：解析 `asm` 输出成可编辑面板标签、保存行到指令地址映射、
//! 停止时按 PC 定位当前指令行，以及右键打开当前源码文件的汇编。

use super::*;
use crate::lsp::manager::DocumentLinkItem;

/// 把 Cortex-M3 视图文本（首行 `M3 | ...`）转成编辑区文本：首行改为 ARM
/// 汇编注释 `@ ...`，其余行保持稳定格式供 [`parse_line_addresses`] 解析。
pub(super) fn prepare_disasm_text(result: &str) -> String {
    let mut out = String::with_capacity(result.len() + 2);
    for (i, line) in result.lines().enumerate() {
        if i == 0 && line.starts_with("M3 | ") {
            out.push_str("@ ");
            out.push_str(line);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// 逐行还原指令地址：反汇编行形如 `2002c100:  80b5  push {r7, lr}`，
/// 只有 8 位十六进制地址后紧跟冒号与空白的行才是指令行。
pub(super) fn parse_line_addresses(text: &str) -> Vec<Option<u32>> {
    text.lines().map(disasm_line_address).collect()
}

fn disasm_line_address(line: &str) -> Option<u32> {
    let trimmed = line.trim_start();
    let (addr, rest) = trimmed.split_once(':')?;
    if addr.len() != 8 || !addr.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    u32::from_str_radix(addr, 16).ok()
}

/// 从指令行尾注释 `@ -> 08000000 <inc> sub sp, sp, 0x4` 取出目标地址与
/// `@` 的字符列。仅 8 位十六进制地址且后面紧跟空白/行尾才成立。
fn parse_jump_marker(line: &str) -> Option<(u32, usize)> {
    let marker = line.find("@ -> ")?;
    let rest = &line[marker + 5..];
    if rest.len() < 8 || !rest.as_bytes()[..8].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    if rest.len() > 8 && !rest.as_bytes()[8].is_ascii_whitespace() {
        return None;
    }
    let target = u32::from_str_radix(&rest[..8], 16).ok()?;
    Some((target, line[..marker].chars().count()))
}

/// 把每条指令行尾的 `@ -> <目标地址> ...` 注释变成可点击链接；点击后
/// 由 `open_document_link` 交给 `open_disasm_target` 跳转到目标指令。
fn disasm_jump_links(text: &str) -> Vec<DocumentLinkItem> {
    let mut links = Vec::new();
    for (row, line) in text.lines().enumerate() {
        if disasm_line_address(line).is_none() {
            continue;
        }
        let Some((target, start_col)) = parse_jump_marker(line) else {
            continue;
        };
        links.push(DocumentLinkItem {
            line: row as u32,
            character: start_col as u32,
            end_line: row as u32,
            end_character: line.chars().count() as u32,
            target: format!("croft-disasm:{target:08x}"),
        });
    }
    links
}

/// 目标函数汇编标签的伪路径：`disasm/<start:08x>/<name>.s`。同一函数每次
/// 得到相同路径，可复用已打开的标签，并保持 `.s` 的 ARM 汇编高亮。
fn disasm_function_label(start: u32, function: &str) -> PathBuf {
    let name: String = function
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if name.is_empty() {
        format!("{start:08x}")
    } else {
        name
    };
    PathBuf::from("disasm")
        .join(format!("{start:08x}"))
        .join(format!("{name}.s"))
}

/// 源文件反汇编标签的伪路径：带哈希目录保证不同目录的同名文件不共享标签，
/// 文件扩展名是 `.s`，编辑器据此使用 ARM 汇编语法高亮与标签图标。
fn disasm_label_for_source(path: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.as_os_str().hash(&mut hasher);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| String::from("source"));
    PathBuf::from("disasm")
        .join(format!("{:016x}", hasher.finish()))
        .join(format!("{name}.s"))
}

/// 状态消息展示用的文件名：取不到文件名时退回完整路径。
pub(super) fn display_file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// 两个路径是否指向同一文件：先按字面比较，不同时再按规范化路径比较
/// （兼容相对路径、符号链接以及 DWARF 与编辑器打开路径写法不同的情况）。
fn same_file_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if a.file_name() != b.file_name() {
        return false;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

impl App {
    /// 当前停止帧（优先选中的栈帧，否则栈顶帧）的对应源码位置与 PC 地址。
    pub(super) fn focused_stop_point(
        &self,
    ) -> Option<(Option<(PathBuf, usize)>, Option<u32>)> {
        let session = self.debug.sessions.focused()?;
        if session.phase != crate::dap::session::SessionPhase::Stopped {
            return None;
        }
        let frame = session
            .stack_frames
            .iter()
            .find(|f| Some(f.id) == session.selected_frame)
            .or_else(|| session.stack_frames.first())?;
        Some((
            frame.path.clone().map(|p| (p, frame.line)),
            frame.instruction,
        ))
    }

    /// `path`/`line` 正是当前选中帧的源码位置时，返回该帧的 PC，用于把
    /// 汇编视图的停止行同步到同一帧（点击调用栈切换帧时不拿栈顶 PC）。
    pub(super) fn stop_pc_for_source(&self, path: &Path, line: usize) -> Option<u32> {
        let (source, pc) = self.focused_stop_point()?;
        let (spath, sline) = source?;
        if sline == line && same_file_path(&spath, path) {
            pc
        } else {
            None
        }
    }

    /// 把停止行同步到所有已打开的对应视图：源码路径匹配 `source` 的标签
    /// 标对应源码行，地址表包含 `pc` 的汇编标签标指令行。同一文档的多个
    /// 分屏与对应 C 源码/汇编标签都会带上停止行；不切换活动标签或焦点。
    /// `recenter` 为 true 时把所有匹配视图重新居中到停止行；平时只对刚
    /// 获得停止行的视图居中，已标记的视图保留用户滚动位置。返回是否有变化。
    pub(super) fn sync_stop_lines(
        &mut self,
        source: Option<(&Path, usize)>,
        pc: Option<u32>,
        recenter: bool,
    ) -> bool {
        let mut changed = false;
        for group in self.editor_layout.all_groups_mut(&mut self.editor) {
            for ed in &mut group.editors {
                // diff 与 symbol 局部标签不是文件的完整视图，不跟随调试
                // 停止行（与 find_source_tab 的排除规则一致）。
                let plain_tab = ed.diff.is_none() && ed.symbol_view.is_none();
                let target = ed.path.as_ref().and_then(|path| {
                    if !plain_tab {
                        return None;
                    }
                    if let Some((spath, line)) = source
                        && same_file_path(path, spath)
                    {
                        return Some((path.clone(), line));
                    }
                    let addresses = self.debug.disasm_views.get(path)?;
                    let pc = pc?;
                    let line0 = addresses
                        .iter()
                        .position(|address| *address == Some(pc))
                        .or_else(|| {
                            addresses
                                .iter()
                                .position(|address| *address == Some(pc & !1))
                        })?;
                    Some((path.clone(), line0 + 1))
                });
                let moved = ed.stop_line != target;
                if moved {
                    ed.stop_line = target.clone();
                    changed = true;
                }
                if let Some((_, line)) = target
                    && (moved || recenter)
                {
                    ed.cursor_col = 0;
                    ed.goto_line_centered(line.saturating_sub(1));
                    if recenter {
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// 活动编辑标签是否为汇编视图。
    pub(super) fn active_is_disasm(&self) -> bool {
        self.editor
            .path
            .as_ref()
            .is_some_and(|path| self.debug.disasm_views.contains_key(path))
    }

    /// 当前编辑器里显示的 C 源码路径：活动源码标签、活动汇编视图对应的
    /// 源码，或分屏/标签栏中现存的普通源码。用于判断停止位置是否跨源。
    fn current_source_path(&self) -> Option<PathBuf> {
        if let Some(path) = self.editor.path.as_ref() {
            if self.debug.disasm_views.contains_key(path) {
                if let Some(source) = self.debug.disasm_sources.get(path) {
                    return Some(source.clone());
                }
            } else if self.editor.diff.is_none()
                && self.editor.symbol_view.is_none()
                && !self.editor.read_only
            {
                return Some(path.clone());
            }
        }
        // 活动分屏里其他普通源码标签（单分屏多标签场景）。
        for ed in &self.editor.editors {
            if ed.diff.is_none()
                && ed.symbol_view.is_none()
                && !ed.read_only
                && let Some(path) = ed.path.as_ref()
                && !self.debug.disasm_views.contains_key(path)
            {
                return Some(path.clone());
            }
        }
        // 其他分屏当前活动标签是普通源码。
        for group in self.editor_layout.inactive_groups() {
            if let Some(path) = group.path.as_ref()
                && group.diff.is_none()
                && group.symbol_view.is_none()
                && !group.read_only
                && !self.debug.disasm_views.contains_key(path)
            {
                return Some(path.clone());
            }
        }
        // 其他分屏标签栏里任意普通源码。
        for group in self.editor_layout.inactive_groups() {
            for ed in &group.editors {
                if ed.diff.is_none()
                    && ed.symbol_view.is_none()
                    && !ed.read_only
                    && let Some(path) = ed.path.as_ref()
                    && !self.debug.disasm_views.contains_key(path)
                {
                    return Some(path.clone());
                }
            }
        }
        None
    }

    /// 目标停止源码是否与当前显示的源码不同（没有当前源码也算不同）。
    pub(super) fn stop_source_differs(&self, source: &Path) -> bool {
        self.current_source_path()
            .is_none_or(|current| !same_file_path(&current, source))
    }

    /// 当前编辑器分屏中是否有打开的任意汇编视图标签。
    pub(super) fn has_open_disasm_view(&self) -> bool {
        self.editor_layout.all_groups(&self.editor).any(|group| {
            group.editors.iter().any(|ed| {
                ed.path
                    .as_ref()
                    .is_some_and(|path| self.debug.disasm_views.contains_key(path))
            })
        })
    }

    /// 当前聚焦调试会话是否为内置 Cortex-M3 适配器。
    pub(super) fn focused_is_cortex_m3(&self) -> bool {
        self.debug
            .sessions
            .focused()
            .is_some_and(|session| session.is_cortex_m3())
    }

    /// 停止跨源时是否应同步已打开的汇编视图：只有 Cortex-M3 会话打开的
    /// 汇编才对应其 PC 与源码；普通 GDB/C 调试结束后残留的旧汇编标签不能
    /// 参与跨源切换。
    pub(super) fn can_sync_stop_disasm(&self) -> bool {
        self.focused_is_cortex_m3() && self.has_open_disasm_view()
    }

    fn group_shows_plain_source(&self, group: &EditorTabs) -> bool {
        let Some(path) = group.path.as_ref() else {
            return false;
        };
        !self.debug.disasm_views.contains_key(path)
            && group.diff.is_none()
            && group.symbol_view.is_none()
            && !group.read_only
    }

    fn group_has_plain_source(&self, group: &EditorTabs) -> bool {
        group.editors.iter().any(|ed| {
            ed.diff.is_none()
                && ed.symbol_view.is_none()
                && !ed.read_only
                && ed.path
                    .as_ref()
                    .is_some_and(|path| !self.debug.disasm_views.contains_key(path))
        })
    }

    /// 当前活动分屏里是否有普通源码标签（不要求它是活动标签）。
    pub(super) fn active_group_has_plain_source(&self) -> bool {
        self.group_has_plain_source(&self.editor)
    }

    /// 非活动分屏里承载普通源码的组，优先当前正显示普通源码的组。
    pub(super) fn find_plain_source_group(&self) -> Option<usize> {
        let mut fallback = None;
        for dfs in 0..self.editor_layout.leaf_count() {
            let Some(group) = self.editor_layout.group_ref_at_dfs(dfs) else {
                continue;
            };
            if !self.group_has_plain_source(group) {
                continue;
            }
            if self.group_shows_plain_source(group) {
                return Some(dfs);
            }
            if fallback.is_none() {
                fallback = Some(dfs);
            }
        }
        fallback
    }

    /// 找到已打开 `label` 所在分屏与标签下标；活动分屏返回其
    /// `active_dfs_index()`。优先当前分屏及活动标签正好是 `label` 的分屏。
    fn find_tab_location(&self, label: &Path) -> Option<(usize, usize)> {
        let active_dfs = self.editor_layout.active_dfs_index();
        if let Some(idx) = self.editor.find_tab_with_path(label) {
            return Some((active_dfs, idx));
        }
        let mut fallback = None;
        for dfs in 0..self.editor_layout.leaf_count() {
            let Some(group) = self.editor_layout.group_ref_at_dfs(dfs) else {
                continue;
            };
            let Some(idx) = group.find_tab_with_path(label) else {
                continue;
            };
            if group.path.as_deref() == Some(label) {
                return Some((dfs, idx));
            }
            if fallback.is_none() {
                fallback = Some((dfs, idx));
            }
        }
        fallback
    }

    /// 切换活动编辑器分屏但不抢占键盘焦点所在 pane（用于调试停止时更新
    /// 编辑器标签，保持 Run/Debug 侧栏的键盘操作）。
    fn refocus_group_keep_pane(&mut self, dfs: usize) -> bool {
        if dfs == self.editor_layout.active_dfs_index() {
            return true;
        }
        if self.editor_layout.group_ref_at_dfs(dfs).is_none() {
            return false;
        }
        self.leave_editor_tab(true);
        let current = std::mem::take(&mut self.editor);
        self.editor = self.editor_layout.refocus_to_dfs(current, dfs);
        self.sync_symbol_views();
        self.sync_focus_flags();
        self.sync_open_file_poll_mtime();
        if self.vim.enabled && !self.editor.commit_graph_view {
            self.vim_normalize_for_current_view();
        }
        self.settle_text_editor_transients_for_graph();
        true
    }

    /// 优先选取承载汇编视图的分屏：活动分屏正显示汇编时用它，否则找
    /// 非活动分屏里当前显示汇编或包含汇编标签的组。
    fn primary_disasm_group(&self) -> Option<usize> {
        let active_dfs = self.editor_layout.active_dfs_index();
        if self.active_is_disasm() {
            return Some(active_dfs);
        }
        let mut any_group = None;
        for dfs in 0..self.editor_layout.leaf_count() {
            let Some(group) = self.editor_layout.group_ref_at_dfs(dfs) else {
                continue;
            };
            let has = group.editors.iter().any(|ed| {
                ed.path
                    .as_ref()
                    .is_some_and(|path| self.debug.disasm_views.contains_key(path))
            });
            if !has {
                continue;
            }
            if group
                .path
                .as_ref()
                .is_some_and(|path| self.debug.disasm_views.contains_key(path))
            {
                return Some(dfs);
            }
            if any_group.is_none() {
                any_group = Some(dfs);
            }
        }
        any_group.or_else(|| {
            self.editor
                .editors
                .iter()
                .any(|ed| {
                    ed.path
                        .as_ref()
                        .is_some_and(|path| self.debug.disasm_views.contains_key(path))
                })
                .then_some(active_dfs)
        })
    }

    fn disasm_label_has_address(&self, label: &Path, pc: Option<u32>) -> bool {
        let Some(addresses) = self.debug.disasm_views.get(label) else {
            return false;
        };
        match pc {
            Some(pc) => {
                let pc = pc & !1;
                addresses
                    .iter()
                    .any(|addr| addr.is_some_and(|addr| addr & !1 == pc))
            }
            None => true,
        }
    }

    /// 打开或刷新汇编编辑标签。`label` 是用于标题与高亮的伪路径，`text`
    /// 是反汇编文本（可含 `M3 | asm ...` 头行）。
    pub(in crate::app) fn open_disasm_view(&mut self, label: PathBuf, text: &str) {
        self.open_disasm_view_with(label, text, false, true);
    }

    /// 以 `:vsp` 一样的效果在右侧新分屏打开只读汇编视图：原分屏保留
    /// C 源码；该汇编标签已打开时聚焦并原地刷新，不重复分屏。
    pub(in crate::app) fn open_disasm_view_split(&mut self, label: PathBuf, text: &str) {
        if self.editor.find_tab_with_path(&label).is_some() {
            self.open_disasm_view_with(label, text, false, true);
            return;
        }
        if let Some(dfs) = (0..self.editor_layout.leaf_count()).find(|&dfs| {
            self.editor_layout
                .group_ref_at_dfs(dfs)
                .is_some_and(|group| group.find_tab_with_path(&label).is_some())
        }) {
            self.refocus_editor_group(dfs);
            self.open_disasm_view_with(label, text, false, true);
            return;
        }
        self.open_disasm_view_with(label, text, true, true);
    }

    /// 在当前活动分屏里打开/刷新汇编标签，但不抢占键盘焦点所在 pane。
    fn open_disasm_view_keep_focus(&mut self, label: PathBuf, text: &str) {
        self.open_disasm_view_with(label, text, false, false);
    }

    fn open_disasm_view_with(&mut self, label: PathBuf, text: &str, split: bool, focus: bool) {
        let display = prepare_disasm_text(text);
        let mut addresses = parse_line_addresses(&display);
        if split {
            // `:vsp` 一样：在右侧新建只包含汇编视图的编辑器分屏，触发
            // Open Assembly 的 C 源码留在原分屏。
            let mut group = EditorTabs::default();
            if group.open_read_only_buffer(&label, &display).is_err() {
                self.status = format!("Could not open assembly {}", label.display());
                return;
            }
            let existing = std::mem::replace(&mut self.editor, group);
            self.editor_layout.split_active(
                existing,
                crate::app::editor_layout::SplitDir::Horizontal,
                true,
            );
            if focus {
                self.focus_pane(Pane::Editor);
            }
        } else if self.editor.open_read_only_buffer(&label, &display).is_err() {
            self.status = format!("Could not open assembly {}", label.display());
            return;
        }
        while addresses.len() < self.editor.lines.len() {
            addresses.push(None);
        }
        self.debug.disasm_views.insert(label.clone(), addresses);
        // 行尾 `@ -> 地址 <函数> 指令` 变成可点击链接（分屏经
        // `sync_split_from` 复制同样链接）。
        let links = disasm_jump_links(&display);
        self.editor.apply_document_links(label, links);
        self.debug.revealed_stop = None;
        self.message_card = None;
        self.settle_breakpoint_state();
        self.editor.cursor_col = 0;
        if focus {
            self.focus_pane(Pane::Editor);
        }
        // 停止中打开汇编：按当前 PC 同步汇编与对应 C 源码的停止行；不在
        // 调试中时才清空旧的停止行。
        if !self.reveal_disasm_stop() {
            self.clear_all_stop_lines();
        }
    }

    /// 记录汇编伪路径标签对应的 C 源码文件，供跳转时判断是否同源。
    fn record_disasm_source(&mut self, label: &Path, source: &Path) {
        self.debug
            .disasm_sources
            .insert(label.to_path_buf(), source.to_path_buf());
    }

    /// 取消在途的停止同步源码反汇编请求，响应到达时忽略。
    pub(super) fn cancel_pending_stop_disasm(&mut self) {
        if let Some(pending) = self.debug.pending_stop_disasm.take() {
            self.debug.stale_source_jumps.insert(pending.request_seq);
        }
    }

    /// 取消当前在途的汇编跳转请求：源码跳转请求序号记入 stale，响应到达
    /// 时忽略；同时丢弃尚未返回的地址解析请求与停止同步请求。
    fn cancel_pending_disasm_jump(&mut self) {
        if let Some(pending) = self.debug.pending_source_jump.take() {
            self.debug.stale_source_jumps.insert(pending.request_seq);
        }
        self.debug.jump_address_seq = None;
        self.cancel_pending_stop_disasm();
    }

    /// 调试停止或会话结束时清空全部在途汇编跳转请求状态。
    pub(super) fn clear_disasm_jump_requests(&mut self) {
        self.debug.pending_source_jump = None;
        self.debug.pending_stop_disasm = None;
        self.debug.stale_source_jumps.clear();
        self.debug.jump_address_seq = None;
    }

    /// 控制台 `asm` 命令的视图结果：打开到编辑面板，而不是弹出独占窗口
    /// 的 Cortex-M3 消息卡片。
    pub(super) fn open_m3_asm_result(&mut self, expression: &str, result: &str) {
        let source = expression
            .trim_start()
            .strip_prefix("asm")
            .map(str::trim_start)
            .and_then(|rest| {
                rest.strip_prefix("file")
                    .filter(|after| {
                        after.is_empty() || after.chars().next().is_some_and(char::is_whitespace)
                    })
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
            })
            .map(PathBuf::from);
        let label = source
            .as_deref()
            .map(disasm_label_for_source)
            .unwrap_or_else(|| PathBuf::from("asm.s"));
        self.open_disasm_view(label.clone(), result);
        if let Some(source) = source {
            self.record_disasm_source(&label, &source);
        }
        self.status = format!("Opened assembly: {expression}");
    }

    /// 右键 “Open Assembly”：向当前 Cortex-M3 会话请求 `path` 的源码反汇编。
    pub(in crate::app) fn open_source_disasm(&mut self, path: &Path) {
        let name = display_file_name(path);
        self.cancel_pending_disasm_jump();
        let Some(session) = self.debug.sessions.focused_mut() else {
            self.status = format!("Open Assembly: no debug session for {name}");
            return;
        };
        if !session.is_cortex_m3() {
            self.status = String::from("Open Assembly is only available for Cortex-M3 debugging");
            return;
        }
        if session.disassemble_source(path).is_some() {
            self.status = format!("Loading assembly for {name}...");
        } else {
            self.status = format!("Could not request assembly for {name}");
        }
    }

    /// `croft/disassembleSource` 返回后以 `:vsp` 效果分屏打开对应的汇编
    /// 标签（C 源码保留在原分屏，右侧显示汇编）。
    pub(in crate::app) fn open_source_disasm_result(&mut self, path: &Path, text: &str) {
        let label = disasm_label_for_source(path);
        self.open_disasm_view_split(label.clone(), text);
        if self.debug.disasm_views.contains_key(&label) {
            self.record_disasm_source(&label, path);
        }
        let name = display_file_name(path);
        self.status = format!("Opened assembly for {name}");
    }

    /// 打开（复用已打开标签）并聚焦 `path`，把光标放到 1-based `line` 并
    /// 居中。返回是否成功。
    fn open_source_location(&mut self, path: &Path, line: usize) -> bool {
        let row = line.saturating_sub(1);
        if let Some(idx) = self.editor.find_source_tab(path) {
            if !self.activate_editor_tab(idx) {
                return false;
            }
        } else if let Some((dfs, idx)) = (0..self.editor_layout.leaf_count()).find_map(|dfs| {
            self.editor_layout
                .group_ref_at_dfs(dfs)?
                .find_source_tab(path)
                .map(|idx| (dfs, idx))
        }) {
            self.refocus_editor_group(dfs);
            if !self.activate_editor_tab(idx) {
                return false;
            }
        } else if let Err(e) = self.open_at(path, row, 0) {
            self.status = format!("Open failed: {e}");
            return false;
        }
        // 先把当前停止行写到新打开/切换到的源码标签（`poll_dap` 的每帧
        // 同步不会再把光标拉回停止行），再定位到目标源码行。
        if let Some((source, pc)) = self.focused_stop_point() {
            let source_ref = source.as_ref().map(|(p, l)| (p.as_path(), *l));
            self.sync_stop_lines(source_ref, pc, false);
        }
        self.place_caret_at(row, 0);
        true
    }

    /// 把目标 C 源码打开并切换到合适的源码分屏：优先已打开该源码的
    /// 标签组，其次非活动分屏中的普通源码组，最后（只有当前汇编分屏时）
    /// 在左侧新建源码分屏、保留右侧汇编分屏。返回是否成功。
    fn open_jump_source_panel(&mut self, path: &Path, line: usize) -> bool {
        let opened = self.editor.find_source_tab(path).is_some()
            || self
                .editor_layout
                .inactive_groups()
                .any(|group| group.find_source_tab(path).is_some());
        if opened {
            return self.open_source_location(path, line);
        }
        if !path.is_file() {
            // 目标源码未打开且磁盘上不可读：不拆空白分屏，交给调用方回退
            // 到目标函数的只读汇编标签。
            self.status = format!("Open failed: {}", path.display());
            return false;
        }
        let mut source_dfs = None;
        let mut fallback_dfs = None;
        for dfs in 0..self.editor_layout.leaf_count() {
            let Some(group) = self.editor_layout.group_ref_at_dfs(dfs) else {
                continue;
            };
            if fallback_dfs.is_none() {
                fallback_dfs = Some(dfs);
            }
            let has_source = group.editors.iter().any(|ed| {
                ed.diff.is_none()
                    && ed.symbol_view.is_none()
                    && !ed.read_only
                    && ed.path.as_ref().is_some_and(|p| {
                        !self.debug.disasm_views.contains_key(p)
                    })
            });
            if has_source {
                source_dfs = Some(dfs);
                break;
            }
        }
        if let Some(dfs) = source_dfs.or(fallback_dfs) {
            self.refocus_editor_group(dfs);
            return self.open_source_location(path, line);
        }
        let existing = std::mem::replace(&mut self.editor, EditorTabs::default());
        self.editor_layout.split_active(
            existing,
            crate::app::editor_layout::SplitDir::Horizontal,
            false,
        );
        self.focus_pane(Pane::Editor);
        self.open_source_location(path, line)
    }

    /// 若 `label` 已打开且地址表包含 `address`，定位到目标指令行，并把
    /// 该标签所在分屏/标签设为当前显示（其他分屏不切换最终焦点，由调用方
    /// 随后切到目标 C 源码）。返回是否定位成功。
    fn show_disasm_in_open_tab(&mut self, label: &Path, address: u32) -> bool {
        let address = address & !1;
        let Some(addresses) = self.debug.disasm_views.get(label) else {
            return false;
        };
        let Some(line0) = addresses
            .iter()
            .position(|a| *a == Some(address))
            .or_else(|| {
                addresses
                    .iter()
                    .position(|a| a.is_some_and(|a| a & !1 == address))
            })
        else {
            return false;
        };
        let current_idx = self.editor.find_tab_with_path(label);
        let target = if let Some(idx) = current_idx {
            Some((None, idx))
        } else {
            (0..self.editor_layout.leaf_count()).find_map(|dfs| {
                let group = self.editor_layout.group_ref_at_dfs(dfs)?;
                group
                    .find_tab_with_path(label)
                    .map(|idx| (Some(dfs), idx))
            })
        };
        let Some((dfs, idx)) = target else {
            return false;
        };
        if let Some(dfs) = dfs {
            self.refocus_editor_group(dfs);
        }
        if !self.activate_editor_tab(idx) {
            return false;
        }
        for group in self.editor_layout.all_groups_mut(&mut self.editor) {
            for ed in &mut group.editors {
                if ed.path.as_deref() == Some(label) {
                    ed.clear_selection();
                    ed.collapse_carets();
                    ed.cursor_col = 0;
                    ed.goto_line_centered(line0);
                }
            }
        }
        self.focus_pane(Pane::Editor);
        true
    }

    /// `croft/disassembleAddress` 返回后处理跳转目标：目标有源码位置时
    /// 打开并切换到对应 C 源码，同时请求/定位该源码对应的汇编；无源码
    /// 位置时退回打开目标函数的只读汇编标签。
    pub(super) fn open_jump_target_result(
        &mut self,
        address: u32,
        start: u32,
        function: &str,
        text: &str,
        source: Option<(PathBuf, usize)>,
    ) {
        let address = address & !1;
        if let Some((path, line)) = source {
            // 目标属于当前活动汇编标签对应的 C 源码：同源跳转只定位当前
            // 汇编标签，不切换 C 源码或重新分屏；`asm` 片段/函数标签没有
            // 源映射，按跨源码流程处理。
            let current = self.editor.path.clone();
            let same_source = current.as_ref().is_some_and(|current| {
                self.debug
                    .disasm_sources
                    .get(current)
                    .is_some_and(|src| same_file_path(src, &path))
                    && self
                        .debug
                        .disasm_views
                        .get(current)
                        .is_some_and(|addrs| addrs.contains(&Some(address)))
            });
            if same_source && self.locate_disasm_address(address) {
                return;
            }
            let label = disasm_label_for_source(&path);
            if self.show_disasm_in_open_tab(&label, address) {
                if self.open_jump_source_panel(&path, line) {
                    self.status = format!("Jumped to {address:#010x}");
                } else {
                    let func_label = disasm_function_label(start, function);
                    self.record_disasm_source(&func_label, &path);
                    self.open_address_disasm_result(address, start, function, text);
                    // 回退定位函数汇编会把状态写成 Jumped to...，这里保留
                    // 源码打开失败提示。
                    self.status = format!("Could not open source for {address:#010x}");
                }
                return;
            }
            let requested = self
                .debug
                .sessions
                .focused_mut()
                .filter(|session| session.is_cortex_m3())
                .and_then(|session| session.disassemble_source(&path));
            if let Some(request_seq) = requested {
                self.cancel_pending_disasm_jump();
                self.debug.pending_source_jump = Some(PendingSourceJump {
                    request_seq,
                    source: path,
                    line,
                    address,
                    fallback: (start, function.to_owned(), text.to_owned()),
                });
                self.status = format!("Loading assembly at {address:#010x}...");
                return;
            }
            // 无法请求源码汇编时仍尝试切换到 C 源码，并退回目标函数只读
            // 汇编标签。
            let switched = self.open_jump_source_panel(&path, line);
            let func_label = disasm_function_label(start, function);
            self.record_disasm_source(&func_label, &path);
            self.open_address_disasm_result(address, start, function, text);
            if !switched {
                self.status = format!("Could not open source for {address:#010x}");
            }
            return;
        }
        self.open_address_disasm_result(address, start, function, text);
    }

    /// 跳转目标 C 源码的 `croft/disassembleSource` 响应到达：先在当前
    /// 汇编分屏打开并定位该源码对应的只读汇编，再把目标 C 源码打开/切换
    /// 到旁边的源码分屏并定位目标指令对应的源码行。
    pub(super) fn open_jump_source_disasm_result(
        &mut self,
        pending: PendingSourceJump,
        text: &str,
    ) {
        let address = pending.address & !1;
        let label = disasm_label_for_source(&pending.source);
        let exists = self.editor.find_tab_with_path(&label).is_some()
            || self
                .editor_layout
                .inactive_groups()
                .any(|group| group.find_tab_with_path(&label).is_some());
        if exists {
            // 已打开的源码汇编标签（可能在当前组或其他分屏）：刷新并
            // 定位，不新增重复标签。
            self.open_disasm_view_split(label.clone(), text);
        } else {
            // 当前汇编分屏原地切换到目标源码的汇编标签；随后源码会打开
            // 在旁边的分屏，而不是再拆出第三个窗格。
            self.open_disasm_view(label.clone(), text);
        }
        self.record_disasm_source(&label, &pending.source);
        let located = self.locate_disasm_address(address);
        if self.open_jump_source_panel(&pending.source, pending.line) {
            self.status = if located {
                format!("Jumped to {address:#010x}")
            } else {
                format!("Opened assembly at {address:#010x}")
            };
            return;
        }
        let func_label = disasm_function_label(pending.fallback.0, &pending.fallback.1);
        self.record_disasm_source(&func_label, &pending.source);
        self.open_address_disasm_result(
            address,
            pending.fallback.0,
            &pending.fallback.1,
            &pending.fallback.2,
        );
        // 回退定位函数汇编会把状态写成 Jumped to...，这里保留源码打开失败
        // 提示（与目标地址无会话/源码路径分支一致）。
        self.status = format!("Could not open source for {address:#010x}");
    }

    /// 跳转目标源码汇编请求失败：回退打开目标函数的只读汇编标签。
    pub(super) fn open_jump_source_disasm_failed(
        &mut self,
        pending: PendingSourceJump,
        error: &str,
    ) {
        let func_label = disasm_function_label(pending.fallback.0, &pending.fallback.1);
        self.record_disasm_source(&func_label, &pending.source);
        self.open_address_disasm_result(
            pending.address & !1,
            pending.fallback.0,
            &pending.fallback.1,
            &pending.fallback.2,
        );
        let name = display_file_name(&pending.source);
        self.status = format!("Cannot disassemble {name}: {error}");
    }

    /// 调试停止/调用栈帧切换导致源码变化时：打开并切换目标 C 源码；若
    /// 编辑器打开了汇编视图，同时把汇编视图切到目标源码对应的汇编并定位
    /// 停止 PC。`keep_disasm_active` 只用于同步命中已打开标签的立即路径：
    /// 原活动是汇编则保持目标汇编活动，便于继续按指令粒度 F10/F11；异步
    /// 请求的响应由 [`Self::apply_stop_source_disasm`] 按到达时的活动视图
    /// 决定最终焦点，不沿用发起时的焦点状态。
    pub(super) fn sync_stop_disasm_source(
        &mut self,
        source: &Path,
        line: usize,
        pc: Option<u32>,
        keep_disasm_active: bool,
    ) {
        if !self.focused_is_cortex_m3() {
            self.reveal_debug_location(source, line);
            return;
        }
        self.switch_stop_source_disasm(source, line, pc, keep_disasm_active);
    }

    /// [`Self::sync_stop_disasm_source`] 的 Cortex-M3 切换实现；拆分后单元
    /// 测试可直接覆盖无会话下的立即标签切换路径。
    fn switch_stop_source_disasm(
        &mut self,
        source: &Path,
        line: usize,
        pc: Option<u32>,
        keep_disasm_active: bool,
    ) {
        self.cancel_pending_disasm_jump();
        let was_asm = keep_disasm_active && self.active_is_disasm();
        let previous_asm = if was_asm {
            self.editor.path.clone()
        } else {
            None
        };
        // 先把目标源码打开/切换到合适分屏，不抢占 Run/Debug 侧栏焦点。
        self.reveal_debug_location(source, line);
        if !self.has_open_disasm_view() {
            return;
        }
        if was_asm {
            // 回到原汇编分屏；源码分屏已切到目标源码，两边同时可见。
            let restored = previous_asm
                .as_deref()
                .and_then(|label| self.find_tab_location(label))
                .is_some_and(|(dfs, idx)| {
                    self.refocus_group_keep_pane(dfs) && self.editor.select(idx)
                });
            if !restored && let Some(dfs) = self.primary_disasm_group() {
                self.refocus_group_keep_pane(dfs);
            }
        }
        let label = disasm_label_for_source(source);
        if self.disasm_label_has_address(&label, pc)
            && let Some((dfs, idx)) = self.find_tab_location(&label)
        {
            // 目标源码汇编已打开且包含停止 PC：直接激活该标签并同步停止行。
            self.refocus_group_keep_pane(dfs);
            self.editor.select(idx);
            self.sync_stop_lines(Some((source, line)), pc, true);
            if !was_asm {
                // 更新完旁侧汇编后恢复目标源码为活动标签。
                self.reveal_debug_location(source, line);
            }
            self.debug.revealed_stop = Some((source.to_path_buf(), line));
            return;
        }
        // 目标源码汇编尚未打开：向 Cortex-M3 会话请求该源码的整文件反汇编。
        let requested = self
            .debug
            .sessions
            .focused_mut()
            .and_then(|session| session.disassemble_source(source));
        if let Some(request_seq) = requested {
            self.debug.pending_stop_disasm = Some(PendingStopDisasm {
                request_seq,
                source: source.to_path_buf(),
                pc,
            });
        } else {
            let name = display_file_name(source);
            self.status = format!("Could not request assembly for {name}");
        }
    }

    /// 停止跨源码同步的 `croft/disassembleSource` 响应到达：在当前/旁侧
    /// 汇编分屏打开并定位目标源码汇编，并按响应到达时的活动视图决定保持
    /// 汇编还是切回源码（用户在请求在途时切到源码分屏则不再抢回焦点）。
    pub(super) fn apply_stop_source_disasm(
        &mut self,
        pending: PendingStopDisasm,
        text: &str,
    ) {
        let Some((current_source, current_pc)) = self.focused_stop_point() else {
            return;
        };
        let Some((current_path, current_line)) = current_source else {
            return;
        };
        if !same_file_path(&current_path, &pending.source) || !self.has_open_disasm_view() {
            return;
        }
        let label = disasm_label_for_source(&current_path);
        // 以响应到达时的活动视图为准：请求在途期间用户若已切回源码分屏，
        // 更新旁侧汇编后应保持源码活动，不能按发起时的状态把焦点抢回汇编。
        let keep_disasm_active = self.active_is_disasm();
        let dest_dfs = if let Some((dfs, _)) = self.find_tab_location(&label) {
            Some(dfs)
        } else if keep_disasm_active {
            Some(self.editor_layout.active_dfs_index())
        } else {
            self.primary_disasm_group()
        };
        let Some(dest_dfs) = dest_dfs else {
            return;
        };
        self.refocus_group_keep_pane(dest_dfs);
        self.open_disasm_view_keep_focus(label.clone(), text);
        if self.debug.disasm_views.contains_key(&label) {
            self.record_disasm_source(&label, &current_path);
        }
        let pc = current_pc.or(pending.pc);
        if keep_disasm_active {
            self.sync_stop_lines(
                Some((current_path.as_path(), current_line)),
                pc,
                true,
            );
        } else {
            self.reveal_debug_location(&current_path, current_line);
        }
        self.debug.revealed_stop = Some((current_path, current_line));
    }

    /// 停止跨源码同步的源码反汇编请求失败：保留已切换的源码，并报告错误。
    pub(super) fn stop_source_disasm_failed(
        &mut self,
        pending: PendingStopDisasm,
        error: &str,
    ) {
        let name = display_file_name(&pending.source);
        self.status = format!("Cannot disassemble {name}: {error}");
        if let Some((Some((path, line)), pc)) = self.focused_stop_point()
            && same_file_path(&path, &pending.source)
        {
            self.sync_stop_lines(Some((path.as_path(), line)), pc.or(pending.pc), false);
            self.debug.revealed_stop = Some((path, line));
        }
    }

    /// 在当前活动汇编标签里按指令地址定位目标行并居中；返回是否找到。
    pub(super) fn locate_disasm_address(&mut self, address: u32) -> bool {
        let address = address & !1;
        let Some(path) = self.editor.path.clone() else {
            return false;
        };
        let Some(addresses) = self.debug.disasm_views.get(&path) else {
            return false;
        };
        let Some(line0) = addresses.iter().position(|a| *a == Some(address)) else {
            return false;
        };
        self.editor.clear_selection();
        self.editor.collapse_carets();
        self.editor.cursor_col = 0;
        self.editor.goto_line_centered(line0);
        self.focus_pane(Pane::Editor);
        self.status = format!("Jumped to {address:#010x}");
        true
    }

    /// 汇编视图里点击跳转目的地：先定位当前标签内已有目标；有 Cortex-M3
    /// 会话时再解析目标地址的源码位置，由 [`Self::open_jump_target_result`]
    /// 决定同源定位或跨源码打开 C 源码与对应汇编。无会话/非 Cortex-M3
    /// 时才退回为切换到当前组里其他已打开的汇编标签。
    pub(in crate::app) fn open_disasm_target(&mut self, address: u32) {
        let address = address & !1;
        let located = self.locate_disasm_address(address);
        self.cancel_pending_disasm_jump();
        let requested = self
            .debug
            .sessions
            .focused_mut()
            .filter(|session| session.is_cortex_m3())
            .and_then(|session| session.disassemble_address(address));
        if let Some(request_seq) = requested {
            self.debug.jump_address_seq = Some(request_seq);
            if !located {
                self.status = format!("Loading assembly at {address:#010x}...");
            }
            return;
        }
        if located {
            return;
        }
        let open_tabs: Vec<PathBuf> = self
            .editor
            .iter_tabs()
            .filter_map(|e| e.path.clone())
            .collect();
        if let Some(path) = open_tabs.into_iter().find(|p| {
            self.debug
                .disasm_views
                .get(p)
                .is_some_and(|addrs| addrs.contains(&Some(address)))
        }) && let Some(idx) = self.editor.find_any_tab_with_path(&path)
            && self.activate_editor_tab(idx)
            && self.locate_disasm_address(address)
        {
            return;
        }
        let Some(session) = self.debug.sessions.focused_mut() else {
            self.status = format!("No debug session for {address:#010x}");
            return;
        };
        if !session.is_cortex_m3() {
            self.status = String::from("Assembly jump is only available for Cortex-M3 debugging");
            return;
        }
        // Cortex-M3 会话存在但 `croft/disassembleAddress` 请求发送失败。
        self.status = format!("Could not request assembly at {address:#010x}");
    }

    /// `croft/disassembleAddress` 返回后打开目标函数汇编标签并定位到
    /// 被点击的目标地址；同一函数标签已打开时直接切过去。
    pub(super) fn open_address_disasm_result(
        &mut self,
        address: u32,
        start: u32,
        function: &str,
        text: &str,
    ) {
        let label = disasm_function_label(start, function);
        let existing = self
            .editor
            .find_any_tab_with_path(&label)
            .map(|idx| (None, idx))
            .or_else(|| {
                (0..self.editor_layout.leaf_count()).find_map(|dfs| {
                    let group = self.editor_layout.group_ref_at_dfs(dfs)?;
                    group
                        .find_any_tab_with_path(&label)
                        .map(|idx| (Some(dfs), idx))
                })
            });
        if let Some((dfs, idx)) = existing {
            if let Some(dfs) = dfs {
                self.refocus_editor_group(dfs);
            }
            if self.activate_editor_tab(idx) {
                self.locate_disasm_address(address);
            } else {
                self.status = format!("Could not focus assembly at {address:#010x}");
            }
            return;
        }
        self.open_disasm_view(label, text);
        if self.locate_disasm_address(address) {
            return;
        }
        self.status = format!("Opened assembly at {start:#010x}");
    }

    /// 若活动标签是汇编视图，按当前停止帧的 PC 地址定位指令行（1-based 行号
    /// 交给停止行箭头），并把停止行同步到对应的 C 源码标签与其他分屏；不
    /// 切换活动标签或焦点。返回是否改动了视图；调用方在活动标签为汇编视图
    /// 时不应再自动切到 C 源码标签。
    pub(super) fn reveal_disasm_stop(&mut self) -> bool {
        let Some((source, pc)) = self.focused_stop_point() else {
            return false;
        };
        let source_ref = source.as_ref().map(|(p, l)| (p.as_path(), *l));
        let asm_line = self.editor.path.clone().and_then(|path| {
            let addresses = self.debug.disasm_views.get(&path)?;
            let pc = pc?;
            let line0 = addresses
                .iter()
                .position(|address| *address == Some(pc))
                .or_else(|| {
                    addresses
                        .iter()
                        .position(|address| *address == Some(pc & !1))
                })?;
            Some((path, line0 + 1))
        });
        // 停止位置以对应源码位置（没有源码映射时用汇编行）识别：同一停止
        // 期间切换标签、打开分屏只补停止行，不重新居中；位置变化时居中。
        let key = source.clone().or(asm_line);
        let position_changed =
            key.is_some() && self.debug.revealed_stop.as_ref() != key.as_ref();
        let changed = self.sync_stop_lines(source_ref, pc, position_changed);
        if position_changed {
            self.debug.revealed_stop = key;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_disasm_text_turns_m3_header_into_comment() {
        let text = prepare_disasm_text(
            "M3 | asm  STOP hlt   PC 0x08000000\ninc:\n08000000:  81b0      sub sp, sp, 0x4\n",
        );
        assert_eq!(
            text,
            "@ M3 | asm  STOP hlt   PC 0x08000000\ninc:\n08000000:  81b0      sub sp, sp, 0x4\n"
        );
        // 无 `M3 | ` 头的文本保持原样（仅每行补换行）。
        assert_eq!(prepare_disasm_text("inc:\n"), "inc:\n");
    }

    #[test]
    fn parse_line_addresses_accepts_only_eight_hex_address_columns() {
        let text = "\
@ fw.c:3: counter = x + 1;
inc:
08000000:  81b0      sub sp, sp, 0x4
  2002c100:\t80b5  push {r7, lr}
0800000:  00  too short
0x08000000:  prefixed
2002c100:comment without whitespace
";
        assert_eq!(
            parse_line_addresses(text),
            vec![
                None,
                None,
                Some(0x08000000),
                Some(0x2002c100),
                None,
                None,
                None,
            ]
        );
    }

    #[test]
    fn jump_links_parse_marker_addresses_and_columns() {
        let text = "\
@ fw.c:7: for (;;) inc(counter);
0800001c:  ffe7      b $-0x2  @ -> 0800001e <start+0x6> mov r0, 0x48
08000020:  0000      movs r0, r0
08000028:  fff7eaff  bl.w $-0x2c  @ -> 08000000 <inc> sub sp, sp, 0x4
@ -> 08000000 not an instruction line
";
        let links = disasm_jump_links(text);
        assert_eq!(links.len(), 2);
        let b_line = text.lines().nth(1).unwrap();
        assert_eq!(links[0].line, 1);
        assert_eq!(links[0].character as usize, b_line.find("@ -> ").unwrap());
        assert_eq!(links[0].end_line, 1);
        assert_eq!(links[0].end_character as usize, b_line.chars().count());
        assert_eq!(links[0].target, "croft-disasm:0800001e");
        assert_eq!(links[1].line, 3);
        assert_eq!(links[1].target, "croft-disasm:08000000");
        assert!(links.iter().all(|l| l.line != 2), "非分支行不应生成链接");
        // 非法目标地址或紧跟非空白字符不生成链接。
        for bad in [
            "08000000:  0000  mov r0, r0  @ -> 0800000g bad\n",
            "08000000:  0000  mov r0, r0  @ -> 08000000x bad\n",
            "08000000:  0000  mov r0, r0  @ -> 0800000 bad\n",
        ] {
            assert!(disasm_jump_links(bad).is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn function_labels_are_stable_ascii_and_safe() {
        assert_eq!(
            disasm_function_label(0x0800_0000, "inc"),
            PathBuf::from("disasm/08000000/inc.s")
        );
        assert_eq!(
            disasm_function_label(0x0800_0000, "foo/bar baz"),
            PathBuf::from("disasm/08000000/foo_bar_baz.s")
        );
        assert_eq!(
            disasm_function_label(0x0800_0010, ""),
            PathBuf::from("disasm/08000010/08000010.s")
        );
    }

    #[test]
    fn open_disasm_view_installs_jump_links_and_locates_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        // 非调试状态下打开汇编要清掉残留的旧停止行。
        app.editor.stop_line = Some((PathBuf::from("stale"), 1));
        let text = "\
M3 | asm  STOP 1   PC 0x08000028
inc:
@ fw.c:2: unsigned inc(unsigned x) {
08000000:  81b0      sub sp, sp, 0x4
0800001c:  ffe7      b $-0x2  @ -> 0800001e <start+0x6> mov r0, 0x48
0800001e:  40f24800  mov r0, 0x48
08000028:  fff7eaff  bl.w $-0x2c  @ -> 08000000 <inc> sub sp, sp, 0x4
";
        let label = PathBuf::from("disasm/test/fw.c.s");
        app.open_disasm_view(label, text);
        assert!(app.editor.read_only);
        assert!(
            app.editor.editors.iter().all(|e| e.stop_line.is_none()),
            "非调试状态打开汇编应清除残留停止行"
        );
        // 行 4 是 `0800001c` 的 b 指令，链接从 `@ -> ` 覆盖到行尾。
        let b_line = text.lines().nth(4).unwrap();
        let marker_col = b_line.find("@ -> ").unwrap();
        assert_eq!(
            app.editor.document_link_at(4, marker_col),
            Some("croft-disasm:0800001e")
        );
        assert_eq!(
            app.editor.document_link_at(4, marker_col + 5),
            Some("croft-disasm:0800001e")
        );
        assert_eq!(app.editor.document_link_at(4, marker_col - 1), None);
        let bl_line = text.lines().nth(6).unwrap();
        assert_eq!(
            app.editor
                .document_link_at(6, bl_line.find("@ -> ").unwrap()),
            Some("croft-disasm:08000000")
        );

        // 点击链接（open_document_link 的 croft-disasm: 分支）定位当前标签目标行。
        app.open_document_link("croft-disasm:0800001e");
        assert_eq!(app.status, "Jumped to 0x0800001e");
        assert_eq!(app.editor.cursor_row, 5);
        app.open_document_link("croft-disasm:08000000");
        assert_eq!(app.status, "Jumped to 0x08000000");
        assert_eq!(app.editor.cursor_row, 3);

        // 目标不在当前标签且无调试会话：给出原因而不是静默。
        app.open_document_link("croft-disasm:08001000");
        assert_eq!(app.status, "No debug session for 0x08001000");
    }

    #[test]
    fn disasm_target_switches_to_other_open_asm_tab() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let full = "\
inc:
08000000:  81b0      sub sp, sp, 0x4
08000002:  0090      str r0, [sp]
";
        let full_label = PathBuf::from("disasm/aaa/fw.c.s");
        app.open_disasm_view(full_label.clone(), full);
        let frag = "\
@ M3 | asm  STOP 1   PC 0x08000028
08000028:  fff7eaff  bl.w $-0x2c  @ -> 08000000 <inc> sub sp, sp, 0x4
";
        app.open_disasm_view(PathBuf::from("asm.s"), frag);
        assert_eq!(app.editor.tab_count(), 2);
        assert_eq!(app.editor.path, Some(PathBuf::from("asm.s")));
        // 当前片段标签不含 08000000，但另一打开的汇编标签含它：切过去定位，
        // 无调试会话也不会发请求。
        app.open_document_link("croft-disasm:08000000");
        assert_eq!(app.editor.path, Some(full_label));
        assert_eq!(app.status, "Jumped to 0x08000000");
        assert_eq!(app.editor.cursor_row, 1);
        assert_eq!(app.editor.tab_count(), 2);
    }

    #[test]
    fn address_disasm_result_opens_target_label_and_reuses_it() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let text = "\
inc:
08000000:  81b0      sub sp, sp, 0x4
08000002:  0090      str r0, [sp]
";
        app.open_address_disasm_result(0x0800_0002, 0x0800_0000, "inc", text);
        assert_eq!(
            app.editor.path,
            Some(PathBuf::from("disasm/08000000/inc.s"))
        );
        assert!(app.editor.read_only);
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(app.status, "Jumped to 0x08000002");

        // 同一函数再次打开时复用已有标签，不重复新增 tab。
        app.open_address_disasm_result(0x0800_0000, 0x0800_0000, "inc", text);
        assert_eq!(app.editor.cursor_row, 1);
        assert_eq!(app.editor.tab_count(), 1);
    }

    #[test]
    fn address_disasm_result_reuses_function_label_in_other_split() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("main.c");
        std::fs::write(&src, "void start(void) {}\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&src).unwrap();
        app.split_editor();
        assert_eq!(app.editor_layout.leaf_count(), 2);
        let label = PathBuf::from("disasm/08000000/inc.s");
        let asm = "\
inc:
08000000:  81b0      sub sp, sp, 0x4
08000002:  0090      str r0, [sp]
";
        app.open_disasm_view(label.clone(), asm);
        let other_dfs = (0..app.editor_layout.leaf_count())
            .find(|&dfs| app.editor_layout.group_ref_at_dfs(dfs).is_some())
            .expect("另一个源码分屏");
        app.refocus_editor_group(other_dfs);
        assert_eq!(app.editor.path.as_deref(), Some(src.as_path()));

        // 函数只读汇编标签已在另一个分屏打开：跨分屏切过去并定位，不在
        // 当前源码组重复创建同路径标签。
        app.open_address_disasm_result(0x0800_0002, 0x0800_0000, "inc", asm);
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path, Some(label.clone()));
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(
            app.editor
                .editors
                .iter()
                .filter(|ed| ed.path.as_deref() == Some(label.as_path()))
                .count(),
            1,
            "复用已有函数标签不重复新增"
        );
    }

    #[test]
    fn open_source_disasm_result_splits_like_vsp_and_reuses_existing() {
        use crate::app::editor_layout::SplitDir;
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("fw.c");
        std::fs::write(&src, "void inc(void) {}\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&src).unwrap();
        let asm = "\
inc:
08000000:  81b0      sub sp, sp, 0x4
";
        app.open_source_disasm_result(&src, asm);
        let label = disasm_label_for_source(&src);
        assert_eq!(app.editor_layout.leaf_count(), 2, "Open Assembly 应像 :vsp 一样分屏");
        assert_eq!(
            app.editor_layout.root_split_dir(),
            Some(SplitDir::Horizontal),
            "Open Assembly 应左右并排分屏"
        );
        assert_eq!(app.editor.path, Some(label.clone()), "右侧新分屏聚焦汇编标签");
        assert_eq!(app.editor.tab_count(), 1, "新分屏只打开汇编标签，不复制 C 源码");
        assert!(app.editor.read_only);
        let left = app
            .editor_layout
            .group_ref_at_dfs(0)
            .expect("左侧 C 源码分屏");
        assert_eq!(left.path.as_deref(), Some(src.as_path()));
        assert_eq!(left.tab_count(), 1);

        // 切回左侧 C 源码再触发 Open Assembly：复用右侧已有汇编分屏并
        // 聚焦刷新，不再新增分屏或重复标签。
        app.refocus_editor_group(0);
        assert_eq!(app.editor.path.as_deref(), Some(src.as_path()));
        app.open_source_disasm_result(&src, asm);
        assert_eq!(app.editor_layout.leaf_count(), 2, "已有汇编分屏不应重复分屏");
        assert_eq!(app.editor.path, Some(label.clone()));
        assert_eq!(app.editor.tab_count(), 1);
        let left = app
            .editor_layout
            .group_ref_at_dfs(0)
            .expect("左侧 C 源码分屏");
        assert_eq!(left.path.as_deref(), Some(src.as_path()));

        // 当前组已把同一汇编作为标签打开时，聚焦刷新已有标签，不再分屏。
        let mut app2 = App::new(tmp.path().to_path_buf()).unwrap();
        app2.editor.open_pinned(&src).unwrap();
        app2.open_disasm_view(label.clone(), asm);
        assert_eq!(app2.editor_layout.leaf_count(), 1);
        app2.open_source_disasm_result(&src, asm);
        assert_eq!(
            app2.editor_layout.leaf_count(),
            1,
            "当前组已有汇编标签时不重复分屏"
        );
        assert_eq!(app2.editor.path, Some(label.clone()));
        assert_eq!(app2.editor.tab_count(), 2);
    }

    #[test]
    fn disasm_label_is_stable_and_uses_asm_extension() {
        let a = disasm_label_for_source(Path::new("/w/fw.c"));
        let b = disasm_label_for_source(Path::new("/w/fw.c"));
        let c = disasm_label_for_source(Path::new("/other/fw.c"));
        assert_eq!(a, b);
        assert_ne!(a, c, "不同目录的同名源文件不能共享汇编标签");
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("s"));
        assert_eq!(a.file_name().and_then(|n| n.to_str()), Some("fw.c.s"));
        assert_eq!(a.components().next(), Some(std::path::Component::Normal("disasm".as_ref())));
    }

    #[test]
    fn sync_stop_lines_marks_source_and_assembly_views_without_stealing_focus() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("fw.c");
        std::fs::write(&src, "void inc(void) {\n  counter = x + 1;\n}\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&src).unwrap();
        let asm = "\
inc:
08000000:  81b0      sub sp, sp, 0x4
08000002:  0090      str r0, [sp]
";
        let label = PathBuf::from("disasm/test/fw.c.s");
        app.open_disasm_view(label.clone(), asm);
        assert_eq!(app.editor.path, Some(label.clone()));

        // 停止在 08000002（汇编第 3 行），对应 C 源码第 2 行：同步后汇编与
        // C 源码标签都带停止行，活动标签仍是汇编视图、不被切回源码。
        assert!(app.sync_stop_lines(Some((src.as_path(), 2)), Some(0x0800_0002), true));
        assert_eq!(app.editor.path, Some(label.clone()));
        assert_eq!(app.editor.stop_line, Some((label.clone(), 3)));
        let src_tab = app
            .editor
            .editors
            .iter()
            .find(|e| e.path.as_deref() == Some(src.as_path()))
            .expect("C 源码标签");
        assert_eq!(src_tab.stop_line, Some((src.clone(), 2)));
        assert_eq!(src_tab.cursor_row, 1, "C 源码标签定位到停止行");

        // 切到 C 源码标签后停止行仍在；同位置再次同步（recenter=false）不
        // 改变活动标签，也不把用户滚动位置拉回。
        let src_idx = app.editor.find_source_tab(&src).unwrap();
        assert!(app.editor.select(src_idx));
        app.editor.scroll = 0;
        assert!(!app.sync_stop_lines(Some((src.as_path(), 2)), Some(0x0800_0002), false));
        assert_eq!(app.editor.stop_line, Some((src.clone(), 2)));
        assert_eq!(app.editor.scroll, 0, "同位置同步不应重新居中已标记的视图");

        // symbol 局部标签不是完整文件视图：同一路径的 symbol 标签不跟随
        // 停止行（清除而非设置），恢复普通标签后重新同步。
        app.editor.editors[src_idx].symbol_view = Some(crate::symbol_range::SymbolView::new(
            String::from("inc"),
            String::from("void inc(void) {\n  counter = x + 1;\n}\n"),
            0,
            2,
            app.editor.editors[src_idx].edit_seq,
            None,
        ));
        assert!(app.sync_stop_lines(Some((src.as_path(), 2)), Some(0x0800_0002), false));
        assert_eq!(app.editor.stop_line, None, "symbol 局部标签不跟随停止行");
        app.editor.editors[src_idx].symbol_view = None;
        assert!(app.sync_stop_lines(Some((src.as_path(), 2)), Some(0x0800_0002), false));
        assert_eq!(app.editor.stop_line, Some((src.clone(), 2)));

        // 停止位置移到未打开的其他文件：两个已标记视图的旧停止行都清除。
        let other = tmp.path().join("other.c");
        std::fs::write(&other, "x\n").unwrap();
        assert!(app.sync_stop_lines(Some((other.as_path(), 1)), None, false));
        assert!(app.editor.editors.iter().all(|e| e.stop_line.is_none()));

        // Thumb PC 最低位为 1 时按 `& !1` 匹配偶数指令地址行。
        assert!(app.sync_stop_lines(Some((other.as_path(), 1)), Some(0x0800_0003), false));
        let asm_idx = app
            .editor
            .editors
            .iter()
            .position(|e| e.path.as_deref() == Some(label.as_path()))
            .expect("汇编标签");
        assert_eq!(app.editor.editors[asm_idx].stop_line, Some((label.clone(), 3)));

        // 汇编伪路径上的 symbol 局部标签即使地址表命中 PC 也不跟随停止行。
        let asm_lines = app.editor.editors[asm_idx].lines.join("\n");
        let asm_last = app.editor.editors[asm_idx].lines.len().saturating_sub(1);
        app.editor.editors[asm_idx].symbol_view = Some(crate::symbol_range::SymbolView::new(
            String::from("inc"),
            asm_lines,
            0,
            asm_last,
            app.editor.editors[asm_idx].edit_seq,
            None,
        ));
        assert!(app.sync_stop_lines(Some((src.as_path(), 2)), Some(0x0800_0003), false));
        assert_eq!(
            app.editor.editors[asm_idx].stop_line, None,
            "汇编伪路径的 symbol 标签同样不跟随停止行"
        );
    }

    #[test]
    fn sync_stop_lines_marks_every_split_view_of_the_same_document() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("fw.c");
        std::fs::write(&src, "a\nb\nc\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&src).unwrap();
        app.split_editor();
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path.as_deref(), Some(src.as_path()));

        assert!(app.sync_stop_lines(Some((src.as_path(), 3)), None, true));
        let mut marked = 0;
        for group in app.editor_layout.all_groups(&app.editor) {
            for ed in &group.editors {
                if ed.path.as_deref() == Some(src.as_path()) {
                    assert_eq!(
                        ed.stop_line,
                        Some((src.clone(), 3)),
                        "同一文档的每个分屏视图都应带停止行"
                    );
                    assert_eq!(ed.cursor_row, 2, "分屏视图应定位到停止行");
                    marked += 1;
                }
            }
        }
        assert_eq!(marked, 2, "两个分屏组都应标记同一源码文档");
    }

    #[test]
    fn jump_target_with_open_source_and_source_disasm_reuses_split_and_switches_source() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y + 3;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&other).unwrap();
        let asm = "\
board_remap:
@ other.c:1: unsigned board_remap(unsigned x) {
0800003c:  82b0      sub sp, sp, 0x8
@ other.c:2: unsigned y = x ^ 0x55;
0800003e:  0090      str r0, [sp, 0x4]
";
        app.open_source_disasm_result(&other, asm);
        let label = disasm_label_for_source(&other);
        assert_eq!(app.editor.path, Some(label.clone()));
        assert_eq!(app.editor_layout.leaf_count(), 2);

        // 同一汇编分屏里先打开另一个汇编片段并使其成为活动标签，再跳到
        // 已作为非活动标签打开的 other.c.s：需激活该目标标签并定位，再把
        // 焦点切到左侧目标 C 源码，分屏数量/标签数量不增长。
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        assert_eq!(app.editor.path, Some(PathBuf::from("asm.s")));
        assert_eq!(app.editor.tab_count(), 2);
        app.open_jump_target_result(
            0x0800_003e,
            0x0800_003c,
            "board_remap",
            asm,
            Some((other.clone(), 2)),
        );
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(
            app.editor.path.as_deref(),
            Some(other.as_path()),
            "应切换到目标 C 源码标签"
        );
        assert_eq!(app.editor.cursor_row, 1, "源码定位到目标行");
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧汇编分屏");
        assert_eq!(right.path, Some(label), "目标源码汇编标签应被激活显示");
        assert_eq!(right.tab_count(), 2, "复用已有源码汇编标签不重复新增");
        assert_eq!(right.cursor_row, 4, "源码汇编定位到目标指令 0800003e");
        assert_eq!(app.status, "Jumped to 0x0800003e");
    }

    #[test]
    fn jump_target_same_source_only_locates_current_assembly() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y + 3;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&other).unwrap();
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        app.open_source_disasm_result(&other, asm);
        let label = disasm_label_for_source(&other);
        assert_eq!(app.editor.path, Some(label.clone()));

        // 目标函数属于当前汇编标签对应的同一个 C 源文件：保持当前汇编
        // 标签活动，仅定位目标地址，不切到 C 源码。
        app.open_jump_target_result(
            0x0800_003e,
            0x0800_003c,
            "board_remap",
            asm,
            Some((other.clone(), 2)),
        );
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path, Some(label));
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(app.status, "Jumped to 0x0800003e");
        let left = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("左侧 C 源码分屏");
        assert_eq!(left.path.as_deref(), Some(other.as_path()));
    }

    #[test]
    fn jump_target_activates_source_disasm_in_other_split() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y + 3;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&other).unwrap();
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        app.open_source_disasm_result(&other, asm);
        let label = disasm_label_for_source(&other);
        // 右侧分屏改为另一个汇编标签活动，再切到左侧 C 源码组；此时目标
        // 源码汇编标签在另一个（非活动）分屏的标签栏里。
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        app.refocus_editor_group(0);
        assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));

        app.open_jump_target_result(
            0x0800_003e,
            0x0800_003c,
            "board_remap",
            asm,
            Some((other.clone(), 2)),
        );
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));
        assert_eq!(app.editor.cursor_row, 1);
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧汇编分屏");
        assert_eq!(right.path, Some(label), "应激活其他分屏中的目标源码汇编标签");
        assert_eq!(right.cursor_row, 2, "目标指令 0800003e 在第 3 行");
        assert_eq!(app.status, "Jumped to 0x0800003e");
    }

    #[test]
    fn jump_source_disasm_result_keeps_two_panes_and_reopens_existing_source_disasm() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main.c");
        let other = tmp.path().join("other.c");
        std::fs::write(&main, "void inc(void) {\n  counter = x + 1;\n}\n").unwrap();
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y + 3;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&main).unwrap();
        let main_asm = "inc:\n08000000:  81b0      sub sp, sp, 0x4\n";
        app.open_source_disasm_result(&main, main_asm);
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path, Some(disasm_label_for_source(&main)));

        let other_asm = "\
board_remap:
@ other.c:1: unsigned board_remap(unsigned x) {
0800003c:  82b0      sub sp, sp, 0x8
@ other.c:2: unsigned y = x ^ 0x55;
0800003e:  0090      str r0, [sp, 0x4]
";
        let label = disasm_label_for_source(&other);
        let pending = |line: usize, address: u32| PendingSourceJump {
            request_seq: 0,
            source: other.clone(),
            line,
            address,
            fallback: (0x0800_003c, "board_remap".into(), other_asm.into()),
        };

        // 跨 C 源文件跳转：当前汇编分屏原地切到目标源码汇编并定位，目标
        // C 源码打开在左侧源码分屏并成为活动标签。
        app.open_jump_source_disasm_result(pending(2, 0x0800_003c), other_asm);
        assert_eq!(app.editor_layout.leaf_count(), 2, "应保持左右双分屏");
        assert_eq!(
            app.editor.path.as_deref(),
            Some(other.as_path()),
            "活动标签应切到目标 C 源码"
        );
        assert_eq!(app.editor.cursor_row, 1);
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧汇编分屏");
        assert_eq!(right.path, Some(label.clone()));
        assert!(right.read_only);
        assert_eq!(right.cursor_row, 2, "目标指令 0800003c 在第 3 行");
        assert_eq!(right.tab_count(), 2, "当前汇编分屏新增目标源码汇编标签");
        assert_eq!(app.status, "Jumped to 0x0800003c");

        // 再次跳转到同一 C 源码：复用右侧已打开的源码汇编标签并刷新定位，
        // 不新增分屏或标签；源码分屏定位到新的目标行。
        app.open_jump_source_disasm_result(pending(3, 0x0800_003e), other_asm);
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));
        assert_eq!(app.editor.cursor_row, 2);
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧汇编分屏");
        assert_eq!(right.path, Some(label));
        assert_eq!(right.cursor_row, 4, "复用标签后仍定位新目标地址");
        assert_eq!(right.tab_count(), 2, "复用已打开源码汇编标签不重复新增");
        assert_eq!(app.status, "Jumped to 0x0800003e");
    }

    #[test]
    fn jump_source_disasm_result_splits_single_pane_with_source_on_left() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y + 3;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        // 单分屏只打开了旧汇编（如控制台 `asm`），跨 C 源码跳转要拆出源码分屏。
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        let label = disasm_label_for_source(&other);
        app.open_jump_source_disasm_result(
            PendingSourceJump {
                request_seq: 0,
                source: other.clone(),
                line: 2,
                address: 0x0800_003e,
                fallback: (0x0800_003c, "board_remap".into(), asm.into()),
            },
            asm,
        );
        assert_eq!(app.editor_layout.leaf_count(), 2, "单分屏应拆出源码分屏");
        assert_eq!(
            app.editor_layout.root_split_dir(),
            Some(crate::app::editor_layout::SplitDir::Horizontal)
        );
        assert_eq!(
            app.editor.path.as_deref(),
            Some(other.as_path()),
            "左侧新分屏显示目标 C 源码"
        );
        assert_eq!(app.editor.cursor_row, 1);
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧原汇编分屏");
        assert_eq!(right.path, Some(label));
        assert!(right.read_only);
        assert_eq!(right.cursor_row, 2, "目标指令 0800003e 在第 3 行");
        assert_eq!(right.tab_count(), 2, "原汇编标签保留并新增目标源码汇编");
        assert_eq!(app.status, "Jumped to 0x0800003e");
    }

    #[test]
    fn jump_target_without_source_or_session_falls_back_and_failure_reports_error() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        // 目标地址没有 DWARF 源码位置：退回目标函数只读汇编标签。
        app.open_jump_target_result(0x0800_003e, 0x0800_003c, "board_remap", asm, None);
        let func_label = PathBuf::from("disasm/0800003c/board_remap.s");
        assert_eq!(app.editor.path, Some(func_label.clone()));
        assert!(app.editor.read_only);
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(app.status, "Jumped to 0x0800003e");

        // 源码汇编请求失败：回退目标函数标签并保留错误提示。
        let other = tmp.path().join("other.c");
        std::fs::write(&other, "unsigned board_remap(unsigned x) { return x; }\n").unwrap();
        app.open_jump_source_disasm_failed(
            PendingSourceJump {
                request_seq: 0,
                source: other,
                line: 1,
                address: 0x0800_003e,
                fallback: (0x0800_003c, "board_remap".into(), asm.into()),
            },
            "no disassembly for other.c",
        );
        assert_eq!(app.editor.path, Some(func_label));
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(
            app.status,
            "Cannot disassemble other.c: no disassembly for other.c"
        );
    }

    #[test]
    fn jump_source_disasm_result_uses_existing_non_source_split_instead_of_third_pane() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  return x ^ 0x55;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        // 左右两个分屏都只显示汇编，没有普通 C 源码标签。
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        app.split_editor();
        assert_eq!(app.editor_layout.leaf_count(), 2);
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
";
        let label = disasm_label_for_source(&other);
        app.open_jump_source_disasm_result(
            PendingSourceJump {
                request_seq: 0,
                source: other.clone(),
                line: 2,
                address: 0x0800_003c,
                fallback: (0x0800_003c, "board_remap".into(), asm.into()),
            },
            asm,
        );
        assert_eq!(
            app.editor_layout.leaf_count(),
            2,
            "应复用已有分屏而不是新增第三个窗格"
        );
        assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));
        assert_eq!(app.editor.cursor_row, 1);
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧汇编分屏");
        assert_eq!(right.path, Some(label));
        assert!(right.read_only);
        assert_eq!(right.cursor_row, 1, "目标指令 0800003c 在第 2 行");
        assert_eq!(right.tab_count(), 2, "原汇编标签保留并打开目标源码汇编");
        assert_eq!(app.status, "Jumped to 0x0800003c");
    }

    #[test]
    fn jump_target_with_missing_source_reports_could_not_open_source() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let missing = tmp.path().join("missing.c");
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
";
        app.open_jump_target_result(
            0x0800_003c,
            0x0800_003c,
            "board_remap",
            asm,
            Some((missing, 1)),
        );
        // 缺失的源码不拆空白分屏，退回目标函数只读汇编标签并报告源码打开失败。
        assert_eq!(app.editor_layout.leaf_count(), 1);
        assert_eq!(
            app.editor.path,
            Some(PathBuf::from("disasm/0800003c/board_remap.s"))
        );
        assert_eq!(app.editor.cursor_row, 1);
        assert_eq!(app.status, "Could not open source for 0x0800003c");
    }

    #[test]
    fn jump_target_with_open_disasm_and_missing_source_preserves_status() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let missing = tmp.path().join("missing.c");
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
";
        app.open_disasm_view(disasm_label_for_source(&missing), asm);
        app.open_jump_target_result(
            0x0800_003c,
            0x0800_003c,
            "board_remap",
            asm,
            Some((missing.clone(), 1)),
        );
        // 目标源码汇编已打开但源码缺失：回退目标函数汇编标签时仍保留源码
        // 打开失败提示，不能被定位状态覆盖。
        assert_eq!(
            app.editor.path,
            Some(PathBuf::from("disasm/0800003c/board_remap.s"))
        );
        assert_eq!(app.status, "Could not open source for 0x0800003c");
    }

    #[test]
    fn jump_target_with_source_but_no_session_opens_source_then_function_disasm() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main.c");
        let other = tmp.path().join("other.c");
        std::fs::write(&main, "void start(void) {}\n").unwrap();
        std::fs::write(
            &other,
            "unsigned board_remap(unsigned x) {\n  return x + 1;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&main).unwrap();
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        // 没有调试会话无法请求目标 C 源码反汇编：仍打开/切换到目标源码，
        // 并退回目标函数的只读汇编标签。
        app.open_jump_target_result(
            0x0800_003e,
            0x0800_003c,
            "board_remap",
            asm,
            Some((other.clone(), 2)),
        );
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(
            app.editor.path,
            Some(PathBuf::from("disasm/0800003c/board_remap.s"))
        );
        assert!(
            app.editor.find_source_tab(&other).is_some(),
            "目标 C 源码应已在分屏中打开"
        );
        assert_eq!(app.editor.cursor_row, 2);
        assert_eq!(app.status, "Jumped to 0x0800003e");
    }

    #[test]
    fn jump_source_disasm_result_falls_back_to_function_disasm_when_source_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing.c");
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        let asm = "\
board_remap:
0800003c:  82b0      sub sp, sp, 0x8
0800003e:  0090      str r0, [sp, 0x4]
";
        let source_label = disasm_label_for_source(&missing);
        let func_label = PathBuf::from("disasm/0800003c/board_remap.s");
        app.open_jump_source_disasm_result(
            PendingSourceJump {
                request_seq: 0,
                source: missing,
                line: 1,
                address: 0x0800003c,
                fallback: (0x0800003c, "board_remap".into(), asm.into()),
            },
            asm,
        );
        // 目标源码打不开时不拆空白分屏：源码汇编标签保留在同组标签栏，
        // 目标函数只读汇编标签作为追加标签并成为当前活动标签。
        assert_eq!(app.editor_layout.leaf_count(), 1);
        assert_eq!(app.editor.path, Some(func_label));
        assert!(app.editor.read_only);
        assert_eq!(app.editor.cursor_row, 1);
        assert_eq!(app.editor.tab_count(), 3);
        assert!(
            app.editor
                .editors
                .iter()
                .any(|ed| ed.path.as_deref() == Some(source_label.as_path())),
            "目标源码汇编标签应保留为同组标签"
        );
        // 回退打开目标函数汇编会定位成 Jumped to...，但源码打开失败提示
        // 不应被覆盖。
        assert_eq!(app.status, "Could not open source for 0x0800003c");
    }

    #[test]
    fn stop_source_change_detection_uses_active_asm_and_visible_source() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main.c");
        let other = tmp.path().join("other.c");
        std::fs::write(&main, "void inc(void) {}\n").unwrap();
        std::fs::write(&other, "void other(void) {}\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&main).unwrap();
        assert!(!app.has_open_disasm_view());
        assert!(!app.stop_source_differs(&main), "初始源码就是 main.c");
        assert!(app.stop_source_differs(&other), "停止到 other.c 视为跨源");

        let main_asm = "inc:\n08000000:  81b0      sub sp, sp, 0x4\n";
        app.open_source_disasm_result(&main, main_asm);
        assert!(app.has_open_disasm_view());
        assert!(!app.stop_source_differs(&main));
        assert!(app.stop_source_differs(&other));

        // 活动汇编是无源码映射的片段时，当前源码回退到旁侧源码分屏。
        app.open_disasm_view(
            PathBuf::from("asm.s"),
            "08000010:  0000      movs r0, r0\n",
        );
        assert!(!app.stop_source_differs(&main));
        assert!(app.stop_source_differs(&other));
    }

    #[test]
    fn reveal_debug_location_from_asm_only_split_opens_source_on_left() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other.c");
        std::fs::write(&other, "void other(void) {}\n").unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let asm_label = PathBuf::from("asm.s");
        app.open_disasm_view(
            asm_label.clone(),
            "08000000:  81b0      sub sp, sp, 0x4\n",
        );
        assert_eq!(app.editor.path, Some(asm_label.clone()));
        // 只有汇编分屏时揭示未打开的停止源码：在左侧拆出源码分屏，
        // 原汇编保留在右侧且不再活动。
        app.reveal_debug_location(&other, 1);
        assert_eq!(app.editor_layout.leaf_count(), 2);
        assert_eq!(app.editor.path.as_deref(), Some(other.as_path()));
        assert_eq!(app.editor.stop_line, Some((other.clone(), 1)));
        let right = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("右侧原汇编分屏");
        assert_eq!(right.path, Some(asm_label));
        assert!(right.read_only);
    }

    #[test]
    fn stop_sync_switches_to_open_source_disasm_and_keeps_asm_active() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main.c");
        let other = tmp.path().join("other.c");
        std::fs::write(&main, "void inc(void) {}\n").unwrap();
        std::fs::write(
            &other,
            "/* 注释 */\nunsigned board_remap(unsigned x) {\n  unsigned y = x ^ 0x55;\n  return y;\n}\n",
        )
        .unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.editor.open_pinned(&main).unwrap();
        let main_asm = "inc:\n08000000:  81b0      sub sp, sp, 0x4\n";
        app.open_source_disasm_result(&main, main_asm);
        let main_label = disasm_label_for_source(&main);
        let other_label = disasm_label_for_source(&other);

        // 左侧源码分屏预先打开 other.c 标签并切回 main.c；右侧汇编分屏
        // 预先打开 other.c.s 标签并切回 main.c.s（复现已有标签场景）。
        app.refocus_editor_group(0);
        app.editor.open_pinned(&other).unwrap();
        let main_src = app.editor.find_source_tab(&main).unwrap();
        app.editor.select(main_src);
        app.refocus_editor_group(1);
        app.open_disasm_view(
            other_label.clone(),
            "board_remap:\n@ other.c:2: unsigned board_remap(unsigned x) {\n0800003c:  82b0      sub sp, sp, 0x8\n@ other.c:3: unsigned y = x ^ 0x55;\n0800003e:  0090      str r0, [sp, 0x4]\n",
        );
        let main_asm_tab = app.editor.find_tab_with_path(&main_label).unwrap();
        app.editor.select(main_asm_tab);
        assert_eq!(app.editor.path, Some(main_label.clone()));

        // 停止跨源切换（原活动是汇编）：保留原汇编活动，只置目标汇编为
        // 右侧分屏活动标签；左侧源码分屏切到已有 other.c 标签并定位。
        app.switch_stop_source_disasm(&other, 2, Some(0x0800_003e), true);
        assert_eq!(app.editor_layout.leaf_count(), 2, "保持左右双分屏");
        assert_eq!(
            app.editor.path,
            Some(other_label.clone()),
            "原活动为汇编时保持目标汇编活动"
        );
        assert!(app.editor.read_only);
        assert_eq!(
            app.editor.cursor_row, 4,
            "目标指令 0800003e 定位到汇编第 5 行"
        );
        assert_eq!(
            app.editor.stop_line,
            Some((other_label.clone(), 5)),
            "目标汇编停止行应同步"
        );
        let left = app
            .editor_layout
            .inactive_groups()
            .next()
            .expect("左侧源码分屏");
        assert_eq!(left.path, Some(other.clone()), "左侧切到目标源码标签");
        assert_eq!(left.cursor_row, 1, "源码定位到停止行");
        assert_eq!(left.stop_line, Some((other.clone(), 2)));
        assert_eq!(left.tab_count(), 2, "已有源码标签复用，不重复新增");
    }

    #[test]
    fn cancel_pending_disasm_requests_marks_all_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        let other = tmp.path().join("other.c");
        app.debug.pending_source_jump = Some(PendingSourceJump {
            request_seq: 42,
            source: other.clone(),
            line: 1,
            address: 0x0800_0000,
            fallback: (0x0800_0000, "inc".into(), String::new()),
        });
        app.debug.pending_stop_disasm = Some(PendingStopDisasm {
            request_seq: 43,
            source: other,
            pc: Some(0x0800_0000),
        });
        app.debug.jump_address_seq = Some(7);
        app.cancel_pending_disasm_jump();
        assert!(app.debug.pending_source_jump.is_none());
        assert!(app.debug.pending_stop_disasm.is_none());
        assert!(app.debug.stale_source_jumps.contains(&42));
        assert!(app.debug.stale_source_jumps.contains(&43));
        assert_eq!(app.debug.jump_address_seq, None);
        app.clear_disasm_jump_requests();
        assert!(app.debug.stale_source_jumps.is_empty());
    }
}
