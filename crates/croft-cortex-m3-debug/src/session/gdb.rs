//! GDB CLI 风格调试控制台命令（Cortex-M3 原生实现，不依赖外部 GDB）。
//!
//! 命令识别规则与 `croft-gdb-mi` 保持一致：支持直接输入常见调试命令、
//! `/gdb <命令>` 与 `-exec <命令>` 前缀；普通表达式仍交给表达式求值器。
//! 命令输出通过 DAP `output`（category `console`）事件送到前端，效果与
//! `arm-none-eabi-gdb` 桥接一致；Cortex-M3 专用视图命令仍由 `views` 处理。
use super::breakpoints::BpKind;
use super::values::{Item, reg_key};
use super::*;
use std::fmt::Write;

/// 直接输入的常见 GDB CLI 命令名（含常用缩写）。未列出的命令可用
/// `/gdb <命令>` 或 `-exec <命令>` 显式执行；普通表达式仍走表达式求值。
const GDB_COMMAND_WORDS: &[&str] = &[
    "add-symbol-file",
    "advance",
    "apropos",
    "attach",
    "aw",
    "awatch",
    "b",
    "backtrace",
    "break",
    "bt",
    "c",
    "call",
    "catch",
    "cd",
    "checkpoint",
    "clear",
    "commands",
    "compare-sections",
    "complete",
    "condition",
    "cont",
    "continue",
    "core-file",
    "d",
    "delete",
    "detach",
    "dir",
    "directory",
    "disas",
    "disasm",
    "disassemble",
    "display",
    "down",
    "dump",
    "enable",
    "end",
    "environment",
    "eval",
    "examine",
    "f",
    "file",
    "fin",
    "finish",
    "focus",
    "frame",
    "generate-core-file",
    "h",
    "handle",
    "hbreak",
    "help",
    "i",
    "if",
    "ignore",
    "info",
    "interrupt",
    "j",
    "jump",
    "k",
    "kill",
    "l",
    "layout",
    "list",
    "load",
    "maint",
    "maintenance",
    "macro",
    "macros",
    "mo",
    "monitor",
    "n",
    "next",
    "nexti",
    "ni",
    "o",
    "output",
    "p",
    "pi",
    "print",
    "printf",
    "python",
    "python-interactive",
    "pwd",
    "q",
    "quit",
    "r",
    "rbreak",
    "rc",
    "record",
    "restore",
    "return",
    "reverse-continue",
    "reverse-finish",
    "reverse-next",
    "reverse-nexti",
    "reverse-step",
    "reverse-stepi",
    "rn",
    "rni",
    "rs",
    "rsi",
    "run",
    "rw",
    "rwatch",
    "s",
    "select-frame",
    "set",
    "shell",
    "show",
    "si",
    "signal",
    "source",
    "start",
    "starti",
    "step",
    "stepi",
    "symbol-file",
    "target",
    "tbreak",
    "terminate",
    "thbreak",
    "thread",
    "threads",
    "tui",
    "u",
    "undisplay",
    "unset",
    "until",
    "up",
    "w",
    "wa",
    "watch",
    "where",
    "while",
    "winheight",
    "x",
];

/// 无参数时也按 GDB CLI 命令执行的常用调试指令。
const GDB_BARE_COMMANDS: &[&str] = &[
    "backtrace",
    "bt",
    "c",
    "cont",
    "continue",
    "d",
    "delete",
    "disas",
    "disasm",
    "disassemble",
    "down",
    "f",
    "fin",
    "finish",
    "frame",
    "l",
    "list",
    "n",
    "next",
    "nexti",
    "ni",
    "s",
    "si",
    "step",
    "stepi",
    "up",
    "where",
];

/// 支持 `/` 格式修饰的 GDB 命令（如 `p/x expr`、`x/4i addr`）。
const FORMAT_GDB_COMMANDS: &[&str] = &["p", "print", "x", "examine"];

/// 调试控制台禁止执行的逃逸到本机 shell/脚本解释器的命令。
const FORBIDDEN_GDB_COMMANDS: &[&str] = &[
    "commands",
    "compile",
    "define",
    "document",
    "eval",
    "guile",
    "guile-repl",
    "if",
    "pi",
    "python",
    "python-interactive",
    "source",
    "shell",
    "while",
];

/// GDB 中会执行脚本/代码的短缩写；无参数时仍按同名变量求值。
const FORBIDDEN_GDB_ALIASES: &[&str] = &["doc", "ev", "py", "so"];

pub(super) fn forbidden_gdb_console_command(line: &str, bare_alias_ok: bool) -> bool {
    let line = line.trim_start();
    if line.starts_with('!') {
        return true;
    }
    let mut parts = line.splitn(2, |c: char| c.is_whitespace() || c == '/');
    let word = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest = parts.next().unwrap_or("").trim();
    if FORBIDDEN_GDB_COMMANDS.contains(&word.as_str()) {
        return true;
    }
    FORBIDDEN_GDB_ALIASES.contains(&word.as_str()) && (!bare_alias_ok || !rest.is_empty())
}

/// 判断调试控制台输入是否按 GDB CLI 命令执行，并返回实际命令文本。
pub(super) fn gdb_console_command(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    for prefix in ["/gdb", "-exec"] {
        if let Some(rest) = input.strip_prefix(prefix)
            && rest.chars().next().is_some_and(char::is_whitespace)
        {
            let line = rest.trim();
            return (!line.is_empty()).then(|| line.to_string());
        }
    }
    if forbidden_gdb_console_command(input, true) {
        return Some(input.to_string());
    }
    looks_like_gdb_command(input).then(|| input.to_string())
}

pub(super) fn console_line(input: &str) -> Result<Option<String>> {
    let Some(line) = gdb_console_command(input) else {
        return Ok(None);
    };
    ensure!(
        !forbidden_gdb_console_command(&line, false),
        "command not allowed: shell/source/python/eval are disabled in the debug console"
    );
    Ok(Some(line))
}

fn looks_like_gdb_command(input: &str) -> bool {
    let cut = input
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(input.len());
    let base = &input[..cut];
    if base.is_empty() || !GDB_COMMAND_WORDS.contains(&base) {
        return false;
    }
    let tail = &input[cut..];
    // `cd` 会改变 Croft 进程工作目录，不在调试会话内执行；但 `cd /tmp` 以 `/`
    // 开头，不能落入格式/表达式过滤被误当表达式，统一识别为命令后明确拒绝。
    if matches!(base, "cd" | "pwd") {
        return true;
    }
    if let Some(format_tail) = tail.strip_prefix('/') {
        if !FORMAT_GDB_COMMANDS.contains(&base) {
            return false;
        }
        let mut parts = format_tail.splitn(2, char::is_whitespace);
        let fmt = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        if fmt.is_empty() || arg.is_empty() || !fmt.chars().any(|c| c.is_ascii_alphabetic()) {
            return false;
        }
        // `p/x *(int*)0x...` 这类带格式后缀且参数非空的输入是明确的 GDB
        // 打印命令；参数可以以 `*`/`&`/`(` 等运算符开头。
        return true;
    }
    let rest = tail.trim_start();
    // print/examine 的参数可以是任意表达式（`p &x`、`p *ptr`、`p (int)x`、
    // `x/4wx &counter`）；与 GDB 一致，带参数的 `p`/`x` 优先生效，同名变量用
    // `p x` 读取。
    if matches!(base, "p" | "print" | "output" | "o" | "x" | "examine") && !rest.is_empty() {
        return true;
    }
    // `list -` / `list +` 用于翻页，不能因为以 `-`/`+` 开头当成表达式。
    if matches!(base, "l" | "list") && matches!(rest, "-" | "+") {
        return true;
    }
    // watchpoint 的参数本身就是被监视表达式（如 `-l x`、`*ptr`、`&x`），
    // 即使以运算符开头也按 GDB 命令执行；否则会被误当作同名变量表达式。
    if matches!(
        base,
        "watch" | "rwatch" | "awatch" | "wa" | "rw" | "aw" | "w"
    ) {
        return !rest.is_empty();
    }
    // `set {int}0x... = 1`、`set *(int*)0x... = 1`、`set $r0 = 1` 的参数是
    // 左值形态，不按表达式误判。
    if base == "set"
        && (rest.starts_with('{')
            || rest.starts_with('$')
            || rest.starts_with('*')
            || rest.starts_with('('))
    {
        return true;
    }
    // `b *0x...` / `break *$pc` / `clear *0x...` 这类明确以地址字面量或寄存器
    // 开头的写法常见，即使参数以 `*` 开头也按断点命令处理（`b * x` 仍按表达式）。
    if matches!(base, "b" | "break" | "hbreak" | "tbreak" | "clear")
        && let Some(addr) = rest.strip_prefix('*')
        && (addr.starts_with('$') || addr.as_bytes().first().is_some_and(|b| b.is_ascii_digit()))
    {
        return true;
    }
    if rest.is_empty() {
        return GDB_BARE_COMMANDS.contains(&base);
    }
    !looks_like_expression_tail(rest)
}

fn looks_like_expression_tail(rest: &str) -> bool {
    rest.starts_with([
        '=', '+', '-', '*', '/', '%', '&', '|', '^', '~', '<', '>', '!', '?', ':', '[', '(', '{',
    ])
}

fn split_word(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    (&s[..end], s[end..].trim_start())
}

impl Session {
    /// 执行一条已识别的 GDB CLI 命令。输出通过 `output` 事件送到控制台，
    /// 返回是否会恢复目标运行（调用方据此在 evaluate 响应中带 `running`）。
    pub(super) fn gdb_command(&mut self, line: &str, frame: usize) -> Result<bool> {
        let frame = self.cli_frame.unwrap_or(frame);
        let raw = line.trim();
        let (word, rest) = split_word(raw);
        let lower = word.to_ascii_lowercase();
        let (base, tail): (String, String) = if let Some((base, fmt)) = lower.split_once('/') {
            ensure!(
                matches!(base, "p" | "print" | "x" | "examine"),
                "format modifier is not supported for `{base}`"
            );
            let tail = if rest.is_empty() {
                format!("/{fmt}")
            } else {
                format!("/{fmt} {rest}")
            };
            (base.to_string(), tail)
        } else {
            (lower, rest.to_string())
        };
        let (text, running) = self.dispatch_console(&base, &tail, frame)?;
        if running {
            self.events.push((
                "continued",
                json!({"threadId":1,"allThreadsContinued":true}),
            ));
        }
        if !text.is_empty() {
            let text = if text.ends_with('\n') {
                text
            } else {
                format!("{text}\n")
            };
            self.events
                .push(("output", json!({"category":"console","output":text})));
        }
        Ok(running)
    }

