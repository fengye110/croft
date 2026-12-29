use super::*;
use std::fmt::Write;
/// Cortex-M3 专用视图命令（无需前缀，适配器已知目标就是 Cortex-M3）。
pub(super) fn is_view_command(s: &str) -> bool {
    let mut it = s.split_whitespace();
    match it.next() {
        Some("help") => it.next().is_none(),
        Some("regs" | "asm" | "mem" | "fault" | "verify" | "svd") => true,
        _ => false,
    }
}
impl Session {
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
                let mut pc = args
                    .next()
                    .map(number)
                    .transpose()?
                    .unwrap_or_else(|| self.pc());
                let count = args.next().unwrap_or("20").parse::<usize>()?.clamp(1, 128);
                let mut prior = None;
                for _ in 0..count {
                    if !self.img.code.contains_key(&pc) {
                        writeln!(out, "{pc:08X}  <no instruction>")?;
                        break;
                    }
                    let b = self.instruction(pc)?;
                    if let Some((file, n)) = self.img.line(pc)
                        && prior != Some((file.clone(), *n))
                    {
                        writeln!(
                            out,
                            "{}  {}:{}",
                            self.img.function(pc),
                            file.file_name().unwrap_or_default().to_string_lossy(),
                            n
                        )?;
                        prior = Some((file.clone(), *n));
                    }
                    let marker = if pc == self.pc() {
                        "=>"
                    } else if self.installed.iter().any(|v| v.0 == pc) {
                        " *"
                    } else {
                        "  "
                    };
                    writeln!(
                        out,
                        "{marker} {pc:08X}  {:8}  {}",
                        hex::encode(&b),
                        image::dis(&b)
                    )?;
                    pc = pc.checked_add(b.len() as u32).context("address overflow")?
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
                    "asm [address] [instructions] disassemble from PC/address (1-128)\n",
                    "mem ADDRESS|REG [count]     read bytes (default 128, max 4096)\n",
                    "fault                       show Cortex-M3 fault status\n",
                    "verify [address]            compare up to 64 instructions with ELF\n",
                    "svd [PERIPH.REG] [sample]   inspect CMSIS-SVD (needs svdFile)\n",
                    "help                        show this help\n",
                    "GDB commands: help CMD, info registers|breakpoints|watchpoints|locals,\n",
                    "p EXPR / p/x EXPR, x/4wx ADDR, bt, list, disas, break/continue/step,\n",
                    "watch EXPR, set $REG=VALUE; prefix /gdb or -exec when needed\n",
                    "1-4 switch views   R refresh   C copy   Esc close",
                ));
            }
            _ => {
                bail!("use help")
            }
        }
        Ok(out)
    }
}
