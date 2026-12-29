//! 汇编编辑视图：解析 `asm` 输出成可编辑面板标签、保存行到指令地址映射、
//! 停止时按 PC 定位当前指令行，以及右键打开当前源码文件的汇编。

use super::*;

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

impl App {
    /// 活动编辑标签是否为汇编视图。
    pub(super) fn active_is_disasm(&self) -> bool {
        self.editor
            .path
            .as_ref()
            .is_some_and(|path| self.debug.disasm_views.contains_key(path))
    }

    /// 打开或刷新汇编编辑标签。`label` 是用于标题与高亮的伪路径，`text`
    /// 是反汇编文本（可含 `M3 | asm ...` 头行）。
    pub(super) fn open_disasm_view(&mut self, label: PathBuf, text: &str) {
        let display = prepare_disasm_text(text);
        let mut addresses = parse_line_addresses(&display);
        if self.editor.open_read_only_buffer(&label, &display).is_err() {
            self.status = format!("Could not open assembly {}", label.display());
            return;
        }
        while addresses.len() < self.editor.lines.len() {
            addresses.push(None);
        }
        self.debug.disasm_views.insert(label, addresses);
        self.debug.revealed_stop = None;
        self.clear_all_stop_lines();
        self.message_card = None;
        self.settle_breakpoint_state();
        self.editor.cursor_col = 0;
        self.focus_pane(Pane::Editor);
        self.reveal_disasm_stop();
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

    /// 若活动标签是汇编视图，按当前停止帧的 PC 地址定位指令行（1-based 行号
    /// 交给停止行箭头）。返回是否改动了视图；调用方在活动标签为汇编视图时
    /// 不应再自动切到 C 源码标签。
    pub(super) fn reveal_disasm_stop(&mut self) -> bool {
        let Some(path) = self.editor.path.clone() else {
            return false;
        };
        let Some(addresses) = self.debug.disasm_views.get(&path) else {
            return false;
        };
        let Some(pc) = self
            .debug
            .sessions
            .focused()
            .and_then(|session| session.stack_frames.first())
            .and_then(|frame| frame.instruction)
        else {
            return false;
        };
        let Some(line0) = addresses
            .iter()
            .position(|address| *address == Some(pc))
            .or_else(|| {
                addresses
                    .iter()
                    .position(|address| *address == Some(pc & !1))
            })
        else {
            return false;
        };
        let line = line0 + 1;
        let at = (path.clone(), line);
        if self.debug.revealed_stop.as_ref() == Some(&at) {
            return false;
        }
        self.clear_all_stop_lines();
        self.editor.stop_line = Some(at.clone());
        self.editor.cursor_col = 0;
        self.editor.goto_line_centered(line0);
        self.debug.revealed_stop = Some(at);
        true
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
}