    fn dispatch_console(&mut self, word: &str, rest: &str, frame: usize) -> Result<(String, bool)> {
        match word {
            "p" | "print" => Ok((self.cmd_print(rest, frame, true)?, false)),
            "output" | "o" => Ok((self.cmd_print(rest, frame, false)?, false)),
            "x" | "examine" => Ok((self.cmd_examine(rest, frame)?, false)),
            "b" | "break" | "hbreak" => Ok((self.cmd_break(rest, frame, word == "hbreak")?, false)),
            "tbreak" => bail!("temporary breakpoints are not supported; use break and delete"),
            "clear" => Ok((self.cmd_clear(rest, frame)?, false)),
            "d" | "delete" => Ok((self.cmd_delete(rest)?, false)),
            "condition" => Ok((self.cmd_condition(rest)?, false)),
            "ignore" => Ok((self.cmd_ignore(rest)?, false)),
            "watch" | "w" | "rwatch" | "rw" | "awatch" | "wa" | "aw" => {
                Ok((self.cmd_watch(word, rest, frame)?, false))
            }
            "info" | "i" => Ok((self.cmd_info(rest, frame)?, false)),
            "bt" | "backtrace" | "where" => Ok((self.cmd_backtrace(rest)?, false)),
            "frame" | "f" => Ok((self.cmd_frame(rest)?, false)),
            "up" => Ok((self.cmd_frame_dir(rest, 1)?, false)),
            "down" => Ok((self.cmd_frame_dir(rest, -1)?, false)),
            "list" | "l" => Ok((self.cmd_list(rest, frame)?, false)),
            "disas" | "disassemble" | "disasm" => {
                Ok((self.cmd_disassemble(rest, frame, word == "disasm")?, false))
            }
            "c" | "cont" | "continue" => {
                self.handle("continue", &json!({}))?;
                Ok((String::from("Continuing."), true))
            }
            "n" | "next" => {
                self.handle("next", &json!({}))?;
                Ok((String::new(), true))
            }
            "ni" | "nexti" => {
                self.handle("next", &json!({"granularity":"instruction"}))?;
                Ok((String::new(), true))
            }
            "s" | "step" => {
                self.handle("stepIn", &json!({}))?;
                Ok((String::new(), true))
            }
            "si" | "stepi" => {
                self.handle("stepIn", &json!({"granularity":"instruction"}))?;
                Ok((String::new(), true))
            }
            "fin" | "finish" => {
                self.handle("stepOut", &json!({}))?;
                Ok((String::new(), true))
            }
            "set" => Ok((self.cmd_set(rest, frame)?, false)),
            "help" | "h" => Ok((self.cmd_help(rest)?, false)),
            "monitor" | "mo" => Ok((self.cmd_monitor(rest)?, false)),
            "shell" | "!" | "python" | "python-interactive" | "pi" | "py" | "source" | "so"
            | "eval" | "ev" | "define" | "document" | "doc" | "commands" | "compile" | "guile"
            | "guile-repl" | "if" | "while" => bail!(
                "command not allowed: shell/source/python/eval are disabled in the debug console"
            ),
            "run" | "r" | "start" | "starti" | "attach" | "target" | "file" | "symbol-file"
            | "add-symbol-file" | "load" | "kill" | "k" | "quit" | "q" | "detach" | "core-file"
            | "generate-core-file" | "signal" | "jump" | "j" | "return" | "rn" | "call"
            | "printf" | "display" | "undisplay" | "disable" | "enable" | "dprintf" | "until"
            | "u" | "advance" | "cd" | "pwd" => {
                bail!("command not supported in Cortex-M3 attach session: {word}")
            }
            _ => bail!("unsupported GDB command: {word}"),
        }
    }

    fn cmd_help(&mut self, rest: &str) -> Result<String> {
        let topic = rest.trim().to_ascii_lowercase();
        if topic.is_empty() {
            return Ok(String::from(
                "Cortex-M3 GDB console: type `help TOPIC` for details.\n\
                 Execution: continue/c, next/n, step/s, nexti/ni, stepi/si, finish/fin\n\
                 Breakpoints: break/b, hbreak, clear, delete/d, condition, ignore,\n\
                 watch/rwatch/awatch, info breakpoints, info watchpoints\n\
                 Inspect: print/p, x/examine, info registers, info locals/args,\n\
                 info frame/line/threads/target/sources/functions/symbol, bt, list,\n\
                 frame/f, up, down, disassemble/disas/disasm, set\n\
                 Prefix any GDB command with /gdb or -exec when needed.\n",
            ));
        }
        let text = match topic.as_str() {
            "break" | "b" | "breakpoints" => {
                "Set a breakpoint: break LOCATION [if CONDITION]\n\
                 LOCATION is a function, file:line, line or *address.\n"
            }
            "hbreak" => "Hardware breakpoint: hbreak LOCATION [if CONDITION].\n",
            "delete" | "d" => {
                "Delete breakpoints/watchpoints: delete [NUMBER...]; no argument deletes all.\n"
            }
            "clear" => "Clear breakpoints at a location: clear LOCATION.\n",
            "condition" => "Set a breakpoint condition: condition NUMBER EXPR.\n",
            "ignore" => "Ignore the next COUNT hits: ignore NUMBER COUNT.\n",
            "watch" | "rwatch" | "awatch" | "wa" | "rw" | "aw" => {
                "Watch memory: watch [-l] EXPR, rwatch EXPR, awatch EXPR.\n"
            }
            "info" | "i" => {
                "Show state: info registers [NAME...], info breakpoints, info watchpoints,\n\
                 info locals, info args, info variables, info threads, info frame,\n\
                 info line [LOCATION], info target, info sources, info functions,\n\
                 info symbol ADDRESS, info address SYMBOL.\n"
            }
            "print" | "p" | "output" => {
                "Print an expression: print[/x|/d|/u|/t|/o|/a|/c|/s|/f] EXPR.\n"
            }
            "x" | "examine" => {
                "Examine memory: x/[COUNT][FORMAT][UNIT] ADDRESS\n\
                 formats: x d u o t a c s i; units: b h w g.\n\
                 x/COUNTs ADDRESS reads COUNT NUL-terminated C strings.\n"
            }
            "set" => {
                "Modify state: set $REG = VALUE; set {TYPE}ADDRESS = VALUE;\n\
                 set var EXPR = VALUE; set variable EXPR = VALUE.\n"
            }
            "list" | "l" => "List source: list [LINE | FILE:LINE | FUNCTION].\n",
            "disassemble" | "disas" | "disasm" => {
                "Disassemble: disassemble [START[,END]] or x/i ADDRESS.\n"
            }
            "backtrace" | "bt" | "where" => "Show the call stack: bt / backtrace / where.\n",
            "frame" | "f" | "up" | "down" => "Select a stack frame: frame N, up [N], down [N].\n",
            "continue" | "c" | "step" | "s" | "next" | "n" | "finish" | "fin" | "stepi" | "si"
            | "nexti" | "ni" => {
                "Resume execution: continue/c, step/s, stepi/si, next/n, nexti/ni, finish/fin.\n"
            }
            "monitor" | "mo" => "Send a monitor command: monitor version (needs allowMonitor).\n",
            "help" | "h" => "Type help for the Cortex-M3 command summary.\n",
            _ => bail!("Undefined command: \"{topic}\""),
        };
        Ok(text.to_string())
    }

    fn cmd_monitor(&mut self, rest: &str) -> Result<String> {
        let cmd = rest.trim();
        ensure!(!cmd.is_empty(), "monitor requires a command");
        ensure!(
            self.monitor,
            "monitor is disabled; set allowMonitor=true in launch.json"
        );
        if cmd == "version" {
            let mut v = self.c.version()?;
            if !v.ends_with('\n') {
                v.push('\n');
            }
            return Ok(v);
        }
        bail!("monitor command not allowed; only `monitor version` is supported")
    }
}

fn mask64(bits: usize) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else if bits == 0 {
        0
    } else {
        (1u64 << bits) - 1
    }
}

fn signed_value(v: u64, bits: usize) -> i64 {
    let bits = bits.clamp(1, 64);
    let v = v & mask64(bits);
    if bits < 64 && v & (1 << (bits - 1)) != 0 {
        (v | !mask64(bits)) as i64
    } else {
        v as i64
    }
}

fn char_escape(c: u8) -> String {
    match c {
        b'\n' => String::from("\\n"),
        b'\r' => String::from("\\r"),
        b'\t' => String::from("\\t"),
        b'\\' => String::from("\\\\"),
        b'\'' => String::from("\\'"),
        0x20..=0x7e => (c as char).to_string(),
        _ => format!("\\x{c:02x}"),
    }
}

fn escape_c_string(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\x{b:02x}")),
        }
    }
    out
}

fn format_float(ty: &crate::locals::Type, v: u64) -> String {
    if ty.float && ty.size == 8 {
        format!("{}", f64::from_bits(v))
    } else if ty.float && ty.size == 4 {
        format!("{}", f32::from_bits(v as u32))
    } else {
        format!("{}", f32::from_bits(v as u32))
    }
}

fn parse_format_prefix(rest: &str) -> Result<(Option<char>, &str)> {
    let s = rest.trim_start();
    if let Some(after) = s.strip_prefix('/') {
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        let spec = &after[..end];
        let arg = after[end..].trim();
        let fmt = spec
            .chars()
            .map(|c| c.to_ascii_lowercase())
            .find(|c| matches!(c, 'x' | 'd' | 'u' | 'o' | 't' | 'a' | 'c' | 's' | 'f' | 'i'));
        Ok((fmt, arg))
    } else {
        Ok((None, s))
    }
}

