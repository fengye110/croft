use super::*;
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// `asm file PATH` 打开源码反汇编时的最大指令数，避免超大固件文件把
/// 编辑标签撑爆；超出后写入截断注释。
const MAX_SOURCE_DISASM_INSTRUCTIONS: usize = 20_000;

/// 反汇编注释里内联显示的 C 源码行缓存（按源文件路径懒加载）。
#[derive(Default)]
struct SourceLines {
    files: std::collections::HashMap<PathBuf, Vec<String>>,
}

impl SourceLines {
    fn line(&mut self, path: &Path, line: u64) -> Option<&str> {
        let lines = self
            .files
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                std::fs::read_to_string(path)
                    .map(|text| text.lines().map(str::to_owned).collect())
                    .unwrap_or_default()
            });
        let index = usize::try_from(line.checked_sub(1)?).ok()?;
        lines.get(index).map(String::as_str)
    }
}

/// Cortex-M3 专用视图命令（无需前缀，适配器已知目标就是 Cortex-M3）。
pub(super) fn is_view_command(s: &str) -> bool {
    let mut it = s.split_whitespace();
    match it.next() {
        Some("help") => it.next().is_none(),
        Some("regs" | "asm" | "mem" | "fault" | "verify" | "svd") => true,
        _ => false,
    }
}

/// 写出一条反汇编指令行；源码行变化时先插入一行
/// `@ 文件名:行号: 对应 C 源码` 注释（源文件读不到时退回只写位置）。
/// 地址固定 8 位十六进制，前端按这一列还原行号到指令地址的映射。
fn write_disasm_instruction(
    img: &Image,
    out: &mut String,
    pc: u32,
    bytes: &[u8],
    last_source: &mut Option<(PathBuf, u64)>,
    sources: &mut SourceLines,
) -> Result<()> {
    if let Some((file, line)) = img.line(pc) {
        let same = matches!(
            last_source.as_ref(),
            Some((prior_file, prior_line)) if prior_file == file && prior_line == line
        );
        if !same {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            match sources.line(file, *line).map(str::trim) {
                Some(source) if !source.is_empty() => {
                    writeln!(out, "@ {name}:{line}: {source}")?;
                }
                _ => writeln!(out, "@ {name}:{line}")?,
            }
            *last_source = Some((file.clone(), *line));
        }
    }
    let dis = image::dis(bytes);
    write!(out, "{pc:08x}:  {:<8}  {dis}", hex::encode(bytes))?;
    if let Some(target) = image::branch_target(pc, bytes) {
        // 跳转目标：绝对地址、目标函数（含偏移）与目标处指令，前端把
        // `@ -> ` 之后整段变成可点击链接并跳转。
        write!(out, "  @ -> {target:08x}")?;
        if let Some((name, off)) = img.function_at(target) {
            if off == 0 {
                write!(out, " <{name}>")?;
            } else {
                write!(out, " <{name}+{off:#x}>")?;
            }
        }
        if let Some(target_bytes) = img.code.get(&target) {
            let target_dis = image::dis(target_bytes);
            if target_dis != "<unknown>" {
                write!(out, " {target_dis}")?;
            }
        }
    }
    writeln!(out)?;
    Ok(())
}

