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

    /// 打开或刷新汇编编辑标签。`label` 是用于标题与高亮的伪路径，`text`
    /// 是反汇编文本（可含 `M3 | asm ...` 头行）。
    pub(in crate::app) fn open_disasm_view(&mut self, label: PathBuf, text: &str) {
        let display = prepare_disasm_text(text);
        let mut addresses = parse_line_addresses(&display);
        if self.editor.open_read_only_buffer(&label, &display).is_err() {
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
        self.focus_pane(Pane::Editor);
        // 停止中打开汇编：按当前 PC 同步汇编与对应 C 源码的停止行；不在
        // 调试中时才清空旧的停止行。
        if !self.reveal_disasm_stop() {
            self.clear_all_stop_lines();
        }
    }

    /// 控制台 `asm` 命令的视图结果：打开到编辑面板，而不是弹出独占窗口
    /// 的 Cortex-M3 消息卡片。
    pub(super) fn open_m3_asm_result(&mut self, expression: &str, result: &str) {
        let label = expression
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
            .map(|path| disasm_label_for_source(Path::new(path)))
            .unwrap_or_else(|| PathBuf::from("asm.s"));
        self.open_disasm_view(label, result);
        self.status = format!("Opened assembly: {expression}");
    }

    /// 右键 “Open Assembly”：向当前 Cortex-M3 会话请求 `path` 的源码反汇编。
    pub(in crate::app) fn open_source_disasm(&mut self, path: &Path) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let Some(session) = self.debug.sessions.focused_mut() else {
            self.status = format!("Open Assembly: no debug session for {name}");
            return;
        };
        if !session.is_cortex_m3() {
            self.status = String::from("Open Assembly is only available for Cortex-M3 debugging");
            return;
        }
        if session.disassemble_source(path) {
            self.status = format!("Loading assembly for {name}...");
        } else {
            self.status = format!("Could not request assembly for {name}");
        }
    }

    /// `croft/disassembleSource` 返回后打开对应的汇编标签。
    pub(super) fn open_source_disasm_result(&mut self, path: &Path, text: &str) {
        let label = disasm_label_for_source(path);
        self.open_disasm_view(label, text);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.status = format!("Opened assembly for {name}");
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

    /// 汇编视图里点击跳转目的地：目标在当前标签内直接定位；若已在当前
    /// 分屏组其他汇编标签打开则切过去；否则请 Cortex-M3 适配器反汇编该
    /// 地址所在函数并打开新标签。
    pub(in crate::app) fn open_disasm_target(&mut self, address: u32) {
        let address = address & !1;
        if self.locate_disasm_address(address) {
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
        if session.disassemble_address(address) {
            self.status = format!("Loading assembly at {address:#010x}...");
        } else {
            self.status = format!("Could not request assembly at {address:#010x}");
        }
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
        if let Some(idx) = self.editor.find_any_tab_with_path(&label) {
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
}