fn parse_x_spec(spec: &str) -> Result<(usize, char, usize)> {
    ensure!(!spec.is_empty(), "empty x format");
    let mut digits = String::new();
    let mut fmt = None;
    let mut unit = None;
    for c in spec.chars() {
        let l = c.to_ascii_lowercase();
        if l.is_ascii_digit() {
            digits.push(l);
            ensure!(digits.len() <= 4, "invalid x count");
        } else if matches!(l, 'b' | 'h' | 'w' | 'g') {
            unit = Some(match l {
                'b' => 1,
                'h' => 2,
                'w' => 4,
                _ => 8,
            });
        } else if matches!(l, 'x' | 'd' | 'u' | 'o' | 't' | 'a' | 'c' | 's' | 'i' | 'f') {
            ensure!(fmt.is_none(), "duplicate x format");
            fmt = Some(l);
        } else {
            bail!("bad x format `{c}`");
        }
    }
    let fmt = fmt.unwrap_or('x');
    let count = if digits.is_empty() {
        if matches!(fmt, 'i' | 's') { 1 } else { 4 }
    } else {
        digits.parse::<usize>()?
    };
    ensure!((1..=256).contains(&count), "invalid x count");
    let unit = match fmt {
        'i' => 2,
        's' => 1,
        'c' => unit.unwrap_or(1),
        _ => unit.unwrap_or(4),
    };
    Ok((count, fmt, unit))
}

impl Session {
    pub(super) fn address_expr(&mut self, expr: &str, frame: usize) -> Result<u32> {
        let expr = expr.trim();
        ensure!(!expr.is_empty(), "missing address");
        let item = self
            .expression(expr, frame)
            .with_context(|| format!("cannot evaluate address `{expr}`"))?;
        let value = match self.numeric(&item) {
            Ok(v) => v,
            Err(_) => item
                .addr
                .map(u64::from)
                .with_context(|| format!("cannot use `{expr}` as an address"))?,
        };
        u32::try_from(value).context("address outside 32-bit address space")
    }

    fn format_address(&self, addr: u32) -> String {
        if let Some((&start, (name, len))) = self.img.funcs.range(..=addr).next_back()
            && u64::from(addr - start) < *len
        {
            let off = addr - start;
            return if off == 0 {
                format!("0x{addr:x} <{name}>")
            } else {
                format!("0x{addr:x} <{name}+{off:#x}>")
            };
        }
        format!("0x{addr:x}")
    }

    fn item_bits(&self, item: &Item, is_pointer: bool) -> usize {
        if is_pointer {
            return 32;
        }
        let size = self.img.locals.size(item.ty).unwrap_or(4).clamp(1, 8);
        size * 8
    }

    /// 读取一个 C 字符串，返回文本和下一个字符串的起始地址（包含结尾 NUL）。
    fn read_cstring(&mut self, addr: u32, max: usize) -> Result<(String, u32)> {
        let max = max.clamp(1, 4096);
        let mut out = Vec::with_capacity(max.min(256));
        let mut p = addr;
        let mut next = addr;
        while out.len() < max {
            let want = (max - out.len()).min(64);
            let chunk = match self.read(p, want, false, false) {
                Ok(b) => b,
                Err(_) => self.read(p, 1, false, false)?,
            };
            if let Some(pos) = chunk.iter().position(|&b| b == 0) {
                out.extend_from_slice(&chunk[..pos]);
                next = p
                    .checked_add(pos as u32)
                    .and_then(|a| a.checked_add(1))
                    .context("string address overflow")?;
                break;
            }
            out.extend_from_slice(&chunk);
            p = p
                .checked_add(chunk.len() as u32)
                .context("string address overflow")?;
            next = p;
        }
        Ok((String::from_utf8_lossy(&out).into_owned(), next))
    }

    fn default_value_text(
        &mut self,
        item: &Item,
        ty: &crate::locals::Type,
        is_pointer: bool,
        v: u64,
    ) -> String {
        let bits = self.item_bits(item, is_pointer);
        if !ty.enums.is_empty() {
            let key = signed_value(v, bits);
            if let Some(name) = ty.enums.get(&key) {
                return format!("{name} ({v})");
            }
            if let Some(name) = ty.enums.get(&(v as i64)) {
                return format!("{name} ({v})");
            }
        }
        if ty.float {
            return format_float(ty, v);
        }
        if is_pointer {
            return self.format_address(v as u32);
        }
        if ty.name == "char" || ty.name == "signed char" {
            return format!(
                "{} '{}'",
                signed_value(v, bits),
                char_escape((v & 0xff) as u8)
            );
        }
        if ty.signed {
            format!("{}", signed_value(v, bits))
        } else {
            format!("{}", v & mask64(bits))
        }
    }

    fn non_scalar_text(&self, item: &Item, ty: &crate::locals::Type) -> String {
        if let Some(n) = ty.array {
            return format!("{}[{}]", ty.name, n);
        }
        if !ty.members.is_empty() {
            return format!("{} {{...}}", ty.name);
        }
        if let Some(addr) = item.addr {
            return format!("0x{addr:x}");
        }
        if !ty.name.is_empty() {
            return format!("<{}>", ty.name);
        }
        String::from("<unavailable>")
    }

    fn format_item(&mut self, item: &Item, fmt: Option<char>) -> Result<String> {
        let ty = self.img.locals.ty(item.ty).cloned().unwrap_or_default();
        let is_pointer = ty.pointer || item.pointer_to.is_some();
        if fmt == Some('s') {
            let addr = if is_pointer {
                u32::try_from(self.numeric(item)?).context("string address out of range")?
            } else {
                item.addr.context("expression is not a string address")?
            };
            let (text, _) = self.read_cstring(addr, 256)?;
            return Ok(format!("\"{}\"", escape_c_string(&text)));
        }
        let numeric = self.numeric(item);
        let bits = self.item_bits(item, is_pointer);
        match (fmt, numeric) {
            (Some('x'), Ok(v)) => Ok(format!("0x{:x}", v & mask64(bits))),
            (Some('d'), Ok(v)) => Ok(format!("{}", signed_value(v, bits))),
            (Some('u'), Ok(v)) => Ok(format!("{}", v & mask64(bits))),
            (Some('o'), Ok(v)) => Ok(format!("0{:o}", v & mask64(bits))),
            (Some('t'), Ok(v)) => Ok(format!("{:b}", v & mask64(bits))),
            (Some('c'), Ok(v)) => Ok(format!("{} '{}'", v & 0xff, char_escape((v & 0xff) as u8))),
            (Some('a'), Ok(v)) => Ok(self.format_address(v as u32)),
            (Some('f'), Ok(v)) => Ok(format_float(&ty, v)),
            (Some('i'), Ok(v)) => Ok(self.format_address(v as u32)),
            (Some(other), Err(_)) => {
                if item.addr.is_some() || !ty.members.is_empty() || ty.array.is_some() {
                    Ok(self.non_scalar_text(item, &ty))
                } else {
                    bail!("unsupported print format /{other}")
                }
            }
            (Some(other), Ok(_)) => bail!("unsupported print format /{other}"),
            (None, Ok(v)) => Ok(self.default_value_text(item, &ty, is_pointer, v)),
            (None, Err(_)) => Ok(self.non_scalar_text(item, &ty)),
        }
    }

    fn cmd_print(&mut self, rest: &str, frame: usize, record: bool) -> Result<String> {
        let (fmt, expr) = parse_format_prefix(rest)?;
        ensure!(!expr.is_empty(), "expression required");
        let item = self.expression(expr, frame)?;
        let value = self.format_item(&item, fmt)?;
        let mut out = String::new();
        if record {
            let idx = self.history.len() + 1;
            let numeric = self.numeric(&item).ok();
            self.history.push(numeric);
            writeln!(out, "${idx} = {value}")?;
        } else {
            writeln!(out, "{value}")?;
        }
        Ok(out)
    }

    fn lookup_disasm(&mut self, pc: u32) -> Result<(Vec<u8>, String)> {
        if let Some(b) = self.img.code.get(&pc).cloned() {
            let data = match self.read(pc, b.len(), true, false) {
                Ok(d) if d == b => d,
                Ok(_) => bail!("target differs from ELF at {pc:#x}"),
                Err(_) => b,
            };
            let dis = image::dis(&data);
            return Ok((data, dis));
        }
        let data = self
            .read(pc, 4, false, false)
            .or_else(|_| self.read(pc, 2, false, false))?;
        let len = image::instruction_len(&data);
        let bytes = data[..len].to_vec();
        let dis = image::dis(&bytes);
        Ok((bytes, dis))
    }

    fn cmd_examine(&mut self, rest: &str, frame: usize) -> Result<String> {
        let s = rest.trim();
        ensure!(!s.is_empty(), "x requires an address");
        let (fmt, unit, count, addr_expr) = if let Some(after) = s.strip_prefix('/') {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            let spec = &after[..end];
            let addr_expr = after[end..].trim();
            ensure!(!addr_expr.is_empty(), "x requires an address");
            let (count, fmt, unit) = parse_x_spec(spec)?;
            (fmt, unit, count, addr_expr)
        } else {
            // 兼容旧用法 `x ADDRESS [BYTES]`：只有恰好两个空白分隔 token、
            // 首项不是独立运算符（如 `x + 1` 的 `+`）且末项是数字时，才把
            // 末项当作字节数；否则整体按地址表达式交给 GDB `x` 命令语义。
            let toks: Vec<&str> = s.split_whitespace().collect();
            let operator = matches!(
                toks[0],
                "=" | "+"
                    | "-"
                    | "*"
                    | "/"
                    | "%"
                    | "&"
                    | "|"
                    | "^"
                    | "~"
                    | "<"
                    | ">"
                    | "!"
                    | "?"
                    | ":"
                    | "["
                    | "("
                    | "{"
                    | "&&"
                    | "||"
                    | "=="
                    | "!="
                    | "<="
                    | ">="
                    | "<<"
                    | ">>"
            );
            if toks.len() == 2
                && !operator
                && let Ok(n) = toks[1].parse::<usize>()
            {
                ensure!((1..=256).contains(&n), "invalid x count");
                ('x', 1usize, n, toks[0])
            } else {
                // 与 GDB 默认 `x ADDRESS` 一致：4 个 32 位字。
                ('x', 4usize, 4usize, s)
            }
        };
        let addr = self.address_expr(addr_expr, frame)?;
        let mut out = String::new();
        if fmt == 's' {
            // 与 GDB `x/COUNTs ADDR` 一致：按 NUL 结尾依次读取 COUNT 个字符串。
            let mut p = addr;
            for _ in 0..count {
                let (text, next) = self.read_cstring(p, 256)?;
                writeln!(out, "0x{p:08x}: \"{}\"", escape_c_string(&text))?;
                if next <= p {
                    break;
                }
                p = next;
            }
            return Ok(out);
        }
        if fmt == 'i' {
            let mut pc = addr;
            for _ in 0..count {
                let (bytes, dis) = self.lookup_disasm(pc)?;
                let marker = if pc == self.pc() { "=>" } else { "  " };
                writeln!(out, "{marker} {}:  {dis}", self.format_address(pc))?;
                pc = pc
                    .checked_add(bytes.len() as u32)
                    .context("address overflow")?;
            }
            return Ok(out);
        }
        let per_line = (16 / unit.max(1)).max(1);
        let mut left = count;
        let mut p = u64::from(addr);
        while left > 0 {
            let n = per_line.min(left);
            write!(out, "0x{:08x}:", p as u32)?;
            for _ in 0..n {
                let a = u32::try_from(p).context("address overflow")?;
                let data = self.read(a, unit, false, false)?;
                let mut buf = [0u8; 8];
                buf[..data.len()].copy_from_slice(&data);
                let v = u64::from_le_bytes(buf);
                let bits = unit * 8;
                let text = match fmt {
                    'x' => format!("0x{:0width$x}", v & mask64(bits), width = unit * 2),
                    'd' => format!("{}", signed_value(v & mask64(bits), bits)),
                    'u' => format!("{}", v & mask64(bits)),
                    'o' => format!("0{:o}", v & mask64(bits)),
                    't' => format!("{:b}", v & mask64(bits)),
                    'a' => self.format_address(v as u32),
                    'c' => format!("0x{:02x} '{}'", v & 0xff, char_escape((v & 0xff) as u8)),
                    'f' => format!("{}", f32::from_bits(v as u32)),
                    _ => format!("0x{:x}", v & mask64(bits)),
                };
                write!(out, " {text}")?;
                p += unit as u64;
                left -= 1;
            }
            out.push('\n');
        }
        Ok(out)
    }
}