/// 某个源文件对应的全部函数反汇编（只依赖 ELF 的 DWARF 行表与函数符号）：
/// 输出函数标签、`@ 文件名:行号` 注释与 `地址:  机器码  指令` 行。
/// 仅把源码行表匹配、且确实有代码字节的函数纳入结果；没有任何指令时
/// 返回错误，避免打开空汇编标签并绕过调用方回退。
fn source_disasm_text_for_image(img: &Image, path: &str) -> Result<String> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let function_end = |start: u32, size: u64| -> u32 {
        if size > 0 {
            start.saturating_add(u32::try_from(size).unwrap_or(u32::MAX))
        } else {
            img.funcs
                .range(start.saturating_add(1)..)
                .next()
                .map(|(&next, _)| next)
                .unwrap_or(u32::MAX)
        }
    };
    let mut starts = BTreeSet::new();
    for (&start, (_, size)) in &img.funcs {
        let end = function_end(start, *size);
        if img.lines.range(start..end).any(|(_, v)| {
            v.as_ref()
                .is_some_and(|(f, _)| f.as_path() == target.as_path())
        }) {
            starts.insert(start);
        }
    }
    // 符号大小缺失或函数无符号时，按源码行地址反查所属函数起点。
    for (&pc, v) in &img.lines {
        if v.as_ref()
            .is_none_or(|(f, _)| f.as_path() != target.as_path())
            || !img.code.contains_key(&pc)
        {
            continue;
        }
        if let Some((&start, (_, size))) = img.funcs.range(..=pc).next_back() {
            let end = function_end(start, *size);
            if pc >= start && (pc < end || (end == start && pc == start)) {
                starts.insert(start);
            }
        }
    }
    ensure!(!starts.is_empty(), "no disassembly for {path}");
    let mut out = String::new();
    let mut total = 0usize;
    let mut sources = SourceLines::default();
    for start in starts {
        let (name, size) = img
            .funcs
            .get(&start)
            .cloned()
            .unwrap_or_else(|| (format!("{start:08x}"), 0));
        let end = function_end(start, size);
        // DWARF 行表/函数符号存在但代码区无字节时跳过，不输出只有函数
        // 标签的空段落；最终一条指令都没有则返回错误。
        if img.code.range(start..end).next().is_none() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        writeln!(out, "{name}:")?;
        let mut last_source = None;
        for (&pc, bytes) in img.code.range(start..end) {
            if total >= MAX_SOURCE_DISASM_INSTRUCTIONS {
                out.push_str("@ disassembly truncated\n");
                return Ok(out);
            }
            write_disasm_instruction(
                img,
                &mut out,
                pc,
                bytes,
                &mut last_source,
                &mut sources,
            )?;
            total += 1;
        }
    }
    ensure!(total > 0, "no disassembly for {path}");
    Ok(out)
}

impl Session {
    /// 函数的结束地址（exclusive）：符号大小优先，其次下一个函数起点。
    fn function_end(&self, start: u32, size: u64) -> u32 {
        if size > 0 {
            start.saturating_add(u32::try_from(size).unwrap_or(u32::MAX))
        } else {
            self.img
                .funcs
                .range(start.saturating_add(1)..)
                .next()
                .map(|(&next, _)| next)
                .unwrap_or(u32::MAX)
        }
    }

    /// 当前 ELF 中某个源文件对应的全部函数反汇编，输出稳定的 `.s` 文本：
    /// 函数标签、`@ 文件名:行号` 注释与 `地址:  机器码  指令` 行。
    /// 只读 ELF 镜像，不访问目标内存，目标运行中也能生成。
    pub(super) fn source_disasm_text(&self, path: &str) -> Result<String> {
        source_disasm_text_for_image(&self.img, path)
    }

    /// 某个地址所属函数的反汇编文本（含函数标签与跳转目标注释），返回
    /// `(文本, 函数名, 函数起点, 目标地址对应的源码位置)`。地址不在符号函数
    /// 内时从该地址起反汇编一段指令，供跳转目标视图使用。
    pub(super) fn address_disasm_text(
        &self,
        address: u32,
    ) -> Result<(String, String, u32, Option<(PathBuf, usize)>)> {
        let pc = address & !1;
        let found = self
            .img
            .funcs
            .range(..=pc)
            .next_back()
            .and_then(|(&start, (name, size))| {
                let end = self.function_end(start, *size);
                (pc == start || (start < pc && pc < end)).then_some((start, name.clone(), end))
            });
        let (start, name, end, max_insns) = match found {
            Some((start, name, end)) => {
                (start, name, end, MAX_SOURCE_DISASM_INSTRUCTIONS)
            }
            None => (pc, format!("{pc:08x}"), u32::MAX, 64),
        };
        let mut out = String::new();
        writeln!(out, "{name}:")?;
        let mut total = 0usize;
        let mut last_source = None;
        let mut sources = SourceLines::default();
        for (&p, bytes) in self.img.code.range(start..end) {
            if total >= max_insns {
                out.push_str("@ disassembly truncated\n");
                break;
            }
            write_disasm_instruction(
                &self.img,
                &mut out,
                p,
                bytes,
                &mut last_source,
                &mut sources,
            )?;
            total += 1;
        }
        ensure!(total > 0, "no disassembly at {pc:#010x}");
        let source = self
            .img
            .source_at(pc)
            .or_else(|| self.img.source_at(start));
        Ok((out, name, start, source))
    }