impl Session {
    fn current_source_path(&self, frame: usize) -> Result<String> {
        let (pc, _) = self.frame(frame)?;
        let (path, _) = self.img.line(pc).context("no source line at current PC")?;
        Ok(path.to_string_lossy().into_owned())
    }

    fn resolve_source_path(&self, file: &str) -> Result<String> {
        let file = file.trim();
        let mut candidates: Vec<String> = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for v in self.img.lines.values().flatten() {
            let p = v.0.to_string_lossy().into_owned();
            if seen.insert(p.clone()) {
                candidates.push(p);
            }
        }
        let direct = std::path::Path::new(file);
        if direct.is_absolute() {
            let canon = std::fs::canonicalize(direct).ok();
            if let Some(p) = candidates.iter().find(|p| {
                *p == file
                    || canon
                        .as_deref()
                        .is_some_and(|c| std::fs::canonicalize(p).ok().as_deref() == Some(c))
            }) {
                return Ok(p.clone());
            }
            if direct.is_file() {
                return Ok(file.to_string());
            }
            bail!("No source file named {file}.");
        }
        let tail = format!("/{}", file.trim_start_matches("./"));
        let matches: Vec<&String> = candidates
            .iter()
            .filter(|p| p.as_str() == file || p.ends_with(&tail))
            .collect();
        match matches.len() {
            1 => Ok(matches[0].clone()),
            0 => bail!("No source file named {file}."),
            _ => bail!("Source file `{file}` is ambiguous."),
        }
    }

    fn resolve_break_location(
        &mut self,
        loc: &str,
        frame: usize,
        cond: Option<&str>,
    ) -> Result<(BpKind, Vec<u32>, String, Value)> {
        if let Some(addr_expr) = loc.strip_prefix('*') {
            let raw = self.address_expr(addr_expr.trim(), frame)?;
            // 与 GDB 一致，函数/Thumb 地址的最低位为 Thumb 标记，取指令边界。
            let addr = if raw & 1 == 1 && !self.img.code.contains_key(&raw) {
                raw & !1
            } else {
                raw
            };
            ensure!(
                self.img.code.contains_key(&addr),
                "No code at *{addr:#x} (not an ELF instruction boundary)"
            );
            let mut spec = json!({"instructionReference": format!("{addr:#010x}")});
            if let Some(c) = cond {
                spec["condition"] = json!(c);
            }
            return Ok((
                BpKind::Instruction { address: addr },
                vec![addr],
                String::from("setInstructionBreakpoints"),
                spec,
            ));
        }
        if let Some((file_part, line_part)) = loc.rsplit_once(':')
            && let Ok(line) = line_part.trim().parse::<u64>()
        {
            ensure!(line > 0, "line must be positive");
            let path = if file_part.trim().is_empty() {
                self.current_source_path(frame)?
            } else {
                self.resolve_source_path(file_part.trim())?
            };
            let (points, actual) = self.img.source(&path, line)?;
            ensure!(!points.is_empty(), "no code at {path}:{line}");
            ensure!(points.len() <= 64, "too many locations");
            let mut spec = json!({"line": actual});
            if let Some(c) = cond {
                spec["condition"] = json!(c);
            }
            let key = format!("src:{path}");
            return Ok((
                BpKind::Source {
                    path: path.clone(),
                    line: actual,
                },
                points,
                key,
                spec,
            ));
        }
        if let Ok(line) = loc.parse::<u64>() {
            ensure!(line > 0, "line must be positive");
            let path = self.current_source_path(frame)?;
            let (points, actual) = self.img.source(&path, line)?;
            ensure!(!points.is_empty(), "no code at {path}:{line}");
            ensure!(points.len() <= 64, "too many locations");
            let mut spec = json!({"line": actual});
            if let Some(c) = cond {
                spec["condition"] = json!(c);
            }
            let key = format!("src:{path}");
            return Ok((
                BpKind::Source {
                    path: path.clone(),
                    line: actual,
                },
                points,
                key,
                spec,
            ));
        }
        // 函数名：优先解析到函数入口及其源码首行，与 GDB `break FUNC` 一致。
        let funcs: Vec<(u32, u64)> = self
            .img
            .funcs
            .iter()
            .filter(|(_, v)| v.0 == loc)
            .map(|(p, v)| (*p, v.1))
            .collect();
        ensure!(!funcs.is_empty(), "Function `{loc}` not defined.");
        ensure!(funcs.len() == 1, "Function `{loc}` is ambiguous.");
        let (start, len) = funcs[0];
        ensure!(
            self.img.code.contains_key(&start),
            "Function `{loc}` starts outside ELF code at {start:#x}"
        );
        let end = u64::from(start) + len;
        let first_line = self
            .img
            .lines
            .range(start..)
            .take_while(|(p, _)| u64::from(**p) < end)
            .find_map(|(_, v)| v.as_ref().cloned());
        if let Some((path, line)) = first_line {
            let path = path.to_string_lossy().into_owned();
            let mut spec = json!({"line": line});
            if let Some(c) = cond {
                spec["condition"] = json!(c);
            }
            let key = format!("src:{path}");
            return Ok((BpKind::Source { path, line }, vec![start], key, spec));
        }
        let mut spec = json!({"name": loc});
        if let Some(c) = cond {
            spec["condition"] = json!(c);
        }
        Ok((
            BpKind::Function {
                name: loc.to_string(),
            },
            vec![start],
            String::from("setFunctionBreakpoints"),
            spec,
        ))
    }

    fn cmd_break(&mut self, rest: &str, frame: usize, _hw: bool) -> Result<String> {
        let s = rest.trim();
        ensure!(!s.is_empty(), "break requires a location");
        let (loc, cond) = match s.split_once(" if ") {
            Some((loc, c)) => (loc.trim(), Some(c.trim())),
            None => (s, None),
        };
        ensure!(!loc.is_empty(), "break requires a location");
        if let Some(c) = cond {
            ensure!(!c.is_empty(), "break condition is empty");
            expr::validate(c)?;
        }
        let (kind, points, key, spec) = self.resolve_break_location(loc, frame, cond)?;
        let id = self.add_cli_rule(kind.clone(), points.clone(), key, spec)?;
        let addr = points.first().copied().unwrap_or(0);
        let mut out = String::new();
        match &kind {
            BpKind::Source { path, line } => {
                writeln!(
                    out,
                    "Breakpoint {id} at {addr:#x}: file {path}, line {line}."
                )?;
            }
            BpKind::Function { name } => {
                writeln!(out, "Breakpoint {id} at {addr:#x} <{name}>")?;
            }
            BpKind::Instruction { address } => {
                writeln!(out, "Breakpoint {id} at {address:#x}")?;
            }
        }
        Ok(out)
    }

    fn cmd_clear(&mut self, rest: &str, frame: usize) -> Result<String> {
        let loc = rest.trim();
        ensure!(!loc.is_empty(), "clear requires a location");
        let (kind, _, _, _) = self.resolve_break_location(loc, frame, None)?;
        let removed = self.remove_rules_at(&kind)?;
        if removed.is_empty() {
            bail!("No breakpoint at {}.", kind.describe());
        }
        let mut out = String::new();
        for id in removed {
            writeln!(out, "Deleted breakpoint {id}")?;
        }
        Ok(out)
    }

    fn cmd_delete(&mut self, rest: &str) -> Result<String> {
        let s = rest.trim();
        if s.is_empty() {
            let _ = self.clear_rules()?;
            let _ = self.clear_cli_watches()?;
            return Ok(String::new());
        }
        let mut errors = vec![];
        let mut out = String::new();
        for tok in s.split_whitespace() {
            let id: u32 = match tok.parse() {
                Ok(n) => n,
                Err(_) => {
                    errors.push(format!("Invalid breakpoint number `{tok}`."));
                    continue;
                }
            };
            if self.remove_rule_id(id)?.is_some() {
                writeln!(out, "Deleted breakpoint {id}")?;
                continue;
            }
            if let Some((expr, _)) = self.remove_cli_watch(id)? {
                writeln!(out, "Deleted watchpoint {id}: {expr}")?;
                continue;
            }
            errors.push(format!("No breakpoint number {id}."));
        }
        if !errors.is_empty() {
            bail!("{}", errors.join(" "));
        }
        Ok(out)
    }

    fn cmd_condition(&mut self, rest: &str) -> Result<String> {
        let s = rest.trim();
        ensure!(!s.is_empty(), "condition requires a breakpoint number");
        let (num, cond) = split_word(s);
        let id: u32 = num.parse().context("invalid breakpoint number")?;
        let cond = cond.trim();
        if !cond.is_empty() {
            expr::validate(cond)?;
        }
        let mut found = false;
        for rules in self.rules.values_mut() {
            for r in rules.iter_mut() {
                if r.id != id {
                    continue;
                }
                if cond.is_empty() {
                    if let Some(map) = r.spec.as_object_mut() {
                        map.remove("condition");
                    }
                } else {
                    r.spec["condition"] = json!(cond);
                }
                found = true;
            }
        }
        ensure!(found, "No breakpoint number {id}.");
        if cond.is_empty() {
            Ok(format!("Breakpoint {id} has no condition.\n"))
        } else {
            Ok(format!("Breakpoint {id} condition: {cond}\n"))
        }
    }

    fn cmd_ignore(&mut self, rest: &str) -> Result<String> {
        let s = rest.trim();
        let (num, count) = split_word(s);
        let id: u32 = num.parse().context("invalid breakpoint number")?;
        let count: u64 = count.trim().parse().context("invalid ignore count")?;
        let mut found = false;
        for rules in self.rules.values_mut() {
            for r in rules.iter_mut() {
                if r.id != id {
                    continue;
                }
                if count == 0 {
                    if let Some(map) = r.spec.as_object_mut() {
                        map.remove("hitCondition");
                    }
                } else {
                    r.spec["hitCondition"] = json!(format!("=={}", count + 1));
                }
                found = true;
            }
        }
        ensure!(found, "No breakpoint number {id}.");
        Ok(format!(
            "Will ignore next {count} crossings of breakpoint {id}.\n"
        ))
    }
}

fn split_assignment(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    for i in 0..b.len() {
        if b[i] != b'=' {
            continue;
        }
        let prev = i.checked_sub(1).map(|j| b[j]);
        if matches!(prev, Some(b'=' | b'!' | b'<' | b'>')) {
            continue;
        }
        if b.get(i + 1) == Some(&b'=') {
            continue;
        }
        return Some((&s[..i], &s[i + 1..]));
    }
    None
}

fn to_u32_value(v: u64) -> Result<u32> {
    if v <= u64::from(u32::MAX) {
        return Ok(v as u32);
    }
    let s = v as i64;
    if (-(1i64 << 31)..0).contains(&s) {
        return Ok(s as u32);
    }
    if v >> 32 == 0xffff_ffff {
        return Ok(v as u32);
    }
    bail!("value {v:#x} does not fit in 32 bits")
}

impl Session {
    fn try_watch_symbol(&self, expr: &str) -> Option<(u32, usize)> {
        if expr.is_empty() || !expr.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        let &[(p, n)] = self.img.data.get(expr)?.as_slice() else {
            return None;
        };
        let n = usize::try_from(n).ok()?;
        (matches!(n, 1 | 2 | 4) && p % n as u32 == 0 && self.watch_ram(p, n)).then_some((p, n))
    }

    fn watch_span(&mut self, expr: &str, frame: usize) -> Result<(u32, usize)> {
        if let Ok(item) = self.expression(expr, frame)
            && item.bits.is_none()
            && let Some(addr) = item.addr
            && let Some(size) = self.img.locals.ty(item.ty).map(|t| t.size)
            && matches!(size, 1 | 2 | 4)
            && addr % size as u32 == 0
            && self.watch_ram(addr, size)
        {
            return Ok((addr, size));
        }
        if let Some(span) = self.try_watch_symbol(expr) {
            return Ok(span);
        }
        let item = self
            .expression(expr, frame)
            .with_context(|| format!("cannot watch `{expr}`"))?;
        ensure!(item.bits.is_none(), "cannot watch a bit-field");
        let addr = item
            .addr
            .with_context(|| format!("cannot watch `{expr}`: no memory location"))?;
        let size = self
            .img
            .locals
            .size(item.ty)
            .with_context(|| format!("cannot watch `{expr}`: unknown object size"))?;
        ensure!(
            matches!(size, 1 | 2 | 4),
            "cannot watch `{expr}`: only aligned 1/2/4-byte objects are supported"
        );
        ensure!(
            addr % size as u32 == 0,
            "cannot watch `{expr}`: unaligned address {addr:#x}"
        );
        ensure!(
            self.watch_ram(addr, size),
            "cannot watch `{expr}`: address {addr:#x} is outside RAM"
        );
        Ok((addr, size))
    }

    fn cmd_watch(&mut self, word: &str, rest: &str, frame: usize) -> Result<String> {
        let kind = match word {
            "watch" | "w" => 2u8,
            "rwatch" | "rw" => 3u8,
            "awatch" | "wa" | "aw" => 4u8,
            _ => bail!("invalid watch command"),
        };
        let mut expr = rest.trim();
        for prefix in ["-location ", "-l "] {
            if let Some(r) = expr.strip_prefix(prefix) {
                expr = r.trim();
                break;
            }
        }
        ensure!(!expr.is_empty(), "{word} requires an expression");
        let (addr, size) = self.watch_span(expr, frame)?;
        let id = self.add_cli_watch(expr.to_string(), kind, addr, size as u32)?;
        let label = match kind {
            3 => "Hardware read watchpoint",
            4 => "Hardware access watchpoint",
            _ => "Hardware watchpoint",
        };
        Ok(format!("{label} {id}: {expr}\n"))
    }

    fn cmd_set(&mut self, rest: &str, frame: usize) -> Result<String> {
        let s = rest.trim();
        ensure!(!s.is_empty(), "set requires a subcommand");
        let (first, tail) = split_word(s);
        let first_l = first.to_ascii_lowercase();
        if matches!(
            first_l.as_str(),
            "pagination"
                | "confirm"
                | "print"
                | "height"
                | "width"
                | "listsize"
                | "language"
                | "disassembly-flavor"
                | "architecture"
                | "endian"
                | "arm"
                | "complaints"
                | "verbose"
                | "editing"
                | "history"
                | "logging"
                | "remotetimeout"
                | "step-mode"
        ) {
            return Ok(String::new());
        }
        if first_l == "variable" || first_l == "var" {
            return self.cmd_set_value(tail.trim(), frame);
        }
        if first_l.starts_with('$')
            || first_l.starts_with('{')
            || first_l.starts_with('*')
            || first_l.starts_with('(')
            || s.contains('=')
        {
            return self.cmd_set_value(s, frame);
        }
        if matches!(
            first_l.as_str(),
            "args"
                | "environment"
                | "substitute-path"
                | "sysroot"
                | "target"
                | "remote"
                | "serial"
                | "tcp"
                | "follow-fork-mode"
                | "detach-on-fork"
                | "schedule-multiple"
                | "non-stop"
                | "mi"
        ) {
            bail!("unsupported setting `{first}` in Cortex-M3 attach session");
        }
        bail!("unsupported setting `{first}`");
    }

    fn cmd_set_value(&mut self, expr: &str, frame: usize) -> Result<String> {
        let (lhs, rhs) = split_assignment(expr).context("set requires `lhs = value`")?;
        let lhs = lhs.trim();
        let rhs = rhs.trim();
        ensure!(
            !lhs.is_empty() && !rhs.is_empty(),
            "set requires `lhs = value`"
        );
        if let Some(reg) = lhs.strip_prefix('$') {
            ensure!(
                !reg.is_empty() && reg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "invalid register name"
            );
            let item = self.expression(rhs, frame)?;
            let value = self.numeric(&item)?;
            let v = to_u32_value(value)?;
            self.write_register(&reg_key(reg), v)?;
            return Ok(String::new());
        }
        if let Some(inner) = lhs.strip_prefix('{')
            && let Some((ty, addr_expr)) = inner.split_once('}')
        {
            let id = self.cast_type(ty.trim())?;
            let size = self.img.locals.size(id).context("incomplete type")?;
            ensure!((1..=8).contains(&size), "unsupported write size");
            let addr = self.address_expr(addr_expr.trim(), frame)?;
            let item = self.expression(rhs, frame)?;
            let value = self.numeric(&item)?;
            self.write_ram_scalar(addr, size, value)?;
            return Ok(String::new());
        }
        let item = self.expression(lhs, frame)?;
        ensure!(item.bits.is_none(), "bit-field writes are not supported");
        let addr = item
            .addr
            .context("expression is not an addressable memory location")?;
        let size = if item.ty == 0 {
            4
        } else {
            self.img.locals.size(item.ty).context("incomplete type")?
        };
        ensure!((1..=8).contains(&size), "unsupported write size");
        let value_item = self.expression(rhs, frame)?;
        let value = self.numeric(&value_item)?;
        self.write_ram_scalar(addr, size, value)?;
        Ok(String::new())
    }

    fn write_register(&mut self, name: &str, value: u32) -> Result<()> {
        ensure!(
            self.write_regs,
            "register writes disabled (set allowRegisterWrite=true and allow target writes)"
        );
        ensure!(self.regs.contains_key(name), "no such register: {name}");
        self.c.write_reg(name, value)?;
        self.regs = self.c.regs().inspect_err(|_| self.c.lost = true)?;
        ensure!(
            self.regs.get(name) == Some(&value),
            "register readback mismatch"
        );
        Ok(())
    }

    fn write_ram_scalar(&mut self, addr: u32, size: usize, value: u64) -> Result<()> {
        ensure!(
            self.write_ram,
            "memory writes disabled (set allowMemoryWrite=true and allow target writes)"
        );
        ensure!((1..=8).contains(&size), "unsupported write size");
        ensure!(
            self.safe_ram(addr, size),
            "memory writes allowed only in non-executable RAM"
        );
        let bytes = value.to_le_bytes();
        let bytes = &bytes[..size];
        self.c.write_mem(addr, bytes)?;
        ensure!(
            self.read(addr, size, false, false)? == bytes,
            "RAM readback mismatch"
        );
        Ok(())
    }
}

fn watch_line(w: &breakpoints::CliWatch) -> String {
    let ty = match w.kind {
        3 => "hw read watchpoint",
        4 => "hw access watchpoint",
        _ => "hw watchpoint",
    };
    format!(
        "{:<8}{:<20}{:<5}{:<4}{} {}\n",
        w.id, ty, "keep", "y", "", w.expr
    )
}

fn frame_line(f: &Value, n: usize) -> String {
    let ip = f["instructionPointerReference"].as_str().unwrap_or("0x0");
    let name = f["name"].as_str().unwrap_or("??");
    let mut line = format!("#{n}  {ip} in {name} ()");
    if let Some(path) = f.pointer("/source/path").and_then(Value::as_str) {
        let ln = f["line"].as_u64().unwrap_or(0);
        line.push_str(&format!(" at {path}:{ln}"));
    }
    line.push('\n');
    line
}