    pub(super) fn view(&mut self, command: &str) -> Result<String> {
        let mut args = command.split_whitespace();
        let view = args.next().unwrap_or("help");
        let mut out = format!(
            "M3 | {view}   STOP {}   PC {:#010X}\n",
            self.epoch,
            self.pc()
        );
        match view {
            "svd" => {
                let name = args.next();
                let sample = args.next().map(number).transpose()?;
                out.push_str(&svd::inspect(&self.svd, name, sample)?);
            }
            "asm" => {
                let rest = command
                    .trim_start()
                    .strip_prefix("asm")
                    .unwrap_or("")
                    .trim_start();
                if let Some(after) = rest.strip_prefix("file")
                    && (after.is_empty() || after.chars().next().is_some_and(char::is_whitespace))
                {
                    let path = after.trim();
                    ensure!(!path.is_empty(), "asm file PATH");
                    out.push_str(&self.source_disasm_text(path)?);
                } else {
                    let mut it = rest.split_whitespace();
                    let mut pc = it
                        .next()
                        .map(number)
                        .transpose()?
                        .unwrap_or_else(|| self.pc());
                    let count = it.next().unwrap_or("20").parse::<usize>()?.clamp(1, 128);
                    let mut prior_source = None;
                    let mut prior_func: Option<String> = None;
                    let mut sources = SourceLines::default();
                    for _ in 0..count {
                        if !self.img.code.contains_key(&pc) {
                            writeln!(out, "@ <no instruction at {pc:#010x}>")?;
                            break;
                        }
                        let func = self.img.function(pc);
                        if prior_func.as_deref() != Some(func.as_str()) {
                            if self.img.funcs.contains_key(&pc) {
                                out.push('\n');
                                writeln!(out, "{func}:")?;
                            } else {
                                writeln!(out, "@ {func}")?;
                            }
                            prior_func = Some(func);
                            prior_source = None;
                        }
                        // 控制台 `asm` 仍核对目标内存与 ELF 一致。
                        let live = self.instruction(pc)?;
                        write_disasm_instruction(
                            &self.img,
                            &mut out,
                            pc,
                            &live,
                            &mut prior_source,
                            &mut sources,
                        )?;
                        pc = pc
                            .checked_add(live.len() as u32)
                            .context("address overflow")?;
                    }
                }
            }
            "mem" => {
                let arg = args.next().context("mem ADDRESS [count]")?;
                let addr = if let Some(a) = self.regs.get(arg) {
                    *a
                } else {
                    number(arg)?
                };
                let len = args.next().unwrap_or("128").parse()?;
                let bytes = self.read(addr, len, false, false)?;
                for (n, b) in bytes.chunks(16).enumerate() {
                    let ascii: String = b
                        .iter()
                        .map(|c| {
                            if c.is_ascii_graphic() {
                                *c as char
                            } else {
                                '.'
                            }
                        })
                        .collect();
                    let data = b
                        .iter()
                        .map(|v| format!("{v:02X}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    writeln!(out, "{:08X}  {data:47}  {ascii}", addr + n as u32 * 16)?;
                }
            }
            "regs" => {
                for (k, v) in &self.regs {
                    let changed = if self.previous.get(k).is_some_and(|old| old != v) {
                        "=>"
                    } else {
                        "  "
                    };
                    writeln!(out, "{changed} {k:<10}  {v:#010X}   {v}")?;
                }
            }
            "fault" => {
                writeln!(out, "{}", self.fault()?.replace(' ', "\n"))?;
                let frames = self.stack()?;
                for f in frames["stackFrames"].as_array().unwrap() {
                    writeln!(out, "{}  {}", f["instructionPointerReference"], f["name"])?
                }
                writeln!(out, "{}", self.stack_end)?;
            }
            "verify" => {
                let mut addr = args
                    .next()
                    .map(number)
                    .transpose()?
                    .unwrap_or_else(|| self.pc());
                let mut count = 0;
                for _ in 0..64 {
                    if !self.img.code.contains_key(&addr) {
                        break;
                    }
                    let b = self.instruction(addr)?;
                    addr = addr
                        .checked_add(b.len() as u32)
                        .context("address overflow")?;
                    count += b.len()
                }
                ensure!(count > 0, "no code");
                writeln!(out, "{count} code bytes match ELF (sample only)")?;
            }
            "help" => {
                out.push_str(concat!(
                    "regs                        show registers\n",
                    "asm [address] [instructions] open disassembly editor from PC/address (1-128)\n",
                    "asm file PATH               open a source file's disassembly editor\n",
                    "mem ADDRESS|REG [count]     read bytes (default 128, max 4096)\n",
                    "fault                       show Cortex-M3 fault status\n",
                    "verify [address]            compare up to 64 instructions with ELF\n",
                    "svd [PERIPH.REG] [sample]   inspect CMSIS-SVD (needs svdFile)\n",
                    "help                        show this help\n",
                    "GDB commands: help CMD, info registers|breakpoints|watchpoints|locals,\n",
                    "p EXPR / p/x EXPR, x/4wx ADDR, bt, list, disas, break/continue/step,\n",
                    "watch EXPR, set $REG=VALUE; prefix /gdb or -exec when needed\n",
                    "asm opens in an editor tab; 2-4 mem/regs/fault views, R refresh, C copy, Esc close",
                ));
            }
            _ => {
                bail!("use help")
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disasm_instruction_appends_jump_target_function_and_code() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fw.elf");
        let img = Image::load(path, &serde_json::json!({})).unwrap();
        let bl = img.code.get(&0x0800_0028).unwrap();
        let mut out = String::new();
        let mut last_source = None;
        let mut sources = SourceLines::default();
        write_disasm_instruction(
            &img,
            &mut out,
            0x0800_0028,
            bl,
            &mut last_source,
            &mut sources,
        )
        .unwrap();
        assert!(
            out.contains(
                "08000028:  fff7eaff  bl.w $-0x2c  @ -> 08000000 <inc> sub sp, sp, 0x4\n"
            ),
            "unexpected disassembly line: {out:?}"
        );

        // 函数内偏移显示为 <func+offset>；非分支指令不附加目标注释。
        let b = img.code.get(&0x0800_001c).unwrap();
        let mut out = String::new();
        let mut last_source = None;
        let mut sources = SourceLines::default();
        write_disasm_instruction(
            &img,
            &mut out,
            0x0800_001c,
            b,
            &mut last_source,
            &mut sources,
        )
        .unwrap();
        assert!(
            out.contains(
                "0800001c:  ffe7      b $-0x2  @ -> 0800001e <start+0x6> mov r0, 0x48\n"
            ),
            "unexpected branch line: {out:?}"
        );
        let mut out = String::new();
        let mut last_source = None;
        let mut sources = SourceLines::default();
        write_disasm_instruction(
            &img,
            &mut out,
            0x0800_0000,
            img.code.get(&0x0800_0000).unwrap(),
            &mut last_source,
            &mut sources,
        )
        .unwrap();
        assert!(!out.contains("@ -> "), "非分支指令不应附目标注释: {out:?}");
    }

    #[test]
    fn source_disasm_text_uses_dwarf_lines_for_asm_sources_and_rejects_empty_code() {
        let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let map = serde_json::json!({"/fixture": tests.display().to_string()});
        let fw_elf = tests.join("fw.elf");
        let mut img = Image::load(fw_elf.to_str().unwrap(), &map).unwrap();

        // 用 `.S` 汇编源路径替换 inc 函数的 DWARF 行表，验证现有行表路径
        // （不依赖 .symtab STT_FILE）能把汇编源文件映射到对应函数。
        let asm_path = "/fixture/context_gcc.S";
        let inc_start = 0x0800_0000u32;
        let inc_end = 0x0800_0018u32;
        for (_, v) in img.lines.range_mut(inc_start..inc_end) {
            if let Some((file, line)) = v.as_mut()
                && file.file_name().and_then(|n| n.to_str()) == Some("fw.c")
            {
                *file = PathBuf::from(asm_path);
                *line = (*line).min(3);
            }
        }
        let out = source_disasm_text_for_image(&img, asm_path).unwrap();
        assert!(out.contains("inc:"), "output={out}");
        assert!(out.contains("08000000:"), "output={out}");
        assert!(out.contains("@ context_gcc.S:"), "output={out}");
        assert!(!out.contains("start:"), "不应混入其他源文件的函数:\n{out}");

        // 代码字节缺失的函数必须跳过，避免输出只有 `name:` 的空标签；全部
        // 没有指令时返回错误供调用方回退。
        let fw_c = tests.join("fw.c");
        let mut img = Image::load(fw_elf.to_str().unwrap(), &map).unwrap();
        img.code.retain(|addr, _| !(inc_start..inc_end).contains(addr));
        let out = source_disasm_text_for_image(&img, fw_c.to_str().unwrap()).unwrap();
        assert!(!out.contains("inc:"), "无代码函数的空标签不应输出:\n{out}");
        assert!(out.contains("start:"), "仍有代码的函数应正常输出:\n{out}");
        img.code.clear();
        let err = source_disasm_text_for_image(&img, fw_c.to_str().unwrap()).unwrap_err();
        assert!(format!("{err}").contains("no disassembly"), "{err}");
    }
}