impl Session {
    fn cmd_info(&mut self, rest: &str, frame: usize) -> Result<String> {
        let (sub, args) = split_word(rest.trim());
        let sub = sub.to_ascii_lowercase();
        if sub.is_empty() || sub == "all" {
            let mut out = String::new();
            out.push_str(&self.info_registers("", frame)?);
            out.push('\n');
            out.push_str(&self.info_breakpoints());
            out.push_str(&self.info_watchpoints());
            out.push_str("* 1    Thread 1 (Cortex-M3)\n");
            return Ok(out);
        }
        let matches = |full: &str| full.starts_with(&sub);
        if matches("registers") || matches("all-registers") {
            return self.info_registers(args, frame);
        }
        if matches("breakpoints") {
            return Ok(self.info_breakpoints());
        }
        if matches("watchpoints") {
            return Ok(self.info_watchpoints());
        }
        if matches("locals") {
            return self.info_locals(frame);
        }
        if matches("threads") {
            return Ok(String::from("* 1    Thread 1 (Cortex-M3)\n"));
        }
        if matches("frame") {
            return self.info_frame(frame);
        }
        if matches("line") {
            return self.info_line(args, frame);
        }
        if matches("target") {
            return Ok(self.info_target());
        }
        if matches("sources") {
            return Ok(self.info_sources());
        }
        if matches("functions") {
            return Ok(self.info_functions(args));
        }
        if matches("symbol") {
            return self.info_symbol(args, frame);
        }
        if matches("address") {
            return self.info_address(args);
        }
        if matches("variables") {
            return Ok(self.info_variables(args));
        }
        if matches("args") || matches("arguments") {
            return self.info_locals(frame);
        }
        bail!("Undefined info command: \"{sub}\".  Try \"help info\".")
    }

    fn info_registers(&self, args: &str, frame: usize) -> Result<String> {
        let (_, regs) = self.frame(frame)?;
        let mut order: Vec<String> = (0..=12).map(|i| format!("r{i}")).collect();
        for k in [
            "sp",
            "lr",
            "pc",
            "xpsr",
            "msp",
            "psp",
            "primask",
            "basepri",
            "faultmask",
            "control",
        ] {
            order.push(k.to_string());
        }
        for k in regs.keys() {
            if !order.iter().any(|v| v == k) {
                order.push(k.clone());
            }
        }
        order.retain(|k| regs.contains_key(k));
        let wanted: Vec<String> = if args.trim().is_empty() {
            order
        } else {
            args.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(|s| reg_key(s.trim_start_matches('$')))
                .collect()
        };
        let mut out = String::new();
        for name in wanted {
            let Some(v) = regs.get(&name) else {
                bail!("Invalid register name: {name}");
            };
            let extra = if name == "pc"
                && self
                    .img
                    .funcs
                    .range(..=(*v & !1))
                    .next_back()
                    .is_some_and(|(&start, (_, len))| u64::from((*v & !1) - start) < *len)
            {
                format!(" <{}>", self.img.function(*v & !1))
            } else {
                String::new()
            };
            writeln!(out, "{:<15} {:#010x}  {:>10}{extra}", name, v, v)?;
        }
        Ok(out)
    }

    fn info_breakpoints(&self) -> String {
        let mut lines: Vec<(u32, String)> = vec![];
        let btype = if self.bp_type == 1 {
            "hw breakpoint"
        } else {
            "breakpoint"
        };
        for r in self.rules.values().flatten() {
            let addr = r.points.first().copied().unwrap_or(0);
            let mut line = format!(
                "{:<8}{:<16}{:<5}{:<4}{:#010x} {}\n",
                r.id,
                btype,
                "keep",
                "y",
                addr,
                r.kind.describe()
            );
            if let Some(c) = r.spec["condition"].as_str().filter(|s| !s.is_empty()) {
                line.push_str(&format!("        stop only if {c}\n"));
            }
            if let Some(h) = r.spec["hitCondition"].as_str().filter(|s| !s.is_empty()) {
                line.push_str(&format!("        hit condition {h}\n"));
            }
            if r.hits > 0 {
                line.push_str(&format!(
                    "        breakpoint already hit {} time(s)\n",
                    r.hits
                ));
            }
            lines.push((r.id, line));
        }
        for w in &self.cli_watches {
            lines.push((w.id, watch_line(w)));
        }
        lines.sort_by_key(|(id, _)| *id);
        if lines.is_empty() {
            return String::from("No breakpoints or watchpoints.\n");
        }
        let mut out = String::from("Num     Type            Disp Enb Address    What\n");
        for (_, l) in lines {
            out.push_str(&l);
        }
        out
    }

    fn info_watchpoints(&self) -> String {
        if self.cli_watches.is_empty() {
            return String::from("No watchpoints.\n");
        }
        let mut ws: Vec<&breakpoints::CliWatch> = self.cli_watches.iter().collect();
        ws.sort_by_key(|w| w.id);
        let mut out = String::from("Num     Type            Disp Enb Address    What\n");
        for w in ws {
            out.push_str(&watch_line(w));
        }
        out
    }

    fn info_locals(&mut self, frame: usize) -> Result<String> {
        let (pc, _) = self.frame(frame)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut vars: Vec<crate::locals::Var> = vec![];
        for v in &self.img.locals.vars {
            if v.global || !v.active(pc) || !seen.insert(v.name.clone()) {
                continue;
            }
            vars.push(v.clone());
        }
        let mut out = String::new();
        for v in vars {
            match self
                .expression(&v.name, frame)
                .and_then(|item| self.format_item(&item, None))
            {
                Ok(text) => writeln!(out, "{} = {text}", v.name)?,
                Err(e) => writeln!(out, "{} = <unavailable: {e}>", v.name)?,
            }
        }
        Ok(out)
    }

    fn info_frame(&self, frame: usize) -> Result<String> {
        let (lookup, regs) = self.frame(frame)?;
        let pc = if frame == 0 {
            lookup
        } else {
            regs.get("pc").copied().unwrap_or(lookup) & !1
        };
        let func = self.img.function(lookup);
        let mut out = format!("Stack level {frame}, frame at {pc:#010x}:\n");
        writeln!(out, " pc = {pc:#010x} in {func}")?;
        if let Some((path, line)) = self.img.line(lookup) {
            writeln!(out, " source line {line} of \"{}\"", path.display())?;
        }
        Ok(out)
    }

    fn info_line(&mut self, args: &str, frame: usize) -> Result<String> {
        let raw = args.trim();
        let (path, line, addr) = if raw.is_empty() {
            let (pc, _) = self.frame(frame)?;
            let (path, line) = self.img.line(pc).context("no source line at current PC")?;
            (path.to_path_buf(), *line, pc)
        } else {
            let (kind, points, _, _) = self.resolve_break_location(raw, frame, None)?;
            match kind {
                breakpoints::BpKind::Source { path, line } => {
                    let addr = points.first().copied().unwrap_or(0);
                    (std::path::PathBuf::from(path), line, addr)
                }
                breakpoints::BpKind::Function { name } => {
                    let start = points.first().copied().unwrap_or(0);
                    let (path, line) = self.img.line(start).with_context(|| {
                        format!("No line number information available for function `{name}`.")
                    })?;
                    (path.to_path_buf(), *line, start)
                }
                breakpoints::BpKind::Instruction { address } => {
                    let (path, line) = self.img.line(address).with_context(|| {
                        format!("No line number information available for address {address:#010x}")
                    })?;
                    (path.to_path_buf(), *line, address)
                }
            }
        };
        let path_str = path.to_string_lossy().into_owned();
        let (points, _) = self.img.source(&path_str, line).unwrap_or_default();
        let start = points.first().copied().unwrap_or(addr);
        let last = points.last().copied().unwrap_or(start);
        let len = self
            .img
            .code
            .get(&last)
            .map(|b| b.len() as u32)
            .unwrap_or(2);
        let end = last.saturating_add(len);
        Ok(format!(
            "Line {line} of \"{path_str}\" starts at address {start:#010x} <{}> and ends at {end:#010x} <{}>.\n",
            self.img.function(start & !1),
            self.img.function(end & !1)
        ))
    }

    fn info_target(&self) -> String {
        let mut out = format!("Symbol file: {}\n", self.program);
        out.push_str(&format!("Entry point: {:#010x}\n", self.img.entry));
        out.push_str("Memory regions:\n");
        for r in &self.map {
            out.push_str(&format!(
                "  {:#010x}..{:#010x} {}{}\n",
                r.start,
                r.end,
                if r.ram { "ram" } else { "protected" },
                if r.exec { " exec" } else { "" }
            ));
        }
        out
    }

    fn info_sources(&self) -> String {
        let mut files = std::collections::BTreeSet::new();
        for v in self.img.lines.values().flatten() {
            files.insert(v.0.to_string_lossy().into_owned());
        }
        if files.is_empty() {
            return String::from("No source files.\n");
        }
        let mut out = String::new();
        for f in files {
            let _ = writeln!(out, "{f}");
        }
        out
    }

    fn info_functions(&self, args: &str) -> String {
        let filter = args
            .trim()
            .trim_matches(|c| matches!(c, '^' | '$' | '*' | '/'));
        let mut funcs: Vec<(&u32, &(String, u64))> = self
            .img
            .funcs
            .iter()
            .filter(|(_, v)| filter.is_empty() || v.0.contains(filter))
            .collect();
        funcs.sort_by_key(|(_, v)| v.0.clone());
        let mut out = String::new();
        for (addr, (name, _)) in funcs.iter().take(500) {
            let _ = writeln!(out, "0x{addr:08x}  {name}");
        }
        if out.is_empty() {
            out.push_str("No functions.\n");
        } else if funcs.len() > 500 {
            let _ = writeln!(out, "... ({} more)", funcs.len() - 500);
        }
        out
    }

    fn info_address(&self, args: &str) -> Result<String> {
        let raw = args.trim();
        ensure!(!raw.is_empty(), "info address requires a symbol name");
        if let Some(&[(p, _)]) = self.img.data.get(raw).map(Vec::as_slice) {
            return Ok(format!("Symbol \"{raw}\" is at address {p:#010x}.\n"));
        }
        let funcs: Vec<u32> = self
            .img
            .funcs
            .iter()
            .filter(|(_, v)| v.0 == raw)
            .map(|(p, _)| *p)
            .collect();
        if funcs.len() == 1 {
            return Ok(format!(
                "Symbol \"{raw}\" is a function at address {:#010x}.\n",
                funcs[0]
            ));
        }
        if funcs.len() > 1 {
            bail!("Function `{raw}` is ambiguous.");
        }
        bail!("No symbol \"{raw}\" in current context.")
    }

    fn info_variables(&self, args: &str) -> String {
        let filter = args
            .trim()
            .trim_matches(|c| matches!(c, '^' | '$' | '*' | '/'));
        let mut seen = std::collections::BTreeSet::new();
        let mut out = String::new();
        for v in &self.img.locals.vars {
            if !v.global || !seen.insert(v.name.clone()) {
                continue;
            }
            if !filter.is_empty() && !v.name.contains(filter) {
                continue;
            }
            let ty = self
                .img
                .locals
                .ty(v.ty)
                .map(|t| t.name.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("int");
            let _ = writeln!(out, "{ty} {};", v.name);
        }
        for (name, spans) in &self.img.data {
            if seen.contains(name) || (!filter.is_empty() && !name.contains(filter)) {
                continue;
            }
            let size = spans.first().map(|v| v.1).unwrap_or(4);
            let ty = match size {
                1 => "char",
                2 => "short",
                8 => "long long",
                _ => "int",
            };
            let _ = writeln!(
                out,
                "/* {:#010x} */ {ty} {name};",
                spans.first().map(|v| v.0).unwrap_or(0)
            );
        }
        if out.is_empty() {
            out.push_str("No global variables.\n");
        }
        out
    }

    fn info_symbol(&mut self, args: &str, frame: usize) -> Result<String> {
        let raw = args.trim();
        ensure!(
            !raw.is_empty(),
            "info symbol requires an address or expression"
        );
        let addr = self.address_expr(raw, frame)?;
        if let Some((&start, (name, len))) = self.img.funcs.range(..=addr).next_back()
            && u64::from(addr - start) < *len
        {
            if addr == start {
                return Ok(format!("{name} in section .text\n"));
            }
            return Ok(format!("{name} + {} in section .text\n", addr - start));
        }
        for (name, spans) in &self.img.data {
            if let Some(&(start, len)) = spans.first()
                && start <= addr
                && u64::from(addr - start) < u64::from(len)
            {
                if addr == start {
                    return Ok(format!("{name} in section .data\n"));
                }
                return Ok(format!("{name} + {} in section .data\n", addr - start));
            }
        }
        Ok(format!("No symbol matches {raw}.\n"))
    }

    fn cmd_backtrace(&mut self, rest: &str) -> Result<String> {
        let limit = rest
            .trim()
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<usize>().ok());
        let st = self.stack()?;
        let frames = st["stackFrames"].as_array().cloned().unwrap_or_default();
        let selected = self.cli_frame.unwrap_or(0);
        let mut out = String::new();
        for (i, f) in frames.iter().enumerate() {
            if limit.is_some_and(|n| i >= n) {
                break;
            }
            if i != selected {
                out.push(' ');
            }
            out.push_str(&frame_line(f, i));
        }
        if frames.is_empty() {
            out.push_str("No stack.\n");
        }
        Ok(out)
    }

    fn cmd_frame(&mut self, rest: &str) -> Result<String> {
        let st = self.stack()?;
        let frames = st["stackFrames"].as_array().cloned().unwrap_or_default();
        let arg = rest.trim();
        let (n, select) = if arg.is_empty() {
            (self.cli_frame.unwrap_or(0), false)
        } else {
            (arg.parse::<usize>().context("invalid frame number")?, true)
        };
        ensure!(n < frames.len(), "No frame at level {n}.");
        if select {
            self.cli_frame = Some(n);
        }
        Ok(frame_line(&frames[n], n))
    }

    fn cmd_frame_dir(&mut self, rest: &str, dir: i8) -> Result<String> {
        let st = self.stack()?;
        let frames = st["stackFrames"].as_array().cloned().unwrap_or_default();
        let delta: usize = if rest.trim().is_empty() {
            1
        } else {
            rest.trim().parse().context("invalid frame count")?
        };
        let cur = self.cli_frame.unwrap_or(0);
        let next = if dir > 0 {
            cur.checked_add(delta).context("invalid frame")?
        } else {
            cur.checked_sub(delta)
                .context("Initial frame selected; you cannot go down")?
        };
        ensure!(next < frames.len(), "No frame at level {next}.");
        self.cli_frame = Some(next);
        Ok(frame_line(&frames[next], next))
    }

    fn cmd_list(&mut self, rest: &str, frame: usize) -> Result<String> {
        let arg = rest.trim();
        let (pc, _) = self.frame(frame)?;
        let current = self
            .img
            .line(pc)
            .map(|(p, l)| (std::path::PathBuf::from(p), *l));
        let current_path = current.as_ref().map(|(p, _)| p.clone());
        let current_line = current.as_ref().map(|(_, l)| *l);
        let count = 10usize;
        let (path, start_line, explicit_start) = if arg.is_empty() {
            if let Some((p, next)) = self.list_cursor.clone() {
                (p, next, true)
            } else {
                let (p, l) = current.context("no source line at current PC")?;
                (p, l.saturating_sub(5).max(1), true)
            }
        } else if arg == "-" || arg == "+" {
            let (p, l) = self
                .list_cursor
                .clone()
                .or_else(|| current.clone())
                .context("no source line at current PC")?;
            let start = if arg == "-" {
                l.saturating_sub(count as u64 + 1).max(1)
            } else {
                l
            };
            (p, start, true)
        } else if let Some((file_part, line_part)) = arg.rsplit_once(':')
            && let Ok(l) = line_part.trim().parse::<u64>()
        {
            let p = if file_part.trim().is_empty() {
                std::path::PathBuf::from(self.current_source_path(frame)?)
            } else {
                std::path::PathBuf::from(self.resolve_source_path(file_part.trim())?)
            };
            (p, l, false)
        } else if let Ok(l) = arg.parse::<u64>() {
            let p = current
                .as_ref()
                .map(|(p, _)| p.clone())
                .context("no source file at current PC")?;
            (p, l, false)
        } else {
            let first = {
                let funcs: Vec<(u32, u64)> = self
                    .img
                    .funcs
                    .iter()
                    .filter(|(_, v)| v.0 == arg)
                    .map(|(p, v)| (*p, v.1))
                    .collect();
                ensure!(
                    funcs.len() == 1,
                    "Function `{arg}` not defined or ambiguous."
                );
                let (start, len) = funcs[0];
                let end = u64::from(start) + len;
                self.img
                    .lines
                    .range(start..)
                    .take_while(|(p, _)| u64::from(**p) < end)
                    .find_map(|(_, v)| v.as_ref().cloned())
                    .context("no source line in function")?
            };
            (first.0, first.1, false)
        };
        let meta = std::fs::metadata(&path)
            .with_context(|| format!("cannot read source `{}`", path.display()))?;
        ensure!(meta.len() <= 4 << 20, "source file too large");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read source `{}`", path.display()))?;
        let lines: Vec<&str> = text.lines().collect();
        let requested_line = start_line;
        let start_line = if explicit_start {
            start_line
        } else {
            start_line.saturating_sub(5).max(1)
        };
        let start_idx = start_line.max(1) as usize - 1;
        ensure!(
            start_idx < lines.len(),
            "Line {requested_line} is out of range; file has {} lines.",
            lines.len()
        );
        let end_idx = (start_idx + count).min(lines.len());
        let mut out = String::new();
        for (i, l) in lines[start_idx..end_idx].iter().enumerate() {
            let line_no = start_idx + i + 1;
            let marked = current_line.and_then(|v| usize::try_from(v).ok()) == Some(line_no)
                && current_path.as_ref().is_some_and(|p| p == &path);
            writeln!(out, "{}{line_no:>4}\t{l}", if marked { '>' } else { ' ' })?;
        }
        self.list_cursor = Some((path, (end_idx + 1) as u64));
        Ok(out)
    }

    fn disasm_target(&mut self, expr: &str, frame: usize) -> Result<u32> {
        let mut it = self.img.funcs.iter().filter(|(_, v)| v.0 == expr);
        if let (Some((&start, _)), None) = (it.next(), it.next()) {
            return Ok(start);
        }
        self.address_expr(expr, frame)
    }

    fn dump_function(&mut self, start: u32, len: u64, name: &str) -> Result<String> {
        let mut out = format!("Dump of assembler code for function {name}:\n");
        let end = u64::from(start) + len;
        let mut p = start;
        let mut n = 0usize;
        while u64::from(p) < end && n < 256 {
            let Some(b) = self.img.code.get(&p).cloned() else {
                break;
            };
            let data = match self.read(p, b.len(), true, false) {
                Ok(d) if d == b => d,
                Ok(_) => b,
                Err(_) => b,
            };
            let marker = if p == self.pc() { "=>" } else { "  " };
            let off = p - start;
            let sym = if off == 0 {
                format!("0x{p:08x} <{name}>")
            } else {
                format!("0x{p:08x} <{name}+{off:#x}>")
            };
            writeln!(out, "{marker} {sym}:  {}", image::dis(&data))?;
            p = p
                .checked_add(data.len() as u32)
                .context("address overflow")?;
            n += 1;
        }
        out.push_str("End of assembler dump.\n");
        Ok(out)
    }

    fn dump_range(&mut self, start: u32, count: usize) -> Result<String> {
        let mut out = String::new();
        let mut p = start;
        for _ in 0..count {
            let Some(b) = self.img.code.get(&p).cloned() else {
                writeln!(out, "   0x{p:08x} <no instruction>")?;
                break;
            };
            let data = match self.read(p, b.len(), true, false) {
                Ok(d) if d == b => d,
                Ok(_) => b,
                Err(_) => b,
            };
            let marker = if p == self.pc() { "=>" } else { "  " };
            writeln!(
                out,
                "{marker} {}:  {}",
                self.format_address(p),
                image::dis(&data)
            )?;
            p = p
                .checked_add(data.len() as u32)
                .context("address overflow")?;
        }
        Ok(out)
    }

    fn cmd_disassemble(&mut self, rest: &str, frame: usize, alias: bool) -> Result<String> {
        let mut arg = rest.trim();
        if arg.starts_with('/') {
            let end = arg.find(char::is_whitespace).unwrap_or(arg.len());
            arg = arg[end..].trim();
        }
        let (pc, _) = self.frame(frame)?;
        if arg.is_empty() {
            if alias {
                let mut out = String::new();
                let mut p = pc;
                for _ in 0..12 {
                    let Some(b) = self.img.code.get(&p).cloned() else {
                        break;
                    };
                    let data = match self.read(p, b.len(), true, false) {
                        Ok(d) if d == b => d,
                        Ok(_) => b,
                        Err(_) => b,
                    };
                    writeln!(
                        out,
                        "{p:#010x}  {}  {}",
                        hex::encode(&data),
                        image::dis(&data)
                    )?;
                    p = p
                        .checked_add(data.len() as u32)
                        .context("address overflow")?;
                }
                return Ok(out);
            }
            let cur = self
                .img
                .funcs
                .range(..=pc)
                .next_back()
                .map(|(&start, (name, len))| (start, name.clone(), *len));
            if let Some((start, name, len)) = cur
                && u64::from(pc - start) < len
            {
                return self.dump_function(start, len, &name);
            }
            return self.dump_range(pc, 16);
        }
        if let Some((a, b)) = arg.split_once(',') {
            let a = a.trim();
            let b = b.trim();
            let start = self.disasm_target(a, frame)?;
            let end = if let Some(off) = b.strip_prefix('+') {
                start
                    .checked_add(self.address_expr(off, frame)?)
                    .context("address overflow")?
            } else {
                self.disasm_target(b, frame)?
            };
            ensure!(end > start, "invalid disassemble range");
            let mut count = 0usize;
            let mut p = start;
            while p < end && count < 256 {
                let Some(bytes) = self.img.code.get(&p) else {
                    break;
                };
                p = p
                    .checked_add(bytes.len() as u32)
                    .context("address overflow")?;
                count += 1;
            }
            if count == 0 {
                bail!("No instructions in range.");
            }
            return self.dump_range(start, count);
        }
        let named = {
            let mut it = self.img.funcs.iter().filter(|(_, v)| v.0 == arg);
            match (it.next(), it.next()) {
                (Some((p, (name, len))), None) => Some((*p, *len, name.clone())),
                _ => None,
            }
        };
        if let Some((start, len, name)) = named {
            return self.dump_function(start, len, &name);
        }
        let addr = self.disasm_target(arg, frame)?;
        let cur = self
            .img
            .funcs
            .range(..=addr)
            .next_back()
            .map(|(&start, (name, len))| (start, name.clone(), *len));
        if let Some((start, name, len)) = cur
            && u64::from(addr - start) < len
        {
            return self.dump_function(start, len, &name);
        }
        self.dump_range(addr, 16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_command_detection_matrix() {
        // 显式前缀与普通 GDB 命令。
        for (input, expected) in [
            ("/gdb info threads", Some("info threads")),
            ("-exec p/x $pc", Some("p/x $pc")),
            ("help break", Some("help break")),
            ("p/x $pc", Some("p/x $pc")),
            ("p &x", Some("p &x")),
            ("p *ptr", Some("p *ptr")),
            ("p (int)x", Some("p (int)x")),
            ("x/4wx 0x20000000", Some("x/4wx 0x20000000")),
            ("x/2i $pc", Some("x/2i $pc")),
            ("x/s buf", Some("x/s buf")),
            ("x &counter", Some("x &counter")),
            ("x + 1", Some("x + 1")),
            ("b main", Some("b main")),
            ("b *0x08000000", Some("b *0x08000000")),
            ("break *$pc", Some("break *$pc")),
            ("clear *0x08000000", Some("clear *0x08000000")),
            ("watch -l x", Some("watch -l x")),
            ("watch *ptr", Some("watch *ptr")),
            ("rwatch x", Some("rwatch x")),
            ("awatch x", Some("awatch x")),
            ("wa x", Some("wa x")),
            ("set $r0 = 0x12", Some("set $r0 = 0x12")),
            ("set {int}0x20000000 = 1", Some("set {int}0x20000000 = 1")),
            (
                "set *(int*)0x20000000 = 1",
                Some("set *(int*)0x20000000 = 1"),
            ),
            ("set pagination off", Some("set pagination off")),
            ("list", Some("list")),
            ("l 3", Some("l 3")),
            ("list -", Some("list -")),
            ("list +", Some("list +")),
            ("list fw.c:3", Some("list fw.c:3")),
            ("list inc", Some("list inc")),
            ("next", Some("next")),
            ("n", Some("n")),
            ("nexti", Some("nexti")),
            ("ni", Some("ni")),
            ("stepi", Some("stepi")),
            ("si", Some("si")),
            ("step", Some("step")),
            ("s", Some("s")),
            ("finish", Some("finish")),
            ("fin", Some("fin")),
            ("continue", Some("continue")),
            ("c", Some("c")),
            ("up", Some("up")),
            ("down", Some("down")),
            ("frame", Some("frame")),
            ("frame 1", Some("frame 1")),
            ("bt", Some("bt")),
            ("bt 3", Some("bt 3")),
            ("where", Some("where")),
            ("delete", Some("delete")),
            ("delete 1 2", Some("delete 1 2")),
            ("condition 1 x == 1", Some("condition 1 x == 1")),
            ("ignore 1 2", Some("ignore 1 2")),
            ("disas", Some("disas")),
            ("disasm", Some("disasm")),
            ("disassemble inc", Some("disassemble inc")),
            ("disas inc, +0x10", Some("disas inc, +0x10")),
            ("info registers", Some("info registers")),
            ("info b", Some("info b")),
            ("monitor version", Some("monitor version")),
            ("cd", Some("cd")),
            ("cd /tmp", Some("cd /tmp")),
            ("pwd", Some("pwd")),
        ] {
            let actual = console_line(input).unwrap();
            assert_eq!(actual.as_deref(), expected, "{input}");
        }

        // 普通表达式与无参数歧义写法保留给表达式求值器。
        for input in [
            "",
            "counter",
            "counter + 1",
            "x",
            "p",
            "p/x",
            "x",
            "x/4",
            "x/4i",
            "i != 0",
            "i/2",
            "next + 1",
            "b *addr",
            "help",
            "info",
            "watch",
            "py",
            "so",
            "y",
        ] {
            assert!(
                console_line(input).unwrap().is_none(),
                "{input} 不应识别为 GDB 命令"
            );
        }

        // 逃逸到本机 shell/脚本解释器的命令一律拒绝。
        for input in [
            "shell ls",
            "!ls",
            "python 1+1",
            "python-interactive",
            "pi 1+1",
            "py 1",
            "source foo.c",
            "so foo.c",
            "eval 1",
            "ev 1",
            "define f",
            "document f",
            "doc f",
            "commands 1",
            "compile code x",
            "guile (1)",
            "if 1",
            "while 1",
            "/gdb shell ls",
            "-exec python 1",
            "-exec !ls",
        ] {
            assert!(console_line(input).is_err(), "{input} 应被拒绝");
        }
    }

    #[test]
    fn x_format_and_print_prefix_parsing() {
        assert_eq!(parse_x_spec("4wx").unwrap(), (4, 'x', 4));
        assert_eq!(parse_x_spec("8xb").unwrap(), (8, 'x', 1));
        assert_eq!(parse_x_spec("2dw").unwrap(), (2, 'd', 4));
        assert_eq!(parse_x_spec("4i").unwrap(), (4, 'i', 2));
        assert_eq!(parse_x_spec("s").unwrap(), (1, 's', 1));
        assert_eq!(parse_x_spec("4s").unwrap(), (4, 's', 1));
        assert_eq!(parse_x_spec("2sb").unwrap(), (2, 's', 1));
        assert_eq!(parse_x_spec("xh").unwrap(), (4, 'x', 2));
        assert_eq!(parse_x_spec("16").unwrap(), (16, 'x', 4));
        assert_eq!(parse_x_spec("6cb").unwrap(), (6, 'c', 1));
        assert_eq!(parse_x_spec("2gt").unwrap(), (2, 't', 8));
        for bad in ["", "4q", "4xx", "257", "0"] {
            assert!(parse_x_spec(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_format_prefix("/x expr").unwrap(), (Some('x'), "expr"));
        assert_eq!(parse_format_prefix("/D 0x10").unwrap(), (Some('d'), "0x10"));
        assert_eq!(
            parse_format_prefix("/t value").unwrap(),
            (Some('t'), "value")
        );
        assert_eq!(parse_format_prefix("counter").unwrap(), (None, "counter"));
        assert_eq!(parse_format_prefix("/").unwrap(), (None, ""));
    }

    #[test]
    fn u32_conversion_and_line_formatting() {
        assert_eq!(to_u32_value(0).unwrap(), 0);
        assert_eq!(to_u32_value(0xffff_ffff).unwrap(), 0xffff_ffff);
        assert_eq!(to_u32_value(u64::MAX).unwrap(), 0xffff_ffff);
        assert_eq!(to_u32_value(0xffff_ffff_0000_0001).unwrap(), 1);
        assert!(to_u32_value(1 << 40).is_err());

        let f = json!({
            "instructionPointerReference": "0x0800002c",
            "name": "start",
            "line": 7,
            "source": {"path": "/fw/fw.c"},
        });
        assert_eq!(
            frame_line(&f, 1),
            "#1  0x0800002c in start () at /fw/fw.c:7\n"
        );
        let bare = json!({"instructionPointerReference": "0x08000000", "name": "inc"});
        assert_eq!(frame_line(&bare, 0), "#0  0x08000000 in inc ()\n");

        let w = breakpoints::CliWatch {
            id: 7,
            expr: "counter".into(),
            kind: 3,
            addr: 0x0802_0048,
            size: 4,
        };
        let line = watch_line(&w);
        assert!(line.contains("hw read watchpoint"), "{line}");
        assert!(line.contains("keep y"), "{line}");
        assert!(line.contains("counter"), "{line}");
        assert!(!line.contains("watchpointkeep"), "{line}");
        let aw = breakpoints::CliWatch {
            kind: 4,
            ..w.clone()
        };
        assert!(watch_line(&aw).contains("hw access watchpoint"));
        assert!(watch_line(&w).contains("hw read watchpoint"));
        let rw = breakpoints::CliWatch { kind: 2, ..w };
        assert!(watch_line(&rw).contains("hw watchpoint"));
    }
}
