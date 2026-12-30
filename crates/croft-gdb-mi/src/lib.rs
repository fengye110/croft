//! Croft DAP bridge for external ARM and native GNU GDB using MI2.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Seek, SeekFrom, Write},
    sync::mpsc::{RecvTimeoutError, sync_channel},
    time::Duration,
};

fn read_dap(r: &mut impl BufRead) -> Result<Value> {
    let mut len = None;
    let mut budget = 8192;
    loop {
        let mut line = String::new();
        let n = r.by_ref().take(budget).read_line(&mut line)?;
        ensure!(n > 0, "EOF or header limit");
        budget -= n as u64;
        if line == "\r\n" {
            break;
        }
        if let Some(s) = line.strip_prefix("Content-Length:") {
            ensure!(len.is_none(), "duplicate Content-Length");
            len = Some(s.trim().parse::<usize>()?)
        }
    }
    let n = len.context("missing length")?;
    ensure!(n <= 8 << 20, "large request");
    let mut b = vec![0; n];
    r.read_exact(&mut b)?;
    Ok(serde_json::from_slice(&b)?)
}
struct Writer {
    seq: u64,
    #[cfg(test)]
    captured: Option<Vec<u8>>,
}
impl Writer {
    fn new() -> Self {
        Self {
            seq: 0,
            #[cfg(test)]
            captured: None,
        }
    }
    #[cfg(test)]
    fn capturing() -> Self {
        Self {
            seq: 0,
            captured: Some(Vec::new()),
        }
    }
    fn send(&mut self, mut msg: Value) -> Result<()> {
        self.seq += 1;
        msg["seq"] = json!(self.seq);
        let data = serde_json::to_vec(&msg)?;
        #[cfg(test)]
        if let Some(buf) = &mut self.captured {
            // 测试里把每个 DAP 消息按行追加，便于直接解析检查。
            buf.extend_from_slice(&data);
            buf.push(b'\n');
            return Ok(());
        }
        let mut w = io::stdout().lock();
        write!(w, "Content-Length: {}\r\n\r\n", data.len())?;
        w.write_all(&data)?;
        w.flush()?;
        Ok(())
    }
    #[cfg(test)]
    fn captured(&self) -> Vec<Value> {
        self.captured
            .as_deref()
            .map(|bytes| {
                std::str::from_utf8(bytes)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .collect()
            })
            .unwrap_or_default()
    }
    fn event(&mut self, name: &str, body: Value) -> Result<()> {
        self.send(json!({"type":"event","event":name,"body":body}))
    }
    fn reply(&mut self, q: &Value, result: Result<Value>) -> Result<()> {
        let mut r = json!({"type":"response","request_seq":q["seq"],"command":q["command"],"success":result.is_ok()});
        match result {
            Ok(body) => r["body"] = body,
            Err(e) => r["message"] = json!(format!("{e:#}")),
        }
        self.send(r)
    }
}

mod mi;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mi::{Mi, Record, quote};
use std::collections::HashMap;

fn strv(v: &Value) -> Result<&str> {
    v.as_str().context("expected string")
}
fn num(v: &Value) -> Result<u64> {
    if let Some(n) = v.as_u64() {
        return Ok(n);
    }
    let s = strv(v)?;
    Ok(if let Some(x) = s.strip_prefix("0x") {
        u64::from_str_radix(x, 16)?
    } else {
        s.parse()?
    })
}
fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// 直接输入的常见 GDB CLI 命令名（含常用缩写）。未列出的命令可用
/// `/gdb <命令>` 或 `-exec <命令>` 显式执行；普通表达式仍走表达式求值。
const GDB_COMMAND_WORDS: &[&str] = &[
    "add-symbol-file",
    "advance",
    "append",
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

/// 无参数时也按 GDB CLI 命令执行的常用调试指令：运行控制（`next`/`step`/
/// `continue`/`finish` 及其缩写）、`delete`、`list` 以及 watch/rwatch/awatch。
/// `run`、`load`、`info` 等仍须用 `/gdb <命令>` 或 `-exec <命令>` 显式执行，
/// 避免与同名变量混淆或误重启目标。
const GDB_BARE_COMMANDS: &[&str] = &[
    "backtrace",
    "bt",
    "c",
    "cont",
    "continue",
    "d",
    "delete",
    "disas",
    "disassemble",
    "fin",
    "finish",
    "l",
    "list",
    "n",
    "next",
    "s",
    "step",
    "where",
];

/// 执行后会恢复目标运行的 GDB CLI 命令首词（含常见缩写）。发送前先清除
/// 当前停止点的 varobj，避免目标运行后再发 `-var-delete`。
const RESUMING_GDB_COMMANDS: &[&str] = &[
    "advance",
    "c",
    "cont",
    "continue",
    "fin",
    "finish",
    "j",
    "jump",
    "n",
    "next",
    "nexti",
    "ni",
    "r",
    "rc",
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
    "s",
    "signal",
    "si",
    "start",
    "starti",
    "step",
    "stepi",
    "u",
    "until",
];

fn gdb_command_resumes(line: &str) -> bool {
    let word = line
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    RESUMING_GDB_COMMANDS.contains(&word.as_str())
}

/// 支持 `/` 格式修饰的 GDB 命令（如 `p/x expr`、`x/4i addr`）。
const FORMAT_GDB_COMMANDS: &[&str] = &["p", "print", "x", "examine"];

/// 调试控制台禁止执行的会逃逸到本机 shell/脚本解释器的命令。调试类
/// GDB 指令（`p`/`b`/`info`/`x`/`set`/`monitor`/`load` 等）不受影响。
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

/// GDB 中会执行脚本/代码的短缩写。直接输入且无参数时仍按同名变量表达式
/// 求值（如 `so`）；带参数或显式 `/gdb`/`-exec` 时拒绝。
const FORBIDDEN_GDB_ALIASES: &[&str] = &["doc", "ev", "py", "so"];

fn forbidden_gdb_console_command(line: &str, bare_alias_ok: bool) -> bool {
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
/// 支持 `/gdb <命令>`、`-exec <命令>` 强制走 GDB，以及直接输入常见
/// 带参数/格式的调试命令（如 `p/x xx`、`b main`、`info registers`、
/// `x/4i $pc`、`bt`）；普通表达式返回 `None` 继续走表达式求值。
/// 危险命令也返回 `Some`，由请求层统一拒绝并给出明确错误。
fn gdb_console_command(input: &str) -> Option<String> {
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

fn looks_like_gdb_command(input: &str) -> bool {
    let cut = input
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(input.len());
    let base = &input[..cut];
    if base.is_empty() || !GDB_COMMAND_WORDS.contains(&base) {
        return false;
    }
    let tail = &input[cut..];
    if let Some(format_tail) = tail.strip_prefix('/') {
        // 只有 p/print/x/examine 支持 `/` 格式修饰；格式段需含格式字母且
        // 必须带非空参数，`x/2`、`i/2`、`p/x` 等仍按表达式求值。
        if !FORMAT_GDB_COMMANDS.contains(&base) {
            return false;
        }
        let mut parts = format_tail.splitn(2, char::is_whitespace);
        let fmt = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        if fmt.is_empty() || arg.is_empty() || !fmt.chars().any(|c| c.is_ascii_alphabetic()) {
            return false;
        }
        return !looks_like_expression_tail(arg);
    }
    let rest = tail.trim_start();
    // watchpoint 命令的参数本身就是被监视表达式（如 `-l x`、`*ptr`、`&x`），
    // 即使以运算符开头也按 GDB 命令执行；否则会被误当作同名变量的表达式。
    if matches!(base, "watch" | "rwatch" | "awatch" | "wa" | "rw" | "aw") {
        // 无参数的 watch 命令没有意义，仍按同名变量表达式求值。
        return !rest.is_empty();
    }
    if rest.is_empty() {
        return GDB_BARE_COMMANDS.contains(&base);
    }
    !looks_like_expression_tail(rest)
}

/// 参数以运算符、下标或分组符号开头时按表达式处理（例如 `i != 0`、
/// `next + 1`、`x [0]`、`run + 1`、`frame - 1`）。需要 GDB 的
/// `b *addr`、`p &x` 等参数时用 `/gdb` 或 `-exec` 显式执行。
fn looks_like_expression_tail(rest: &str) -> bool {
    rest.starts_with([
        '=', '+', '-', '*', '/', '%', '&', '|', '^', '~', '<', '>', '!', '?', ':', '[', '(', '{',
    ])
}

fn endpoint(s: &str) -> Result<()> {
    let (h, p) = s.rsplit_once(':').context("target must be host:port")?;
    ensure!(
        !h.is_empty()
            && !h.starts_with('-')
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b))
            && p.parse::<u16>()? != 0,
        "invalid TCP target"
    );
    Ok(())
}
fn check_elf(path: &str, arm: bool) -> Result<()> {
    let mut b = [0; 20];
    std::fs::File::open(path)
        .with_context(|| format!("ELF {path}"))?
        .read_exact(&mut b)?;
    ensure!(
        &b[..4] == b"\x7fELF"
            && b[5] == 1
            && b[4] == if arm { 1 } else { 2 }
            && u16::from_le_bytes([b[18], b[19]]) == if arm { 40 } else { 62 },
        "expected little-endian {}",
        if arm { "ARM ELF32" } else { "x86-64 ELF64" }
    );
    Ok(())
}

/// ARM attach 加载 ELF 所需的信息：ELF 入口地址，以及 Cortex-M 向量表
/// 中的初始 SP（仅当向量表 reset 向量与入口一致时采用）。
#[derive(Debug)]
struct ArmLoad {
    entry: u32,
    initial_sp: Option<u32>,
}

fn arm_load_info(path: &str) -> Result<ArmLoad> {
    let mut f = std::fs::File::open(path).with_context(|| format!("ELF {path}"))?;
    let len = f.metadata()?.len();
    let mut h = [0u8; 52];
    f.read_exact(&mut h)?;
    ensure!(
        &h[..4] == b"\x7fELF" && h[4] == 1 && h[5] == 1 && u16::from_le_bytes([h[18], h[19]]) == 40,
        "expected little-endian ARM ELF32"
    );
    let entry = u32::from_le_bytes(h[24..28].try_into().unwrap());
    let phoff = u32::from_le_bytes(h[28..32].try_into().unwrap()) as u64;
    let phentsize = u16::from_le_bytes(h[42..44].try_into().unwrap()) as u64;
    let phnum = u16::from_le_bytes(h[44..46].try_into().unwrap()) as u64;
    ensure!(
        phentsize >= 32 && (1..=1024).contains(&phnum),
        "invalid ARM ELF program headers"
    );
    let table_end = phoff
        .checked_add(phentsize * phnum)
        .context("ARM ELF program headers overflow")?;
    ensure!(table_end <= len, "truncated ARM ELF program headers");
    // 取地址最低的 PT_LOAD 段读取向量表；Cortex-M 的向量表位于镜像起始处。
    let mut vector: Option<(u32, u64)> = None;
    f.seek(SeekFrom::Start(phoff))?;
    for _ in 0..phnum {
        let mut ph = [0u8; 32];
        f.read_exact(&mut ph)?;
        let skip = phentsize - 32;
        if skip > 0 {
            f.seek(SeekFrom::Current(skip as i64))?;
        }
        if u32::from_le_bytes(ph[..4].try_into().unwrap()) != 1 {
            continue;
        }
        let offset = u32::from_le_bytes(ph[4..8].try_into().unwrap()) as u64;
        let vaddr = u32::from_le_bytes(ph[8..12].try_into().unwrap());
        let paddr = u32::from_le_bytes(ph[12..16].try_into().unwrap());
        let filesz = u32::from_le_bytes(ph[16..20].try_into().unwrap());
        if filesz < 8 || offset.checked_add(8).is_none_or(|end| end > len) {
            continue;
        }
        let key = vaddr.min(paddr);
        match vector {
            Some((old, _)) if old <= key => {}
            _ => vector = Some((key, offset)),
        }
    }
    ensure!(entry != 0, "ARM ELF has no entry point");
    let (_, offset) = vector.context("ARM ELF has no loadable segment")?;
    f.seek(SeekFrom::Start(offset))?;
    let mut head = [0u8; 8];
    f.read_exact(&mut head)?;
    let initial_sp = u32::from_le_bytes(head[..4].try_into().unwrap());
    let reset = u32::from_le_bytes(head[4..].try_into().unwrap());
    // 与 Cortex-M 向量表约定一致：reset 向量为带 Thumb 位的入口地址，
    // 初始 SP 需对齐；否则跳过 SP 设置，只设置 PC。
    let initial_sp =
        (reset & 1 == 1 && (reset & !1) == (entry & !1) && initial_sp != 0 && initial_sp % 4 == 0)
            .then_some(initial_sp);
    Ok(ArmLoad { entry, initial_sp })
}
#[derive(Clone)]
enum Ref {
    Frame(u64, u64),
    Locals(u64, u64),
    Registers(u64, u64),
    Children(String),
}

/// GDB 断点在 Croft 前端对应的种类：用于把 `=breakpoint-created` /
/// `=breakpoint-deleted` 通知映射到源码断点、函数断点或 WATCH。
#[derive(Clone)]
enum TrackedKind {
    /// 源码断点：`path`/`line` 是前端断点表中的位置；`setBreakpoints` 的
    /// 断点保留请求行号，控制台创建的断点使用 GDB 解析出的实际位置。
    Source { path: String, line: u64 },
    /// 没有源码位置（或前端以函数名设置）的函数断点。
    Function { name: String },
    /// `watch` / `rwatch` / `awatch` 创建的 watchpoint 表达式。
    Watch { expression: String },
    /// 地址断点、catchpoint、内部临时断点等不进入前端列表的断点。
    Other,
}

#[derive(Clone)]
struct TrackedBreakpoint {
    /// GDB 返回的原始 `bkpt={...}` 数据（已过滤内部临时断点）。
    bkpt: Value,
    kind: TrackedKind,
}

fn bkpt_type(bkpt: &Value) -> String {
    bkpt["type"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn bkpt_is_watchpoint(bkpt: &Value) -> bool {
    let ty = bkpt_type(bkpt);
    // 老版本/部分目标的 GDB 通知可能缺少 `type` 字段，但 watchpoint 一定带
    // `what` 或 `wpt`；普通断点没有这两个字段，据此兜底识别。
    ty.contains("watchpoint")
        || bkpt["what"].as_str().is_some_and(|s| !s.trim().is_empty())
        || bkpt.get("wpt").is_some_and(Value::is_object)
}

fn bkpt_is_normal_breakpoint(bkpt: &Value) -> bool {
    matches!(
        bkpt_type(bkpt).as_str(),
        "breakpoint" | "hw breakpoint" | "hardware breakpoint"
    )
}

fn bkpt_watch_expression(bkpt: &Value) -> Option<String> {
    let raw = bkpt["what"]
        .as_str()
        .or_else(|| bkpt.pointer("/wpt/expression").and_then(Value::as_str))
        .or_else(|| bkpt.pointer("/wpt/exp").and_then(Value::as_str))
        .or_else(|| bkpt["original-location"].as_str())?
        .trim();
    if raw.is_empty() {
        return None;
    }
    // `watch -l` / `watch -location` 的表达式前会带选项前缀（GDB 的 MI
    // `what` 字段保留成 `-location expr`），前端表达式应去掉它才能求值。
    let mut expr = raw;
    for prefix in ["-location", "-l"] {
        if let Some(rest) = expr.strip_prefix(prefix)
            && rest.starts_with(char::is_whitespace)
        {
            expr = rest.trim_start();
            break;
        }
    }
    (!expr.is_empty()).then(|| expr.to_string())
}

fn bkpt_source_path(bkpt: &Value) -> Option<String> {
    bkpt["fullname"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| bkpt["file"].as_str().filter(|s| !s.is_empty()))
        .map(str::to_string)
}

fn bkpt_source_line(bkpt: &Value) -> Option<u64> {
    num(&bkpt["line"]).ok().filter(|line| *line > 0)
}

/// MI 内部临时断点（如 `-exec-run --start` 创建的 `-qualified main`）的
/// `original-location` 以 `-` 开头；它们不应出现在 BREAKPOINTS 中。
fn is_mi_internal_breakpoint(bkpt: &Value) -> bool {
    bkpt["original-location"]
        .as_str()
        .is_some_and(|s| s.trim_start().starts_with('-'))
}

fn classify_cli_breakpoint(bkpt: &Value) -> TrackedKind {
    if bkpt_is_watchpoint(bkpt) {
        return bkpt_watch_expression(bkpt)
            .map(|expression| TrackedKind::Watch { expression })
            .unwrap_or(TrackedKind::Other);
    }
    if !bkpt_is_normal_breakpoint(bkpt) {
        return TrackedKind::Other;
    }
    if let (Some(path), Some(line)) = (bkpt_source_path(bkpt), bkpt_source_line(bkpt)) {
        return TrackedKind::Source { path, line };
    }
    let location = bkpt["original-location"]
        .as_str()
        .map(str::trim)
        .unwrap_or("");
    if !location.is_empty() && !location.starts_with('-') && !location.starts_with('*') {
        return TrackedKind::Function {
            name: location.to_string(),
        };
    }
    if let Some(func) = bkpt["func"].as_str().filter(|s| !s.is_empty()) {
        return TrackedKind::Function {
            name: func.to_string(),
        };
    }
    TrackedKind::Other
}

fn same_source_path(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 被删除断点的实际位置键，用于判断同一位置是否仍有其它断点（例如同一
/// 行被编辑器与调试控制台各设了一次），从而不让前端误删仍生效的断点。
fn bkpt_source_position(tracked: &TrackedBreakpoint) -> Option<(String, u64)> {
    if let (Some(path), Some(line)) = (
        bkpt_source_path(&tracked.bkpt),
        bkpt_source_line(&tracked.bkpt),
    ) {
        return Some((path, line));
    }
    match &tracked.kind {
        TrackedKind::Source { path, line } => Some((path.clone(), *line)),
        _ => None,
    }
}

/// 发给前端的 `croft/breakpoint` 事件体。
fn breakpoint_event(id: u64, change: &str, kind: &TrackedKind, still_present: bool) -> Value {
    let mut body = json!({
        "change": change,
        "number": id,
        "watchpoint": false,
        "stillPresent": still_present,
    });
    match kind {
        TrackedKind::Source { path, line } => {
            body["path"] = json!(path);
            body["line"] = json!(line);
        }
        TrackedKind::Function { name } => {
            body["function"] = json!(name);
        }
        TrackedKind::Watch { expression } => {
            body["watchpoint"] = json!(true);
            body["expression"] = json!(expression);
        }
        TrackedKind::Other => {}
    }
    body
}
// GDB passes -exec-arguments through the startup shell on Unix.
fn argument(v: &Value) -> Result<String> {
    let s = strv(v)?;
    ensure!(
        !s.chars().any(char::is_control),
        "control character in argument"
    );
    #[cfg(unix)]
    return Ok(format!("'{}'", s.replace(char::from(39), "'\\''")));
    #[cfg(not(unix))]
    quote(s)
}

#[cfg(unix)]
struct Output {
    // 先声明 slave：drop 时先于 master 释放（与 PtyPair 的顺序一致）。
    // 保留 slave 直到 inferior 退出，避免读取线程在 inferior 启动前就收到 EOF。
    slave: Option<Box<dyn portable_pty::SlavePty + Send>>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
    data: std::sync::mpsc::Receiver<String>,
}
#[cfg(unix)]
impl Output {
    fn open(g: &mut Mi) -> Result<Self> {
        let p = portable_pty::native_pty_system().openpty(portable_pty::PtySize::default())?;
        let name = p.master.tty_name().context("missing local PTY")?;
        g.cmd(&format!(
            "-inferior-tty-set {}",
            quote(name.to_str().context("invalid tty path")?)?
        ))?;
        let (tx, data) = sync_channel(64);
        let mut r = p.master.try_clone_reader()?;
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0
                    || tx
                        .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                        .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            slave: Some(p.slave),
            _master: p.master,
            data,
        })
    }
}

/// 排空输出通道：持续转发直到通道断开（slave 都关闭后读取线程退出）或
/// `grace` 内再无新数据（GDB 仍持有 slave 时的超时兜底），避免阻塞退出。
#[cfg(unix)]
fn drain_channel(
    data: &std::sync::mpsc::Receiver<String>,
    grace: Duration,
    mut emit: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let deadline = std::time::Instant::now() + grace;
    loop {
        let remain = deadline.saturating_duration_since(std::time::Instant::now());
        if remain.is_zero() {
            break;
        }
        match data.recv_timeout(remain) {
            Ok(text) => emit(&text)?,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    while let Ok(text) = data.try_recv() {
        emit(&text)?;
    }
    Ok(())
}
struct Session {
    #[cfg(unix)]
    output: Option<Output>,
    g: Mi,
    arm: bool,
    attached: bool,
    ready: bool,
    running: bool,
    entry: bool,
    resume_on_config_done: bool,
    thread: u64,
    points: HashMap<String, Vec<u64>>,
    refs: HashMap<u64, Ref>,
    serial: u64,
    objects: Vec<String>,
    initial: bool,
    /// 当前 GDB 会话中已知断点的缓存（前端 setBreakpoints 创建的断点与控制台
    /// CLI 创建的断点），用于同步 `=breakpoint-created`/`deleted` 通知。
    bkpts: HashMap<u64, TrackedBreakpoint>,
}
impl Session {
    fn start(a: &Value, attached: bool) -> Result<Self> {
        ensure!(
            [
                "jlink",
                "jlinkIndex",
                "jlinkSerial",
                "jlinkPort",
                "swdSpeedKhz",
                "swdAp",
            ]
            .iter()
            .all(|k| a.get(*k).is_none()),
            "J-Link USB requires type=cortex-m3; GNU GDB remote requires target=host:port"
        );
        let arm = match strv(&a["type"])? {
            "arm-none-eabi-gdb" => true,
            "gdb" | "x86_64-gdb" => false,
            _ => bail!("unknown GDB type"),
        };
        let target = a["target"].as_str();
        let pid = a["processId"].as_u64().filter(|x| *x > 0);
        ensure!(
            !arm || (attached && target.is_some()),
            "Cortex-M3 requires attach and target"
        );
        ensure!(
            if attached {
                target.is_some() ^ pid.is_some()
            } else {
                target.is_none() && pid.is_none()
            },
            "attach requires exactly one of target or processId, launch accepts neither"
        );
        if let Some(s) = target {
            endpoint(s)?
        }
        let program = a["program"].as_str();
        ensure!(program.is_some() || pid.is_some(), "program required");
        if let Some(p) = program {
            check_elf(p, arm)?
        }
        // ARM attach 默认与原生 cortex-m3 后端一致：把 ELF 加载到目标 RAM，
        // 设置 SP/PC 停在入口；loadOnAttach:false 可恢复纯 attach 只读连接。
        let load_on_attach = match a.get("loadOnAttach") {
            None | Some(Value::Null) => arm,
            Some(Value::Bool(v)) => *v,
            Some(_) => bail!("loadOnAttach must be a boolean"),
        };
        ensure!(
            !load_on_attach || arm,
            "loadOnAttach requires arm-none-eabi-gdb attach"
        );
        let arm_load = if load_on_attach {
            Some(arm_load_info(
                program.context("program required for ARM load")?,
            )?)
        } else {
            None
        };
        // stopAtEntry 是 stopOnEntry 的兼容别名；ARM 加载后默认停在入口。
        let entry = a["stopOnEntry"]
            .as_bool()
            .or_else(|| a["stopAtEntry"].as_bool())
            .unwrap_or(arm && load_on_attach);
        let path = a["gdbPath"]
            .as_str()
            .unwrap_or(if arm { "arm-none-eabi-gdb" } else { "gdb" });
        let mut g = Mi::new(path)?;
        #[cfg(unix)]
        let mut output = None;
        for cmd in [
            "-gdb-set pagination off",
            "-gdb-set confirm off",
            "-gdb-set mi-async on",
            "-gdb-set print elements 100",
            "-gdb-set may-call-functions off",
        ] {
            g.cmd(cmd)?;
        }
        if let Some(p) = program {
            g.cmd(&format!("-file-exec-and-symbols {}", quote(p)?))?;
        }
        if let Some(map) = a["sourceFileMap"].as_object() {
            for (from, to) in map {
                let line = format!("set substitute-path {} {}", quote(from)?, quote(strv(to)?)?);
                g.cmd(&format!("-interpreter-exec console {}", quote(&line)?))?;
            }
        }
        if let Some(s) = target {
            g.cmd(&format!("-target-select remote {s}"))?;
        } else if let Some(n) = pid {
            g.cmd(&format!("-target-attach {n}"))?;
        } else {
            // Keep the inferior's stdout separate from MI records.
            #[cfg(unix)]
            {
                output = Some(Output::open(&mut g)?);
            }
            g.cmd("-gdb-set startup-with-shell on")?;
            if let Some(env) = a["env"].as_object() {
                for (k, v) in env {
                    ensure!(
                        !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                        "invalid environment name"
                    );
                    g.cmd(&format!("-gdb-set environment {k}={}", strv(v)?))?;
                }
            }
            let args = items(&a["args"])
                .iter()
                .map(argument)
                .collect::<Result<Vec<_>>>()?;
            if !args.is_empty() {
                g.cmd(&format!("-exec-arguments {}", args.join(" ")))?;
            }
        }
        if arm {
            let mem = g.cmd("-data-read-memory-bytes 0xe000ed00 4")?;
            let bytes = strv(&mem["memory"][0]["contents"])?;
            let id = u32::from_str_radix(bytes, 16)?.swap_bytes();
            ensure!(
                id & 0xff00fff0 == 0x4100c230,
                "target is not Cortex-M3 (CPUID {id:#x})"
            );
        }
        if let Some(load) = &arm_load {
            // 由 GDB 按 ELF 的 PT_LOAD 段下载到目标地址（N20 等 RAM 固件由
            // J-Link GDB Server 写入 SRAM）；下载完成后显式从向量表设置
            // 初始 SP，并把 PC 设为 ELF 入口（保留 Thumb 位）。
            g.cmd_timeout("-target-download", Duration::from_secs(60))
                .context("GDB failed to load ELF into target")?;
            if let Some(sp) = load.initial_sp {
                let set = format!("set $sp = {sp:#x}");
                g.cmd(&format!("-interpreter-exec console {}", quote(&set)?))
                    .context("GDB failed to set initial SP")?;
            }
            let set = format!("set $pc = {:#x}", load.entry);
            g.cmd(&format!("-interpreter-exec console {}", quote(&set)?))
                .context("GDB failed to set entry PC")?;
            let sp = load
                .initial_sp
                .map(|sp| format!("{sp:#010x}"))
                .unwrap_or_else(|| String::from("unchanged"));
            g.queue.push_back(Record(
                "output".into(),
                json!({
                    "category": "console",
                    "output": format!(
                        "[load] ELF loaded, PC = {:#010x}, SP = {sp}\n",
                        load.entry
                    )
                }),
            ));
        }
        let thread = if attached {
            let t = g.cmd("-thread-info")?;
            let id = num(&t["current-thread-id"]).or_else(|_| num(&t["threads"][0]["id"]))?;
            if !arm && let Some(arch) = t["threads"][0]["frame"]["arch"].as_str() {
                ensure!(arch.contains("x86-64"), "target architecture {arch}")
            }
            id
        } else {
            1
        };
        g.queue.retain(|r| r.0 == "output");
        Ok(Self {
            g,
            arm,
            attached,
            #[cfg(unix)]
            output,
            ready: false,
            running: false,
            entry,
            resume_on_config_done: arm && load_on_attach && !entry,
            thread,
            points: HashMap::new(),
            refs: HashMap::new(),
            serial: 0,
            objects: vec![],
            initial: false,
            bkpts: HashMap::new(),
        })
    }
    fn handle(&mut self, r: Ref) -> u64 {
        self.serial += 1;
        self.refs.insert(self.serial, r);
        self.serial
    }
    fn frame(&self, id: &Value) -> Result<(u64, u64)> {
        if id.is_null() {
            return Ok((self.thread, 0));
        }
        match self.refs.get(&num(id)?) {
            Some(Ref::Frame(t, f)) => Ok((*t, *f)),
            _ => bail!("stale frame"),
        }
    }
    fn clear(&mut self) {
        self.refs.clear();
        for obj in self.objects.drain(..) {
            let _ = self.g.cmd(&format!("-var-delete {obj}"));
        }
    }
    fn breakpoints(&mut self, a: &Value, functions: bool) -> Result<Value> {
        let file = if functions {
            ""
        } else {
            strv(&a["source"]["path"])?
        };
        // Croft 的 breakpoint_reports 按 source.path 归并未验证断点；源码断点
        // 的成功与失败报告都带上原 source，否则会被前端全部丢弃。
        let source = (!functions && a["source"].is_object()).then(|| a["source"].clone());
        let group = if functions {
            "functions".to_string()
        } else {
            self.file_group_key(file)
        };
        if let Some(old) = self.points.get(&group) {
            // 已被调试控制台删除的旧号不再发给 GDB，避免 `-break-delete`
            // 因编号不存在而让整次 setBreakpoints 失败。
            let live: Vec<u64> = old
                .iter()
                .copied()
                .filter(|id| self.bkpts.contains_key(id))
                .collect();
            if !live.is_empty() {
                let ids = live
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(" ");
                self.g.cmd(&format!("-break-delete {ids}"))?;
            }
            for id in live {
                self.bkpts.remove(&id);
            }
        }
        let mut result = vec![];
        let mut ids = vec![];
        for b in items(&a["breakpoints"]) {
            let bp = (|| -> Result<Value> {
                ensure!(
                    b["logMessage"].as_str().unwrap_or("").is_empty(),
                    "logpoints unsupported by this backend"
                );
                let mut cmd = if self.arm {
                    "-break-insert -h".to_owned()
                } else {
                    "-break-insert".to_owned()
                };
                if let Some(c) = b["condition"].as_str().filter(|s| !s.is_empty()) {
                    cmd += &format!(" -c {}", quote(c)?);
                }
                if let Some(c) = b["hitCondition"].as_str().filter(|s| !s.is_empty()) {
                    let n = c.parse::<u32>()?;
                    ensure!(n > 0, "expected positive hit count");
                    cmd += &format!(" -i {}", n - 1);
                }
                if functions {
                    cmd += &format!(" --function {}", quote(strv(&b["name"])?)?);
                } else {
                    cmd += &format!(" --source {} --line {}", quote(file)?, num(&b["line"])?);
                }
                let v = self.g.cmd(&cmd)?;
                let p = &v["bkpt"];
                let id = num(&p["number"])?;
                ids.push(id);
                let kind = if functions {
                    TrackedKind::Function {
                        name: b["name"].as_str().unwrap_or("").to_string(),
                    }
                } else {
                    TrackedKind::Source {
                        path: file.to_string(),
                        line: b["line"].as_u64().unwrap_or(0),
                    }
                };
                self.bkpts.insert(
                    id,
                    TrackedBreakpoint {
                        bkpt: p.clone(),
                        kind,
                    },
                );
                let mut out = json!({"id":id,"verified":true,"line":num(&p["line"]).ok().or(b["line"].as_u64())});
                if let Some(source) = &source {
                    out["source"] = source.clone();
                }
                Ok(out)
            })();
            result.push(bp.unwrap_or_else(|e| {
                let mut out = json!({"verified":false,"message":e.to_string(),"line":b["line"]});
                if let Some(source) = &source {
                    out["source"] = source.clone();
                }
                out
            }))
        }
        self.points.insert(group, ids);
        Ok(json!({"breakpoints":result}))
    }

    /// 源码文件对应的 `points` 分组键：复用已有（可能是控制台断点创建的）
    /// 分组，路径不同写法（相对/绝对、软链接）时也能归到同一组一起替换。
    fn file_group_key(&self, file: &str) -> String {
        let direct = format!("file:{file}");
        if self.points.contains_key(&direct) {
            return direct;
        }
        if let Some(existing) = self
            .points
            .keys()
            .filter_map(|k| k.strip_prefix("file:"))
            .find(|existing| same_source_path(existing, file))
        {
            return format!("file:{existing}");
        }
        direct
    }

    /// 处理 GDB 断点异步通知（`=breakpoint-created` / `=breakpoint-modified`）：
    /// 调试控制台执行 `break` / `watch` / `rwatch` / `awatch` 等命令后，
    /// 把新增断点同步给前端并登记到 `points` 分组。
    fn handle_breakpoint_notification(
        &mut self,
        w: &mut Writer,
        _kind: &str,
        v: &Value,
    ) -> Result<()> {
        let bkpt = &v["bkpt"];
        let Ok(id) = num(&bkpt["number"]) else {
            return Ok(());
        };
        // 已在缓存中的断点只刷新原始数据，不再重复通知前端。这样控制台命令
        // 之后的 `-break-list` 对账与随后到达的异步通知不会重复创建条目。
        if let Some(tracked) = self.bkpts.get_mut(&id) {
            tracked.bkpt = bkpt.clone();
            return Ok(());
        }
        let bp_kind = classify_cli_breakpoint(bkpt);
        if matches!(bp_kind, TrackedKind::Other) {
            return Ok(());
        }
        // `-exec-run --start` 等 MI 内部临时断点不进入 BREAKPOINTS；watchpoint
        // 的 `original-location` 可能带 `-l` 等选项，不按内部断点过滤。
        if !matches!(bp_kind, TrackedKind::Watch { .. }) && is_mi_internal_breakpoint(bkpt) {
            return Ok(());
        }
        self.bkpts.insert(
            id,
            TrackedBreakpoint {
                bkpt: bkpt.clone(),
                kind: bp_kind.clone(),
            },
        );
        match &bp_kind {
            TrackedKind::Source { .. } => {
                let file = bkpt_source_path(bkpt).unwrap_or_default();
                if !file.is_empty() {
                    let group = self.file_group_key(&file);
                    let ids = self.points.entry(group).or_default();
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
            TrackedKind::Function { .. } => {
                let ids = self.points.entry("functions".to_string()).or_default();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            TrackedKind::Watch { .. } | TrackedKind::Other => {}
        }
        w.event(
            "croft/breakpoint",
            breakpoint_event(id, "created", &bp_kind, false),
        )?;
        Ok(())
    }

    /// 用 `-break-list` 对账 GDB 侧 watchpoint 与本地缓存：控制台 `watch` /
    /// `rwatch` / `awatch` 或 `delete` 执行后调用，补发缺失的 `croft/breakpoint`
    /// 事件并把已消失的 watchpoint 从缓存与前端 WATCH 移除。部分 GDB/远程目标
    /// 的异步通知可能延迟或缺失，对账保证 WATCH 面板与控制台创建结果一致。
    fn sync_watchpoints_from_break_list(&mut self) -> Result<()> {
        let v = self.g.cmd("-break-list")?;
        let mut live: HashMap<u64, Value> = HashMap::new();
        for item in items(&v["BreakpointTable"]["body"]) {
            // MI 解析器会把数组里的 `bkpt={...}` 解包成 bkpt 对象本身；
            // 兼容带显式 `bkpt` 包装的结构。
            let bkpt = item.get("bkpt").filter(|v| v.is_object()).unwrap_or(item);
            let Ok(id) = num(&bkpt["number"]) else {
                continue;
            };
            if bkpt_is_watchpoint(bkpt) {
                live.insert(id, bkpt.clone());
            }
        }
        let mut events = Vec::new();
        for (&id, bkpt) in &live {
            if self.bkpts.contains_key(&id) {
                continue;
            }
            let Some(expression) = bkpt_watch_expression(bkpt) else {
                continue;
            };
            let bp_kind = TrackedKind::Watch { expression };
            self.bkpts.insert(
                id,
                TrackedBreakpoint {
                    bkpt: bkpt.clone(),
                    kind: bp_kind.clone(),
                },
            );
            events.push((id, breakpoint_event(id, "created", &bp_kind, false)));
        }
        let removed: Vec<u64> = self
            .bkpts
            .iter()
            .filter(|(id, tracked)| {
                matches!(tracked.kind, TrackedKind::Watch { .. }) && !live.contains_key(id)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in removed {
            if let Some(tracked) = self.bkpts.remove(&id) {
                let still_present = self.breakpoint_location_remains(&tracked);
                events.push((
                    id,
                    breakpoint_event(id, "deleted", &tracked.kind, still_present),
                ));
            }
        }
        events.sort_by_key(|(id, _)| *id);
        for (_, body) in events {
            self.g
                .queue
                .push_back(Record("croft/breakpoint".into(), body));
        }
        ensure!(self.g.queue.len() < 8192, "MI event backlog");
        Ok(())
    }

    /// 处理 `croft/deleteBreakpoints`：前端从 WATCH 删除/编辑表达式时，删除
    /// 对应的 GDB 断点（控制台创建的 watchpoint）。MI 的 `-break-delete` 不产生
    /// `=breakpoint-deleted` 通知，这里主动生成等价事件并入队由 `events()` 发送。
    fn delete_breakpoints(&mut self, ids: &[u64]) -> Result<()> {
        let mut events = Vec::new();
        for &id in ids {
            for group in self.points.values_mut() {
                group.retain(|n| *n != id);
            }
            self.points.retain(|_, group| !group.is_empty());
            if let Some(tracked) = self.bkpts.remove(&id)
                && !matches!(tracked.kind, TrackedKind::Other)
            {
                let still_present = self.breakpoint_location_remains(&tracked);
                events.push(breakpoint_event(
                    id,
                    "deleted",
                    &tracked.kind,
                    still_present,
                ));
            }
            // 编号可能已被控制台删除，忽略单个失败，继续删其余编号。
            let _ = self.g.cmd(&format!("-break-delete {id}"));
        }
        for body in events {
            self.g
                .queue
                .push_back(Record("croft/breakpoint".into(), body));
        }
        ensure!(self.g.queue.len() < 8192, "MI event backlog");
        Ok(())
    }

    /// 处理 `=breakpoint-deleted`：从所有分组中移除已删断点号（GDB 控制台
    /// `delete` 也可能删除前端推送的断点），并告知前端从 BREAKPOINTS / WATCH
    /// 移除对应条目；同一位置仍有其它断点时保留前端条目。
    fn handle_breakpoint_deleted(&mut self, w: &mut Writer, v: &Value) -> Result<()> {
        let Ok(id) = num(&v["id"]) else {
            return Ok(());
        };
        for ids in self.points.values_mut() {
            ids.retain(|n| *n != id);
        }
        self.points.retain(|_, ids| !ids.is_empty());
        let Some(tracked) = self.bkpts.remove(&id) else {
            return Ok(());
        };
        if matches!(tracked.kind, TrackedKind::Other) {
            return Ok(());
        }
        let still_present = self.breakpoint_location_remains(&tracked);
        w.event(
            "croft/breakpoint",
            breakpoint_event(id, "deleted", &tracked.kind, still_present),
        )?;
        Ok(())
    }

    /// 被删断点的位置（源码行 / 函数名 / watch 表达式）是否仍有其它断点。
    fn breakpoint_location_remains(&self, removed: &TrackedBreakpoint) -> bool {
        match &removed.kind {
            TrackedKind::Watch { expression } => {
                self.bkpts.values().any(|other| match &other.kind {
                    TrackedKind::Watch { expression: e } => e.trim() == expression.trim(),
                    _ => false,
                })
            }
            TrackedKind::Source { .. } => {
                let Some((path, line)) = bkpt_source_position(removed) else {
                    return false;
                };
                self.bkpts.values().any(|other| {
                    matches!(other.kind, TrackedKind::Source { .. })
                        && bkpt_source_position(other)
                            .is_some_and(|(p, l)| l == line && same_source_path(&p, &path))
                })
            }
            TrackedKind::Function { name } => self.bkpts.values().any(|other| match &other.kind {
                TrackedKind::Function { name: other_name } => other_name.trim() == name.trim(),
                _ => false,
            }),
            TrackedKind::Other => false,
        }
    }
    fn var(&mut self, name: &str, t: u64, f: u64) -> Result<Value> {
        ensure!(self.objects.len() < 512, "variable limit");
        let o = self.g.cmd(&format!(
            "-var-create --thread {t} --frame {f} - * {}",
            quote(name)?
        ))?;
        let key = strv(&o["name"])?.to_owned();
        self.objects.push(key.clone());
        let id = if num(&o["numchild"])? > 0 {
            self.handle(Ref::Children(key))
        } else {
            0
        };
        Ok(
            json!({"name":name,"value":o["value"],"result":o["value"],"type":o["type"],"variablesReference":id,"evaluateName":name}),
        )
    }
    fn variables(&mut self, a: &Value) -> Result<Value> {
        let r = self
            .refs
            .get(&num(&a["variablesReference"])?)
            .context("stale scope")?
            .clone();
        let mut vars = vec![];
        match r {
            Ref::Locals(t, f) => {
                let v = self.g.cmd(&format!(
                    "-stack-list-variables --thread {t} --frame {f} --simple-values"
                ))?;
                for x in items(&v["variables"]).iter().take(512) {
                    let name = strv(&x["name"])?;
                    if x["value"].is_null()
                        && let Ok(o) = self.var(name, t, f)
                    {
                        vars.push(o);
                        continue;
                    }
                    vars.push(json!({"name":name,"value":x["value"].as_str().unwrap_or("<unavailable>"),"type":x["type"],"variablesReference":0,"evaluateName":name}))
                }
            }
            Ref::Registers(t, f) => {
                let names = self.g.cmd("-data-list-register-names")?;
                let v = self.g.cmd(&format!(
                    "-data-list-register-values --thread {t} --frame {f} x"
                ))?;
                for x in items(&v["register-values"]) {
                    let i = num(&x["number"])? as usize;
                    if let Some(n) = names["register-names"][i]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        vars.push(json!({"name":n,"value":x["value"],"variablesReference":0}))
                    }
                }
            }
            Ref::Children(key) => {
                let start = a["start"].as_u64().unwrap_or(0);
                let count = a["count"]
                    .as_u64()
                    .filter(|v| *v != 0)
                    .unwrap_or(256)
                    .min(512);
                let v = self.g.cmd(&format!(
                    "-var-list-children --all-values {key} {start} {}",
                    start.saturating_add(count)
                ))?;
                for x in items(&v["children"]) {
                    let id = if num(&x["numchild"])? > 0 {
                        self.handle(Ref::Children(strv(&x["name"])?.into()))
                    } else {
                        0
                    };
                    vars.push(json!({"name":x["exp"],"value":x["value"].as_str().unwrap_or(""),"type":x["type"],"variablesReference":id}))
                }
            }
            _ => bail!("expected scope"),
        }
        Ok(json!({"variables":vars}))
    }

    fn request(&mut self, cmd: &str, a: &Value) -> Result<Value> {
        let t = a["threadId"].as_u64().unwrap_or(self.thread);
        match cmd {
            "configurationDone" if !self.ready => {
                if self.attached {
                    if self.resume_on_config_done {
                        self.g
                            .cmd(&format!("-exec-continue --thread {}", self.thread))?;
                        self.running = true;
                    } else {
                        self.initial = true
                    }
                } else {
                    self.g.cmd(if self.entry {
                        "-exec-run --start"
                    } else {
                        "-exec-run"
                    })?;
                    self.running = true
                }
                self.ready = true;
                Ok(json!({}))
            }
            "setExceptionBreakpoints" => Ok(json!({})),
            "setBreakpoints" | "setFunctionBreakpoints" => {
                self.breakpoints(a, cmd == "setFunctionBreakpoints")
            }
            "threads" => {
                let v = self.g.cmd("-thread-info")?;
                let mut threads = vec![];
                for x in items(&v["threads"]) {
                    threads.push(json!({"id":num(&x["id"])?,"name":x["name"].as_str().or(x["target-id"].as_str()).unwrap_or("thread")}))
                }
                Ok(json!({"threads":threads}))
            }
            "pause" if self.running => {
                self.interrupt()?;
                Ok(json!({}))
            }
            // 前端删除 WATCH 表达式时同步删除 GDB 中对应的 watchpoint：
            // 目标运行中也可以删除，因此放在暂停态检查之前。
            "croft/deleteBreakpoints" => {
                ensure!(self.ready, "wait for the debugger to finish starting");
                let ids: Vec<u64> = items(&a["numbers"])
                    .iter()
                    .filter_map(|v| num(v).ok())
                    .collect();
                self.delete_breakpoints(&ids)?;
                Ok(json!({}))
            }
            _ if !self.ready || self.running => bail!("wait for a stopped target"),
            "stackTrace" => {
                let from = a["startFrame"].as_u64().unwrap_or(0);
                let n = a["levels"]
                    .as_u64()
                    .filter(|v| *v > 0)
                    .unwrap_or(128)
                    .min(512);
                let v = self.g.cmd(&format!(
                    "-stack-list-frames --thread {t} {from} {}",
                    from.saturating_add(n - 1)
                ))?;
                let mut frames = vec![];
                for x in items(&v["stack"]) {
                    let mut frame = json!({"id":self.handle(Ref::Frame(t,num(&x["level"])?)),"name":x["func"].as_str().unwrap_or("??"),"instructionPointerReference":x["addr"],"line":num(&x["line"]).unwrap_or(0),"column":1});
                    if let Some(p) = x["fullname"].as_str().or(x["file"].as_str()) {
                        frame["source"] = json!({"path":p,"name":x["file"]})
                    }
                    frames.push(frame)
                }
                Ok(json!({"stackFrames":frames}))
            }
            "scopes" => {
                let (t, f) = self.frame(&a["frameId"])?;
                Ok(
                    json!({"scopes":[{"name":"Locals","variablesReference":self.handle(Ref::Locals(t,f)),"expensive":false},{"name":"Registers","variablesReference":self.handle(Ref::Registers(t,f)),"expensive":true}]}),
                )
            }
            "variables" => self.variables(a),
            "evaluate" => {
                let (t, f) = self.frame(&a["frameId"])?;
                let e = strv(&a["expression"])?;
                if a["context"] == "repl"
                    && let Some(line) = gdb_console_command(e)
                {
                    ensure!(
                        !forbidden_gdb_console_command(&line, false),
                        "command not allowed: shell/source/python/eval are disabled in the debug console"
                    );
                    // `next`/`step`/`continue`/`finish` 等会让目标重新运行：
                    // 先清掉当前停止点的 varobj，运行中不能再发 `-var-delete`。
                    if gdb_command_resumes(&line) {
                        self.clear();
                    }
                    let (status, _) = self
                        .g
                        .cmd_record_timeout(
                            &format!(
                                "-interpreter-exec --thread {t} --frame {f} console {}",
                                quote(&line)?
                            ),
                            Duration::from_secs(60),
                        )
                        .with_context(|| format!("GDB command failed: {line}"))?;
                    if status == "running" {
                        self.running = true;
                        // 未在预判集合里的命令也可能恢复运行；丢弃已失效的
                        // varobj 句柄，避免后续请求引用旧对象。
                        self.refs.clear();
                        self.objects.clear();
                        return Ok(json!({
                            "result": "",
                            "variablesReference": 0,
                            "running": true
                        }));
                    }
                    // `watch`/`rwatch`/`awatch` 与 `delete` 会改变 watchpoint
                    // 集合：用 `-break-list` 对账，避免异步通知延迟/缺失时
                    // WATCH 面板与控制台结果不同步。
                    let verb = line
                        .trim_start()
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(
                        verb.as_str(),
                        "watch"
                            | "rwatch"
                            | "awatch"
                            | "wa"
                            | "rw"
                            | "aw"
                            | "delete"
                            | "d"
                            | "clear"
                    ) {
                        let _ = self.sync_watchpoints_from_break_list();
                    }
                    return Ok(json!({"result":"","variablesReference":0}));
                }
                self.var(e, t, f)
            }
            "readMemory" | "disassemble" => {
                let addr = num(&a["memoryReference"])?
                    .checked_add_signed(a["offset"].as_i64().unwrap_or(0))
                    .context("address overflow")?;
                if cmd == "readMemory" {
                    let n = num(&a["count"])?;
                    ensure!((1..=4096).contains(&n), "read limit");
                    let v = self
                        .g
                        .cmd(&format!("-data-read-memory-bytes {addr:#x} {n}"))?;
                    let m = &v["memory"][0];
                    ensure!(num(&m["begin"])? == addr, "partial read");
                    let h = strv(&m["contents"])?;
                    ensure!(h.len() == 2 * n as usize && h.is_ascii(), "short read");
                    let b = (0..h.len())
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&h[i..i + 2], 16))
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    Ok(json!({"address":format!("{addr:#x}"),"data":STANDARD.encode(b)}))
                } else {
                    let n = num(&a["instructionCount"])?;
                    let skip = a["instructionOffset"].as_i64().unwrap_or(0);
                    ensure!(
                        (1..=256).contains(&n) && (0..=256).contains(&skip),
                        "expected forward disassembly of at most 256 instructions"
                    );
                    let v = self.g.cmd(&format!(
                        "-data-disassemble -s {addr:#x} -e {} -- 2",
                        addr.checked_add((n + skip as u64) * if self.arm { 4 } else { 15 })
                            .context("address overflow")?
                    ))?;
                    let rows=items(&v["asm_insns"]).iter().skip(skip as usize).take(n as usize).map(|x|json!({"address":x["address"],"instruction":x["inst"],"instructionBytes":x["opcodes"]})).collect::<Vec<_>>();
                    Ok(json!({"instructions":rows}))
                }
            }
            "continue" | "stepIn" | "next" | "stepOut" => {
                let inst = a["granularity"] == "instruction";
                let c = match cmd {
                    "continue" => "-exec-continue",
                    "stepIn" if inst => "-exec-step-instruction",
                    "next" if inst => "-exec-next-instruction",
                    "stepIn" => "-exec-step",
                    "next" => "-exec-next",
                    _ => "-exec-finish",
                };
                self.clear();
                self.g.cmd(&format!("{c} --thread {t}"))?;
                self.running = true;
                Ok(json!({"allThreadsContinued":true}))
            }
            _ => bail!("unsupported request {cmd}"),
        }
    }
    // A successful MI result acknowledges the request. The target can still
    // be executing until GDB reports *stopped. Keep all records in event order.
    fn interrupt(&mut self) -> Result<()> {
        self.g.cmd("-exec-interrupt --all")?;
        let until = std::time::Instant::now() + Duration::from_secs(3);
        let mut pending = std::collections::VecDeque::new();
        while std::time::Instant::now() < until && pending.len() < 8192 {
            if let Some(rec) = self.g.poll()? {
                let done = rec.0 == "stopped";
                pending.push_back(rec);
                if done {
                    pending.append(&mut self.g.queue);
                    self.g.queue = pending;
                    return Ok(());
                }
            } else {
                std::thread::sleep(Duration::from_millis(5))
            }
        }
        pending.append(&mut self.g.queue);
        self.g.queue = pending;
        bail!("GDB did not confirm a stop within 3 s. Check the remote server and target.")
    }
    fn close(&mut self) -> Result<()> {
        if self.running {
            self.interrupt()?;
        }
        if self.attached {
            self.g.cmd("-target-detach")?;
        }
        self.g.cmd("-gdb-exit")?;
        Ok(())
    }
    /// 在 inferior 退出时排空 PTY stdout：释放父进程持有的 slave 端，让读取
    /// 线程在所有写端关闭后读到 EOF/EIO 并排尽内核缓冲区中的最后输出；
    /// 若 GDB 仍持有 slave 导致未断开，则用超时兜底避免阻塞退出流程。
    #[cfg(unix)]
    fn drain_output(&mut self, w: &mut Writer) -> Result<()> {
        let Some(output) = &mut self.output else {
            return Ok(());
        };
        output.slave.take();
        drain_channel(&output.data, Duration::from_secs(2), |text| {
            w.event("output", json!({"category":"stdout","output":text}))
        })
    }
    fn events(&mut self, w: &mut Writer) -> Result<bool> {
        ensure!(!self.g.lost, "GDB connection lost");
        #[cfg(unix)]
        if let Some(output) = &self.output {
            for text in output.data.try_iter().take(64) {
                w.event("output", json!({"category":"stdout","output":text}))?;
            }
        }
        if self.initial {
            self.initial = false;
            w.event(
                "stopped",
                json!({"reason":"entry","threadId":self.thread,"allThreadsStopped":true}),
            )?;
        }
        for _ in 0..128 {
            let Some(Record(k, v)) = self.g.poll()? else {
                break;
            };
            match k.as_str() {
                "output" => w.event("output", v)?,
                "running" => {
                    self.running = true;
                    w.event(
                        "continued",
                        json!({"threadId":self.thread,"allThreadsContinued":true}),
                    )?
                }
                "stopped" => {
                    self.running = false;
                    let r = v["reason"].as_str().unwrap_or("pause");
                    if r.starts_with("exited") {
                        let exit_code = num(&v["exit-code"]).unwrap_or(0);
                        // 先发出队列里剩余的 GDB output 和 PTY 中程序退出前的
                        // 最后 stdout，再发 exited/terminated，避免截断输出。
                        while let Some(Record(k, v)) = self.g.queue.pop_front() {
                            if k == "output" {
                                w.event("output", v)?;
                            }
                        }
                        #[cfg(unix)]
                        self.drain_output(w)?;
                        w.event("exited", json!({"exitCode": exit_code}))?;
                        return Ok(true);
                    }
                    self.thread = num(&v["thread-id"]).unwrap_or(self.thread);
                    let reason = match r {
                        "breakpoint-hit" => "breakpoint",
                        "end-stepping-range" | "function-finished" | "location-reached" => "step",
                        "signal-received" if v["signal-name"] != "SIGINT" => "exception",
                        _ => "pause",
                    };
                    let mut body = json!({"reason":reason,"threadId":self.thread,"allThreadsStopped":true,"description":v["signal-name"].as_str().unwrap_or(r)});
                    if let Ok(id) = num(&v["bkptno"]) {
                        body["hitBreakpointIds"] = json!([id])
                    }
                    w.event("stopped", body)?;
                }
                "breakpoint-created" | "breakpoint-modified" => {
                    self.handle_breakpoint_notification(w, &k, &v)?;
                }
                "breakpoint-deleted" => {
                    self.handle_breakpoint_deleted(w, &v)?;
                }
                // 桥接层内部生成的事件（例如前端删除 watchpoint 后的
                // `croft/breakpoint` deleted 通知）。
                "croft/breakpoint" => {
                    w.event("croft/breakpoint", v)?;
                }
                _ => (),
            }
        }
        Ok(false)
    }
}

pub fn serve() -> Result<()> {
    let (tx, rx) = sync_channel(64);
    std::thread::spawn(move || {
        let mut r = io::stdin().lock();
        while let Ok(q) = read_dap(&mut r) {
            if tx.send(q).is_err() {
                break;
            }
        }
    });
    let mut w = Writer::new();
    let mut session: Option<Session> = None;
    let mut init = false;
    loop {
        if let Some(s) = session.as_mut() {
            match s.events(&mut w) {
                Ok(false) => (),
                Ok(true) => break,
                Err(e) => {
                    w.event(
                        "output",
                        json!({"category":"stderr","output":format!("{e:#}\n")}),
                    )?;
                    break;
                }
            }
        }
        let q = match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(v) => v,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(_) => {
                if let Some(s) = session.as_mut() {
                    let _ = s.close();
                }
                return Ok(());
            }
        };
        let cmd = q["command"].as_str().unwrap_or("");
        let a = &q["arguments"];
        match cmd {
            "initialize" if !init => {
                init = true;
                w.reply(&q,Ok(json!({"supportsConfigurationDoneRequest":true,"supportsFunctionBreakpoints":true,"supportsConditionalBreakpoints":true,"supportsHitConditionalBreakpoints":true,"supportsReadMemoryRequest":true,"supportsDisassembleRequest":true,"supportsSteppingGranularity":true})))?
            }
            "launch" | "attach" if init && session.is_none() => {
                match Session::start(a, cmd == "attach") {
                    Ok(s) => {
                        session = Some(s);
                        w.reply(&q, Ok(json!({})))?;
                        w.event("initialized", json!({}))?;
                    }
                    Err(e) => {
                        w.reply(&q, Err(e))?;
                        break;
                    }
                }
            }
            "disconnect" => {
                let result = match session.as_mut() {
                    Some(s) => {
                        let result = s.close();
                        // 断开阶段（interrupt/detach/quit）产生的命令日志在
                        // break 之前刷给前端，不随会话销毁丢失。
                        while let Some(Record(k, v)) = s.g.queue.pop_front() {
                            if k == "output" {
                                w.event("output", v)?;
                            }
                        }
                        result
                    }
                    None => Ok(()),
                };
                w.reply(&q, result.map(|_| json!({})))?;
                break;
            }
            _ => {
                let r = session
                    .as_mut()
                    .context("initialize and launch or attach first")
                    .and_then(|s| s.request(cmd, a));
                let failed = cmd == "configurationDone" && r.is_err();
                w.reply(&q, r)?;
                if failed {
                    break;
                }
            }
        }
    }
    w.event("terminated", json!({}))
}
#[test]
fn addresses() {
    assert!(endpoint("127.0.0.1:3333").is_ok());
    assert!(endpoint("|shell:12").is_err());
    assert!(endpoint("localhost:0").is_err());
    assert!(endpoint("localhost:123\nrun").is_err());
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    /// 串行化会创建/执行 mock GDB 的测试，避免并行 fork/exec 与写脚本
    /// 文件交错触发 ETXTBSY。
    static MOCK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 独占、随机命名且权限为 0700 的临时目录，避免可预测路径被复用或
    /// 跟随符号链接（测试会写出可执行 mock 脚本并运行）。
    struct TempDir(tempfile::TempDir);

    impl TempDir {
        fn new() -> Self {
            Self(tempfile::tempdir().expect("create temp dir"))
        }

        fn path(&self) -> &Path {
            self.0.path()
        }
    }

    /// 写一个仅含 ELF 头的文件，供 check_elf 校验使用。
    fn write_elf(dir: &Path, name: &str, class: u8, data: u8, machine: u16) -> String {
        let mut bytes = [0u8; 52];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = class;
        bytes[5] = data;
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    }

    /// 写一个带单个 PT_LOAD 段和 Cortex-M 向量表的 ARM ELF32 测试镜像。
    fn write_arm_fw(
        dir: &Path,
        name: &str,
        entry: u32,
        sp: u32,
        reset: u32,
        data: &[u8],
    ) -> String {
        let filesz = (8 + data.len()) as u32;
        let mut bytes = vec![0u8; 84];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 1;
        bytes[5] = 1;
        bytes[6] = 1;
        bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&40u16.to_le_bytes());
        bytes[20..24].copy_from_slice(&1u32.to_le_bytes());
        bytes[24..28].copy_from_slice(&entry.to_le_bytes());
        bytes[28..32].copy_from_slice(&52u32.to_le_bytes());
        bytes[40..42].copy_from_slice(&52u16.to_le_bytes());
        bytes[42..44].copy_from_slice(&32u16.to_le_bytes());
        bytes[44..46].copy_from_slice(&1u16.to_le_bytes());
        let p = 52;
        bytes[p..p + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[p + 4..p + 8].copy_from_slice(&84u32.to_le_bytes());
        bytes[p + 8..p + 12].copy_from_slice(&0x2000_0000u32.to_le_bytes());
        bytes[p + 12..p + 16].copy_from_slice(&0x2000_0000u32.to_le_bytes());
        bytes[p + 16..p + 20].copy_from_slice(&filesz.to_le_bytes());
        bytes[p + 20..p + 24].copy_from_slice(&filesz.to_le_bytes());
        bytes[p + 24..p + 28].copy_from_slice(&7u32.to_le_bytes());
        bytes[p + 28..p + 32].copy_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&sp.to_le_bytes());
        bytes.extend_from_slice(&reset.to_le_bytes());
        bytes.extend_from_slice(data);
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn shell_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    const MOCK_GDB: &str = r#"#!/bin/sh
LOG=@LOG@
: > "$LOG"
for arg in "$@"; do
    printf 'ARG %s\n' "$arg" >> "$LOG"
done
while IFS= read -r line; do
    printf 'CMD %s\n' "$line" >> "$LOG"
    token=""
    case "$line" in
        [0-9]*) token="${line%%[!0-9]*}" ;;
    esac
    case "$line" in
        *"-data-read-memory-bytes 0xe000ed00 4"*)
            printf '%s^done,memory=[{begin="0xe000ed00",offset="0x0",end="0xe000ed04",contents="@CPUID@"}]\n' "$token"
            ;;
        *"-data-read-memory-bytes 0x8000000 4"*)
            printf '%s^done,memory=[{begin="0x8000000",offset="0x0",end="0x8000004",contents="01020304"}]\n' "$token"
            ;;
        *"-thread-info"*)
            printf '%s^done,threads=[{id="1",target-id="Thread 1",frame={level="0",addr="0x08000000",func="Reset_Handler",arch="@ARCH@"}}],current-thread-id="1"\n' "$token"
            ;;
        *"-data-disassemble"*)
            printf '%s^done,asm_insns=[{address="0x8000000",inst="nop",opcodes="00bf"},{address="0x8000002",inst="nop",opcodes="00bf"}]\n' "$token"
            ;;
        *"-break-insert"*)
            printf '%s^done,bkpt={number="1",type="breakpoint",disp="keep",enabled="y",addr="0x08000010",func="tick",file="tick.c",line="4"}\n' "$token"
            ;;
        *"-break-list"*)
            if [ -f @WATCHLIST@ ]; then
                sed "s/@TOKEN@/$token/g" @WATCHLIST@
            else
                printf '%s^done,BreakpointTable={body=[]}\n' "$token"
            fi
            ;;
        *"-break-delete 999"*)
            printf '%s^error,msg="No breakpoint number 999."\n' "$token"
            ;;
        *"-target-download"*)
            if [ "@FAIL_LOAD@" = "1" ]; then
                printf '%s^error,msg="simulated load failure"\n' "$token"
            else
                printf '%s^done,address="0x20000009",load-size="12",transfer-rate="1",write-rate="1"\n' "$token"
            fi
            ;;
        *"-exec-run --start"*)
            printf '%s^running\n' "$token"
            ;;
        *"-exec-run"*|*"-exec-continue"*|*"-exec-step"*|*"-exec-next"*|*"-exec-finish"*)
            printf '%s^running\n' "$token"
            ;;
        *"-gdb-exit"*)
            printf '%s^exit\n' "$token"
            exit 0
            ;;
        *)
            printf '%s^done\n' "$token"
            ;;
    esac
done
"#;

    fn mock_gdb(dir: &Path, cpuid: &str, arch: &str) -> (String, PathBuf) {
        mock_gdb_with(dir, cpuid, arch, false)
    }

    fn mock_gdb_with(dir: &Path, cpuid: &str, arch: &str, fail_load: bool) -> (String, PathBuf) {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let log = dir.join(format!("mock-gdb-{id}.log"));
        let script_path = dir.join(format!("mock-gdb-{id}.sh"));
        let watch_list = dir.join("watch-list.txt");
        let script = MOCK_GDB
            .replace("@LOG@", &shell_quote(log.to_str().unwrap()))
            .replace("@WATCHLIST@", &shell_quote(watch_list.to_str().unwrap()))
            .replace("@CPUID@", cpuid)
            .replace("@ARCH@", arch)
            .replace("@FAIL_LOAD@", if fail_load { "1" } else { "0" });
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&script_path)
            .unwrap();
        file.write_all(script.as_bytes()).unwrap();
        drop(file);
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
        (script_path.to_str().unwrap().to_owned(), log)
    }

    #[test]
    fn elf_check_requires_matching_format_and_machine() {
        let dir = TempDir::new();
        let arm = write_elf(dir.path(), "arm.elf", 1, 1, 40);
        let x86 = write_elf(dir.path(), "x86.elf", 2, 1, 62);
        assert!(check_elf(&arm, true).is_ok());
        assert!(check_elf(&x86, false).is_ok());
        let err = check_elf(&x86, true).unwrap_err().to_string();
        assert!(err.contains("expected little-endian ARM ELF32"), "{err}");
        let err = check_elf(&arm, false).unwrap_err().to_string();
        assert!(err.contains("expected little-endian x86-64 ELF64"), "{err}");
        let big_endian = write_elf(dir.path(), "be.elf", 1, 2, 40);
        assert!(check_elf(&big_endian, true).is_err());
        let wrong_machine = write_elf(dir.path(), "m0.elf", 1, 1, 41);
        assert!(check_elf(&wrong_machine, true).is_err());
        assert!(check_elf(dir.path().join("missing.elf").to_str().unwrap(), true).is_err());
    }

    #[test]
    fn argument_quotes_unix_shell_and_rejects_control() {
        assert!(argument(&json!("bad\narg")).is_err());
        assert!(argument(&json!("bad\rarg")).is_err());
        #[cfg(unix)]
        {
            assert_eq!(argument(&json!("two words")).unwrap(), "'two words'");
            assert_eq!(argument(&json!("it's")).unwrap(), "'it'\\''s'");
            assert_eq!(argument(&json!("$HOME")).unwrap(), "'$HOME'");
        }
    }

    #[test]
    fn start_validates_arm_and_native_parameters_before_spawning() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let arm = write_elf(dir.path(), "arm.elf", 1, 1, 40);
        let x86 = write_elf(dir.path(), "x86.elf", 2, 1, 62);

        let err = Session::start(&json!({"type": "bogus"}), false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("unknown GDB type"), "{err}");

        let err = Session::start(&json!({"type": "arm-none-eabi-gdb"}), false)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("Cortex-M3 requires attach and target"),
            "{err}"
        );

        let err = Session::start(&json!({"type": "arm-none-eabi-gdb"}), true)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("Cortex-M3 requires attach and target"),
            "{err}"
        );

        let err = Session::start(&json!({"type": "gdb"}), true)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("attach requires exactly one of target or processId"),
            "{err}"
        );

        let err = Session::start(
            &json!({"type": "gdb", "target": "127.0.0.1:3333", "processId": 1}),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            err.contains("attach requires exactly one of target or processId"),
            "{err}"
        );

        let err = Session::start(&json!({"type": "gdb", "target": "127.0.0.1:3333"}), false)
            .err()
            .unwrap()
            .to_string();
        assert!(
            err.contains("attach requires exactly one of target or processId"),
            "{err}"
        );

        let err = Session::start(&json!({"type": "gdb"}), false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("program required"), "{err}");

        let err = Session::start(
            &json!({"type": "arm-none-eabi-gdb", "program": x86, "target": "127.0.0.1:3333"}),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("expected little-endian ARM ELF32"), "{err}");

        let err = Session::start(&json!({"type": "gdb", "program": arm}), false)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("expected little-endian x86-64 ELF64"), "{err}");

        let err = Session::start(
            &json!({"type": "gdb", "processId": 123, "gdbPath": "/no/such/gdb"}),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("check gdbPath"), "{err}");

        let arm_fw = write_arm_fw(
            dir.path(),
            "arm-fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let err = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": arm_fw,
                "target": "127.0.0.1:3333",
                "gdbPath": "/no/such/gdb",
                "loadOnAttach": "yes"
            }),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("loadOnAttach must be a boolean"), "{err}");

        let err = Session::start(
            &json!({
                "type": "gdb",
                "program": x86,
                "gdbPath": "/no/such/gdb",
                "loadOnAttach": true
            }),
            false,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            err.contains("loadOnAttach requires arm-none-eabi-gdb attach"),
            "{err}"
        );
    }

    #[test]
    fn gdb_console_command_detection() {
        for (input, expected) in [
            ("p/x a", Some("p/x a")),
            ("p a", Some("p a")),
            ("b main", Some("b main")),
            ("info registers", Some("info registers")),
            ("x/4i $pc", Some("x/4i $pc")),
            ("x/4xw 0x20000000", Some("x/4xw 0x20000000")),
            ("set $pc = 0x20000009", Some("set $pc = 0x20000009")),
            ("monitor reset", Some("monitor reset")),
            ("bt", Some("bt")),
            ("disassemble", Some("disassemble")),
            ("watch g", Some("watch g")),
            ("watch -l g", Some("watch -l g")),
            (
                "watch -location phy_need_reset",
                Some("watch -location phy_need_reset"),
            ),
            ("watch *ptr", Some("watch *ptr")),
            ("rwatch &counter", Some("rwatch &counter")),
            ("awatch x + 1", Some("awatch x + 1")),
            ("wa g", Some("wa g")),
            ("rw g", Some("rw g")),
            ("aw g", Some("aw g")),
            ("/gdb info all", Some("info all")),
            ("/gdb load", Some("load")),
            ("/gdb shell true", Some("shell true")),
            ("-exec p/x a", Some("p/x a")),
            ("  /gdb   bt  ", Some("bt")),
            ("shell ls", Some("shell ls")),
            ("!ls", Some("!ls")),
            // 同名变量开头的表达式不能被误判成 GDB 命令。
            ("a + b", None),
            ("counter", None),
            ("$pc", None),
            ("x", None),
            ("i", None),
            ("f", None),
            ("doc", None),
            ("ev", None),
            ("py", None),
            ("so", None),
            ("next + 1", None),
            ("next != 0", None),
            ("frame - 1", None),
            ("frame + 1", None),
            ("run + 1", None),
            ("x + 1", None),
            ("n - 1", None),
            ("p + 1", None),
            ("b + 1", None),
            ("f = 1", None),
            ("x = 1", None),
            ("x != 1", None),
            ("x !=y", None),
            ("i != 0", None),
            ("n != 0", None),
            ("x [0]", None),
            ("i/2", None),
            ("n/2", None),
            ("x/2", None),
            ("p/x", None),
            // 无参数运行控制命令、`info`/`list` 等合法变量名须用 /gdb 或
            // -exec 显式执行。
            ("load", None),
            ("run", None),
            ("next", Some("next")),
            ("list", Some("list")),
            ("info", None),
            ("watch", None),
            ("rwatch", None),
            ("awatch", None),
            ("/gdb", None),
            ("/gdb ", None),
            ("-exec", None),
            ("-exec-continue", None),
        ] {
            assert_eq!(gdb_console_command(input).as_deref(), expected, "{input}");
        }
        for denied in [
            "shell ls",
            "SHELL ls",
            "!true",
            "python print(1)",
            "python-interactive",
            "py print(1)",
            "pi print(1)",
            "source /tmp/x.gdb",
            "so /tmp/x.gdb",
            "eval shell true",
            "ev shell true",
            "define foo",
            "doc foo",
            "document foo",
            "commands 1",
            "compile code 1",
            "if 1",
            "while 1",
            "/gdb shell true",
            "/gdb so /tmp/x.gdb",
            "/gdb so",
            "/gdb py",
            "-exec python print(1)",
        ] {
            let line = gdb_console_command(denied).unwrap_or_default();
            assert!(
                forbidden_gdb_console_command(&line, false),
                "{denied}: {line}"
            );
        }
        for allowed in [
            "p/x a",
            "b main",
            "info registers",
            "x/4i $pc",
            "set $pc = 0x20000009",
            "monitor reset",
            "/gdb load",
            "/gdb info all",
            "bt",
        ] {
            let line = gdb_console_command(allowed).unwrap();
            assert!(
                !forbidden_gdb_console_command(&line, false),
                "{allowed}: {line}"
            );
        }
    }

    /// watchpoint 识别对缺 `type` / 不同 `type` 拼写保持宽松；表达式剥离
    /// `watch -l`/`-location` 前缀；带 `-l` 的 watchpoint 不按 MI 内部断点过滤。
    #[test]
    fn watchpoint_helpers_classify_and_strip_location() {
        for bkpt in [
            json!({"type": "watchpoint", "what": "g"}),
            json!({"type": "hw watchpoint", "what": "g"}),
            json!({"type": "read watchpoint", "what": "g"}),
            json!({"type": "acc watchpoint", "what": "g"}),
            json!({"what": "g"}),
            json!({"wpt": {"expression": "g"}}),
            json!({"type": "watchpoint", "original-location": "g"}),
        ] {
            assert!(bkpt_is_watchpoint(&bkpt), "{bkpt}");
        }
        for bkpt in [
            json!({"type": "breakpoint", "original-location": "main", "func": "main"}),
            json!({"type": "breakpoint", "file": "tick.c", "line": "4"}),
            json!({"type": "catchpoint"}),
            json!({}),
        ] {
            assert!(!bkpt_is_watchpoint(&bkpt), "{bkpt}");
        }

        for (bkpt, expected) in [
            (json!({"what": "g"}), Some("g")),
            (json!({"what": "-location g"}), Some("g")),
            (
                json!({"what": "-location  phy_need_reset  "}),
                Some("phy_need_reset"),
            ),
            (json!({"what": "-l *ptr"}), Some("*ptr")),
            (json!({"what": "  -l  &x"}), Some("&x")),
            // 不是以空白分隔的前缀时保持原样。
            (json!({"what": "-locationx"}), Some("-locationx")),
            (json!({"wpt": {"expression": "counter"}}), Some("counter")),
            (json!({"wpt": {"exp": "-l g"}}), Some("g")),
            (json!({"original-location": "-l foo"}), Some("foo")),
            (json!({"what": "   "}), None),
            (json!({}), None),
        ] {
            assert_eq!(bkpt_watch_expression(&bkpt).as_deref(), expected, "{bkpt}");
        }

        // `watch -l` 的 original-location 以 `-l` 开头（原始值会像内部临时
        // 断点一样以 `-` 起始），但必须先按 watchpoint 分类，不能被过滤掉。
        let watch = json!({
            "number": "7",
            "type": "hw watchpoint",
            "what": "-location g",
            "original-location": "-l g"
        });
        assert!(matches!(
            classify_cli_breakpoint(&watch),
            TrackedKind::Watch { expression } if expression == "g"
        ));
        let internal = json!({"type": "breakpoint", "original-location": "-qualified main"});
        assert!(is_mi_internal_breakpoint(&internal));
    }

    #[test]
    fn arm_attach_mock_runs_cpuid_breakpoints_console_commands_and_memory() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[0xfe, 0xe7],
        );
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "arm");
        let args = json!({
            "type": "arm-none-eabi-gdb",
            "program": elf,
            "target": "127.0.0.1:3333",
            "gdbPath": gdb,
            "sourceFileMap": {"/ci/fw": "/work/fw"}
        });
        let mut session = Session::start(&args, true).unwrap();
        let startup = fs::read_to_string(&log).unwrap();
        assert!(startup.contains("ARG --interpreter=mi2"), "{startup}");
        assert!(startup.contains("-file-exec-and-symbols"), "{startup}");
        assert!(startup.contains("set substitute-path"), "{startup}");
        assert!(
            startup.contains("/ci/fw") && startup.contains("/work/fw"),
            "{startup}"
        );
        assert!(
            startup.contains("-target-select remote 127.0.0.1:3333"),
            "{startup}"
        );
        assert!(
            startup.contains("-data-read-memory-bytes 0xe000ed00 4"),
            "{startup}"
        );
        assert!(startup.contains("-target-download"), "{startup}");
        assert!(
            startup.contains("-interpreter-exec console \"set $sp = 0x20008000\""),
            "{startup}"
        );
        assert!(
            startup.contains("-interpreter-exec console \"set $pc = 0x20000009\""),
            "{startup}"
        );
        assert!(!startup.contains("monitor"), "{startup}");
        assert!(!startup.contains("-target-attach"), "{startup}");

        let bps = session
            .request(
                "setBreakpoints",
                &json!({
                    "source": {"path": "/ci/fw/tick.c"},
                    "breakpoints": [
                        {"line": 4, "condition": "counter == 0", "hitCondition": "2"},
                        {"line": 5, "logMessage": "hit"},
                        {"line": 6, "hitCondition": "0"}
                    ]
                }),
            )
            .unwrap();
        let bps = bps["breakpoints"].as_array().unwrap();
        assert_eq!(bps.len(), 3);
        assert_eq!(bps[0]["verified"], true);
        assert_eq!(bps[1]["verified"], false);
        assert!(
            bps[1]["message"]
                .as_str()
                .unwrap()
                .contains("logpoints unsupported")
        );
        assert_eq!(bps[2]["verified"], false);
        assert!(
            bps[2]["message"]
                .as_str()
                .unwrap()
                .contains("positive hit count")
        );
        // 源码断点的成功与 verified:false 报告都必须带 source.path，
        // 否则 Croft 前端 breakpoint_reports 会丢弃这些报告。
        for bp in bps {
            assert_eq!(bp["source"]["path"], "/ci/fw/tick.c", "{bp}");
        }
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains(
                "-break-insert -h -c \"counter == 0\" -i 1 --source \"/ci/fw/tick.c\" --line 4"
            ),
            "{log_text}"
        );

        session
            .request(
                "setBreakpoints",
                &json!({
                    "source": {"path": "/ci/fw/tick.c"},
                    "breakpoints": [{"line": 7}]
                }),
            )
            .unwrap();
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(log_text.contains("-break-delete 1"), "{log_text}");
        assert!(
            log_text.contains("-break-insert -h --source \"/ci/fw/tick.c\" --line 7"),
            "{log_text}"
        );

        let fb = session
            .request(
                "setFunctionBreakpoints",
                &json!({"breakpoints": [{"name": "tick", "condition": "counter == 1"}]}),
            )
            .unwrap();
        assert_eq!(fb["breakpoints"][0]["verified"], true);
        assert!(
            fb["breakpoints"][0].get("source").is_none(),
            "函数断点不应携带 source: {}",
            fb["breakpoints"][0]
        );
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("-break-insert -h -c \"counter == 1\" --function \"tick\""),
            "{log_text}"
        );

        session.request("configurationDone", &json!({})).unwrap();
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(!log_text.contains("-exec-run"), "{log_text}");

        // /gdb 不再限制白名单，直接输入的常见 GDB 指令也交给真实 GDB；
        // 结果由 GDB 的 console 输出事件呈现，evaluate 本身返回空结果。
        for command in [
            "/gdb info registers",
            "/gdb bt",
            "/gdb info breakpoints",
            "/gdb info threads",
            "/gdb show version",
            "/gdb info locals",
            "/gdb info args",
            "/gdb x/12i $pc",
            "/gdb info all",
            "/gdb monitor reset",
            "/gdb load",
            "/gdb x/4i $pc",
            "p/x a",
            "b main",
            "info threads",
            "x/4i $pc",
            "-exec p/x a",
        ] {
            let v = session
                .request(
                    "evaluate",
                    &json!({"expression": command, "context": "repl"}),
                )
                .unwrap();
            assert_eq!(v["result"], "", "{command}");
        }
        // shell/python/source/eval 等逃逸到本机执行器的命令仍被拒绝，
        // 且不会发给 GDB；调试类命令（含旧白名单拒绝的 monitor/load 等）才放行。
        for denied in [
            "/gdb shell true",
            "/gdb python print(1)",
            "/gdb py print(1)",
            "/gdb source /tmp/x.gdb",
            "/gdb so /tmp/x.gdb",
            "/gdb eval shell true",
            "/gdb ev shell true",
            "shell ls",
            "python print(1)",
            "source /tmp/x.gdb",
            "eval shell true",
            "!true",
        ] {
            let err = session
                .request(
                    "evaluate",
                    &json!({"expression": denied, "context": "repl"}),
                )
                .unwrap_err()
                .to_string();
            assert!(err.contains("not allowed"), "{denied}: {err}");
        }
        let log_text = fs::read_to_string(&log).unwrap();
        for expected in [
            "console \"info registers\"",
            "console \"info all\"",
            "console \"monitor reset\"",
            "console \"load\"",
            "console \"x/4i $pc\"",
            "console \"p/x a\"",
            "console \"b main\"",
            "console \"info threads\"",
        ] {
            assert!(log_text.contains(expected), "{expected}: {log_text}");
        }
        for forbidden in [
            "console \"shell true\"",
            "console \"python print(1)\"",
            "console \"py print(1)\"",
            "console \"source /tmp/x.gdb\"",
            "console \"so /tmp/x.gdb\"",
            "console \"eval shell true\"",
            "console \"ev shell true\"",
            "console \"shell ls\"",
            "console \"!true\"",
        ] {
            assert!(!log_text.contains(forbidden), "{forbidden}: {log_text}");
        }

        let mem = session
            .request(
                "readMemory",
                &json!({"memoryReference": "0x8000000", "count": 4}),
            )
            .unwrap();
        assert_eq!(mem["address"], "0x8000000");
        assert_eq!(mem["data"], "AQIDBA==");
        assert!(
            session
                .request(
                    "readMemory",
                    &json!({"memoryReference": "0x8000000", "count": 0}),
                )
                .is_err()
        );
        assert!(
            session
                .request(
                    "readMemory",
                    &json!({"memoryReference": "0x8000000", "count": 4097}),
                )
                .is_err()
        );

        let dis = session
            .request(
                "disassemble",
                &json!({"memoryReference": "0x8000000", "instructionCount": 2}),
            )
            .unwrap();
        let rows = dis["instructions"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["instruction"], "nop");
        assert_eq!(rows[0]["instructionBytes"], "00bf");
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(
            log_text.contains("-data-disassemble -s 0x8000000 -e 134217736 -- 2"),
            "{log_text}"
        );

        session.close().unwrap();
        let logs: Vec<String> = session
            .g
            .queue
            .iter()
            .filter_map(|Record(k, v)| {
                (k == "output" && v["category"] == "gdb")
                    .then(|| v["output"].as_str().map(str::to_owned))
                    .flatten()
            })
            .collect();
        assert!(logs.iter().any(|l| l == "[gdb] detach\n"), "{logs:?}");
        assert!(logs.iter().any(|l| l == "[gdb] quit\n"), "{logs:?}");
    }

    /// 控制台 watchpoint 全链路：通知去重、`-break-list` 对账（含 MI 数组
    /// 解包、`-location` 剥离、缺失补发与消失删除）、控制台 watch/delete
    /// 触发对账，以及 `croft/deleteBreakpoints` 在目标运行中删除并入队事件。
    #[test]
    fn console_watchpoints_sync_reconcile_and_delete_requests() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "arm");
        let args = json!({
            "type": "arm-none-eabi-gdb",
            "program": elf,
            "target": "127.0.0.1:3333",
            "gdbPath": gdb
        });
        let mut session = Session::start(&args, true).unwrap();
        session.request("configurationDone", &json!({})).unwrap();
        assert!(session.ready && !session.running);

        // 1. 异步通知：缺 `type` 用 `what` 兜底、剥离 `-location`；同一编号
        //    的重复通知只更新缓存，不重复发 created 事件。
        let mut w = Writer::capturing();
        let created = json!({"bkpt": {
            "number": "5",
            "type": "hw watchpoint",
            "what": "-location g",
            "original-location": "-l g"
        }});
        // 非 watchpoint 的 catchpoint 与 MI 内部临时断点不进入 BREAKPOINTS。
        for ignored in [
            json!({"bkpt": {"number": "50", "type": "catchpoint"}}),
            json!({"bkpt": {"number": "51", "type": "breakpoint", "original-location": "-qualified main"}}),
        ] {
            session
                .handle_breakpoint_notification(&mut w, "breakpoint-created", &ignored)
                .unwrap();
        }
        session
            .handle_breakpoint_notification(&mut w, "breakpoint-created", &created)
            .unwrap();
        session
            .handle_breakpoint_notification(&mut w, "breakpoint-modified", &created)
            .unwrap();
        let events: Vec<Value> = w
            .captured()
            .into_iter()
            .filter(|m| m["event"] == "croft/breakpoint")
            .map(|m| m["body"].clone())
            .collect();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0]["change"], "created");
        assert_eq!(events[0]["number"], 5);
        assert_eq!(events[0]["watchpoint"], true);
        assert_eq!(events[0]["expression"], "g");
        assert!(matches!(
            &session.bkpts[&5].kind,
            TrackedKind::Watch { expression } if expression == "g"
        ));

        let list = dir.path().join("watch-list.txt");
        let write_list = |rows: &[&str]| {
            let body = rows
                .iter()
                .map(|row| format!("bkpt={{{row}}}"))
                .collect::<Vec<_>>()
                .join(",");
            fs::write(
                &list,
                format!(
                    "@TOKEN@^done,BreakpointTable={{nr_rows=\"{}\",nr_cols=\"6\",hdr=[],body=[{body}]}}\n",
                    rows.len()
                ),
            )
            .unwrap();
        };
        let queued = |s: &Session| -> Vec<Value> {
            s.g.queue
                .iter()
                .filter(|Record(k, _)| k == "croft/breakpoint")
                .map(|Record(_, v)| v.clone())
                .collect()
        };
        let drained_events = |s: &mut Session| -> Vec<Value> {
            let mut w = Writer::capturing();
            s.events(&mut w).unwrap();
            w.captured()
                .into_iter()
                .filter(|m| m["event"] == "croft/breakpoint")
                .map(|m| m["body"].clone())
                .collect()
        };

        // 2. `-break-list` 对账补发缺失的 7/8（MI 把数组里的 bkpt 解包成对象
        //    本身；7 的 `what` 带 `-location` 前缀），已缓存的 5 不重复通知。
        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
            r#"number="8",type="watchpoint",disp="keep",enabled="y",addr="0x1008",what="counter""#,
        ]);
        session.bkpts.insert(
            6,
            TrackedBreakpoint {
                bkpt: json!({"number": "6", "type": "breakpoint", "line": "4"}),
                kind: TrackedKind::Source {
                    path: "/w/a.c".into(),
                    line: 4,
                },
            },
        );
        session.g.queue.clear();
        session.sync_watchpoints_from_break_list().unwrap();
        let added = queued(&session);
        assert_eq!(added.len(), 2, "{added:?}");
        assert!(
            session.bkpts.contains_key(&6),
            "对账不删除非 watchpoint 断点"
        );
        assert_eq!(
            (&added[0]["number"], &added[0]["change"]),
            (&json!(7), &json!("created"))
        );
        assert_eq!(added[0]["expression"], "phy_need_reset");
        assert_eq!(added[0]["watchpoint"], true);
        assert_eq!(
            (&added[1]["number"], &added[1]["change"]),
            (&json!(8), &json!("created"))
        );
        assert_eq!(added[1]["expression"], "counter");
        assert!(matches!(
            &session.bkpts[&7].kind,
            TrackedKind::Watch { expression } if expression == "phy_need_reset"
        ));
        assert!(matches!(
            &session.bkpts[&8].kind,
            TrackedKind::Watch { expression } if expression == "counter"
        ));
        let drained = drained_events(&mut session);
        assert_eq!(drained.len(), 2, "{drained:?}");
        assert_eq!(drained[0]["number"], 7);
        assert_eq!(drained[1]["number"], 8);

        // 3. GDB 侧删除 8（列表只留 5/7）：对账移除缓存并向 WATCH 发 deleted。
        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
        ]);
        session.g.queue.clear();
        session.sync_watchpoints_from_break_list().unwrap();
        let removed = queued(&session);
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert_eq!(removed[0]["number"], 8);
        assert_eq!(removed[0]["change"], "deleted");
        assert_eq!(removed[0]["watchpoint"], true);
        assert_eq!(removed[0]["stillPresent"], false);
        assert!(!session.bkpts.contains_key(&8));
        assert!(session.bkpts.contains_key(&5) && session.bkpts.contains_key(&7));
        let drained = drained_events(&mut session);
        assert_eq!(drained.len(), 1, "{drained:?}");
        assert_eq!(drained[0]["number"], 8);
        assert_eq!(drained[0]["change"], "deleted");

        // 4. 控制台 `watch -l counter` 触发对账：补发 9；控制台 `delete 9`
        //    再对账发 deleted。
        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
            r#"number="9",type="hw watchpoint",disp="keep",enabled="y",addr="0x100c",what="-location counter""#,
        ]);
        session.g.queue.clear();
        session
            .request(
                "evaluate",
                &json!({"expression": "watch -l counter", "context": "repl", "frameId": null}),
            )
            .unwrap();
        let added = queued(&session);
        assert_eq!(added.len(), 1, "{added:?}");
        assert_eq!(added[0]["number"], 9);
        assert_eq!(added[0]["change"], "created");
        assert_eq!(added[0]["expression"], "counter");
        assert!(matches!(
            &session.bkpts[&9].kind,
            TrackedKind::Watch { expression } if expression == "counter"
        ));
        let _ = drained_events(&mut session);

        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
        ]);
        session.g.queue.clear();
        session
            .request(
                "evaluate",
                &json!({"expression": "delete 9", "context": "repl", "frameId": null}),
            )
            .unwrap();
        let removed = queued(&session);
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert_eq!(removed[0]["number"], 9);
        assert_eq!(removed[0]["change"], "deleted");
        assert!(!session.bkpts.contains_key(&9));

        // 5. 前端 `croft/deleteBreakpoints` 在目标运行中也能逐个发
        //    `-break-delete`，并主动入队 deleted 事件由 events() 转发。
        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
            r#"number="31",type="watchpoint",disp="keep",enabled="y",addr="0x1010",what="a""#,
            r#"number="32",type="watchpoint",disp="keep",enabled="y",addr="0x1014",what="b""#,
        ]);
        session.g.queue.clear();
        session.sync_watchpoints_from_break_list().unwrap();
        assert!(session.bkpts.contains_key(&31) && session.bkpts.contains_key(&32));
        session.g.queue.clear();

        session.running = true;
        session
            .request("croft/deleteBreakpoints", &json!({"numbers": [31, 32]}))
            .unwrap();
        session.running = false;
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(log_text.contains("-break-delete 31"), "{log_text}");
        assert!(log_text.contains("-break-delete 32"), "{log_text}");
        assert!(!session.bkpts.contains_key(&31) && !session.bkpts.contains_key(&32));
        let deleted = queued(&session);
        assert_eq!(deleted.len(), 2, "{deleted:?}");
        assert_eq!(deleted[0]["number"], 31);
        assert_eq!(deleted[0]["change"], "deleted");
        assert_eq!(deleted[0]["watchpoint"], true);
        assert_eq!(deleted[0]["expression"], "a");
        assert_eq!(deleted[1]["number"], 32);
        assert_eq!(deleted[1]["expression"], "b");
        let drained = drained_events(&mut session);
        assert_eq!(drained.len(), 2, "{drained:?}");
        assert_eq!(drained[0]["number"], 31);
        assert_eq!(drained[1]["number"], 32);

        // 6. 单个编号已在 GDB 侧删除（`-break-delete` 返回 error）不阻断其余编号。
        write_list(&[
            r#"number="5",type="hw watchpoint",disp="keep",enabled="y",addr="0x1000",what="g""#,
            r#"number="7",type="hw watchpoint",disp="keep",enabled="y",addr="0x1004",what="-location phy_need_reset""#,
            r#"number="33",type="watchpoint",disp="keep",enabled="y",addr="0x1018",what="c""#,
        ]);
        session.g.queue.clear();
        session.sync_watchpoints_from_break_list().unwrap();
        assert!(session.bkpts.contains_key(&33));
        session.g.queue.clear();
        session
            .request("croft/deleteBreakpoints", &json!({"numbers": [999, 33]}))
            .unwrap();
        assert!(!session.bkpts.contains_key(&33));
        let log_text = fs::read_to_string(&log).unwrap();
        assert!(log_text.contains("-break-delete 999"), "{log_text}");
        assert!(log_text.contains("-break-delete 33"), "{log_text}");
        let deleted = queued(&session);
        assert_eq!(deleted.len(), 1, "{deleted:?}");
        assert_eq!(deleted[0]["number"], 33);
    }

    #[test]
    fn arm_attach_rejects_non_cortex_m3_cpuid() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let (gdb, _log) = mock_gdb(dir.path(), "00000000", "arm");
        let err = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": elf,
                "target": "127.0.0.1:3333",
                "gdbPath": gdb
            }),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("target is not Cortex-M3"), "{err}");
    }

    #[test]
    fn native_remote_attach_checks_x86_64_arch_and_reports_bad_target() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_elf(dir.path(), "app.elf", 2, 1, 62);
        let (gdb_ok, log) = mock_gdb(dir.path(), "30c20041", "i386:x86-64");
        let mut session = Session::start(
            &json!({
                "type": "gdb",
                "program": elf,
                "target": "127.0.0.1:2345",
                "gdbPath": gdb_ok
            }),
            true,
        )
        .unwrap();
        let text = fs::read_to_string(&log).unwrap();
        assert!(
            text.contains("-target-select remote 127.0.0.1:2345"),
            "{text}"
        );
        assert!(
            !text.contains("0xe000ed00"),
            "native attach 不应读 Cortex-M3 CPUID"
        );
        session.close().unwrap();

        let (gdb_bad, _log) = mock_gdb(dir.path(), "30c20041", "arm");
        let err = Session::start(
            &json!({
                "type": "gdb",
                "program": elf,
                "target": "127.0.0.1:2345",
                "gdbPath": gdb_bad
            }),
            true,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(err.contains("target architecture arm"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn native_launch_mock_forwards_args_env_and_stop_on_entry() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_elf(dir.path(), "app.elf", 2, 1, 62);
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "i386:x86-64");
        let args = json!({
            "type": "x86_64-gdb",
            "program": elf,
            "gdbPath": gdb,
            "args": ["two words", "it's"],
            "env": {"CROFT_GDB_TEST_ENV": "1"},
            "stopOnEntry": true
        });
        let mut session = Session::start(&args, false).unwrap();
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("-inferior-tty-set"), "{text}");
        assert!(
            text.contains("-gdb-set environment CROFT_GDB_TEST_ENV=1"),
            "{text}"
        );
        assert!(
            text.contains("-exec-arguments 'two words' 'it'\\''s'"),
            "{text}"
        );
        assert!(!text.contains("-exec-run"), "{text}");

        session.request("configurationDone", &json!({})).unwrap();
        assert!(session.running);
        assert!(session.ready);
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("-exec-run --start"), "{text}");
        // 发往 GDB 的真实 env/args 不变，但 OUTPUT 命令日志必须打码。
        let logs: Vec<String> = session
            .g
            .queue
            .iter()
            .filter_map(|Record(k, v)| {
                (k == "output" && v["category"] == "gdb")
                    .then(|| v["output"].as_str().map(str::to_owned))
                    .flatten()
            })
            .collect();
        assert!(
            logs.iter()
                .any(|l| l == "[gdb] set environment CROFT_GDB_TEST_ENV=***\n"),
            "{logs:?}"
        );
        assert!(logs.iter().any(|l| l == "[gdb] set args ***\n"), "{logs:?}");
        assert!(
            !logs
                .iter()
                .any(|l| l.contains("two words") || l.contains("CROFT_GDB_TEST_ENV=1")),
            "{logs:?}"
        );
        // 这里不调用 close()：launch 正在运行时 close() 会等 3 秒确认停住；
        // 直接 drop 由 Mi::drop 发 -gdb-exit 结束模拟 GDB，并让出脚本文件。
        drop(session);

        // stopOnEntry 为 false 时发送不带 --start 的 -exec-run。
        let (gdb2, log2) = mock_gdb(dir.path(), "30c20041", "i386:x86-64");
        let args2 = json!({
            "type": "gdb",
            "program": elf,
            "gdbPath": gdb2,
            "stopOnEntry": false
        });
        let mut session2 = Session::start(&args2, false).unwrap();
        session2.request("configurationDone", &json!({})).unwrap();
        let text2 = fs::read_to_string(&log2).unwrap();
        assert!(
            text2.lines().any(|line| line.ends_with("-exec-run")),
            "{text2}"
        );
        assert!(!text2.contains("-exec-run --start"), "{text2}");
    }

    #[test]
    fn arm_attach_loads_elf_sets_sp_and_pc_and_stops_at_entry() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[0xfe, 0xe7],
        );
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "arm");
        // 不传 stopOnEntry/stopAtEntry：ARM 加载后默认停在入口。
        let mut session = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": elf,
                "target": "127.0.0.1:3333",
                "gdbPath": gdb
            }),
            true,
        )
        .unwrap();
        assert!(session.entry);
        assert!(!session.resume_on_config_done);
        let text = fs::read_to_string(&log).unwrap();
        let remote = text.find("-target-select remote 127.0.0.1:3333").unwrap();
        let download = text.find("-target-download").unwrap();
        let sp = text
            .find("-interpreter-exec console \"set $sp = 0x20008000\"")
            .unwrap();
        let pc = text
            .find("-interpreter-exec console \"set $pc = 0x20000009\"")
            .unwrap();
        assert!(remote < download && download < sp && sp < pc, "{text}");
        assert!(
            session.g.queue.iter().any(|Record(k, v)| k == "output"
                && v["output"].as_str().is_some_and(
                    |s| s.contains("[load] ELF loaded, PC = 0x20000009, SP = 0x20008000")
                )),
            "{:?}",
            session.g.queue
        );
        let gdb_logs: Vec<&str> = session
            .g
            .queue
            .iter()
            .filter_map(|Record(k, v)| {
                (k == "output" && v["category"] == "gdb")
                    .then(|| v["output"].as_str())
                    .flatten()
            })
            .collect();
        for expected in [
            "[gdb] target remote 127.0.0.1:3333\n",
            "[gdb] load\n",
            "[gdb] set $sp = 0x20008000\n",
            "[gdb] set $pc = 0x20000009\n",
            "[gdb] set print elements 100\n",
            "[gdb] -data-read-memory-bytes 0xe000ed00 4\n",
        ] {
            assert!(gdb_logs.contains(&expected), "{expected}: {gdb_logs:?}");
        }
        session.request("configurationDone", &json!({})).unwrap();
        assert!(session.initial);
        assert!(!session.running);
        let text = fs::read_to_string(&log).unwrap();
        assert!(!text.contains("-exec-continue"), "{text}");
        assert!(!text.contains("-exec-run"), "{text}");
        drop(session);
    }

    #[test]
    fn arm_attach_stop_at_entry_false_continues_on_configuration_done() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "arm");
        let mut session = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": elf,
                "target": "127.0.0.1:3333",
                "gdbPath": gdb,
                "stopAtEntry": false
            }),
            true,
        )
        .unwrap();
        assert!(!session.entry);
        assert!(session.resume_on_config_done);
        session.request("configurationDone", &json!({})).unwrap();
        assert!(session.running);
        assert!(!session.initial);
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("-exec-continue --thread 1"), "{text}");
        drop(session);
    }

    #[test]
    fn arm_attach_load_on_attach_false_keeps_read_only_attach() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let (gdb, log) = mock_gdb(dir.path(), "30c20041", "arm");
        let mut session = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": elf,
                "target": "127.0.0.1:3333",
                "gdbPath": gdb,
                "loadOnAttach": false,
                "stopAtEntry": false
            }),
            true,
        )
        .unwrap();
        let text = fs::read_to_string(&log).unwrap();
        assert!(!text.contains("-target-download"), "{text}");
        assert!(!text.contains("set $sp"), "{text}");
        assert!(!text.contains("set $pc"), "{text}");
        assert!(!session.resume_on_config_done);
        session.request("configurationDone", &json!({})).unwrap();
        assert!(session.initial);
        assert!(!session.running);
        assert!(!fs::read_to_string(&log).unwrap().contains("-exec-continue"));
        drop(session);
    }

    #[test]
    fn arm_attach_load_failure_and_elf_validation() {
        let _guard = MOCK_LOCK.lock().unwrap();
        let dir = TempDir::new();
        let elf = write_arm_fw(
            dir.path(),
            "fw.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_0009,
            &[],
        );
        let (gdb, _log) = mock_gdb_with(dir.path(), "30c20041", "arm", true);
        let err = Session::start(
            &json!({
                "type": "arm-none-eabi-gdb",
                "program": elf,
                "target": "127.0.0.1:3333",
                "gdbPath": gdb
            }),
            true,
        )
        .err()
        .unwrap();
        let err = format!("{err:#}");
        assert!(err.contains("GDB failed to load ELF into target"), "{err}");
        assert!(err.contains("simulated load failure"), "{err}");

        // 向量表 reset 与入口不匹配或 SP 未对齐时跳过 SP；入口为 0 或
        // 缺少 program headers 时报错。
        let mismatch = write_arm_fw(
            dir.path(),
            "mismatch.elf",
            0x2000_0009,
            0x2000_8000,
            0x2000_000b,
            &[],
        );
        let info = arm_load_info(&mismatch).unwrap();
        assert_eq!(info.entry, 0x2000_0009);
        assert_eq!(info.initial_sp, None);
        let no_entry = write_arm_fw(dir.path(), "noentry.elf", 0, 0x2000_8000, 0, &[]);
        assert!(
            arm_load_info(&no_entry)
                .unwrap_err()
                .to_string()
                .contains("no entry point")
        );
        let bare = write_elf(dir.path(), "bare.elf", 1, 1, 40);
        assert!(
            arm_load_info(&bare)
                .unwrap_err()
                .to_string()
                .contains("invalid ARM ELF program headers")
        );
        let unaligned = write_arm_fw(
            dir.path(),
            "unaligned.elf",
            0x2000_0009,
            0x2000_8001,
            0x2000_0009,
            &[],
        );
        assert_eq!(arm_load_info(&unaligned).unwrap().initial_sp, None);
    }

    #[test]
    fn drain_channel_flushes_on_disconnect_and_times_out_when_sender_open() {
        // 读取线程退出（sender drop）后立即排空队列，不等待 grace。
        let (tx, data) = sync_channel(8);
        tx.send("first".into()).unwrap();
        tx.send("second".into()).unwrap();
        drop(tx);
        let mut got = Vec::new();
        drain_channel(&data, Duration::from_secs(5), |text| {
            got.push(text.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(got, ["first", "second"]);

        // GDB 仍持有 slave 导致读取线程未退出时，超时兜底仍应转发已有
        // 数据后返回，不会永久阻塞退出流程。
        let (tx, data) = sync_channel(8);
        tx.send("queued".into()).unwrap();
        let mut got = Vec::new();
        let start = std::time::Instant::now();
        drain_channel(&data, Duration::from_millis(60), |text| {
            got.push(text.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(got, ["queued"]);
        assert!(start.elapsed() >= Duration::from_millis(50));
        // 函数返回时 sender 仍存活，确保走的是 Timeout 分支而非 Disconnected。
        drop(tx);

        // emit 返回错误时立即向外传播。
        let (tx, data) = sync_channel(8);
        tx.send("boom".into()).unwrap();
        drop(tx);
        let err =
            drain_channel(&data, Duration::from_secs(5), |_| bail!("write failed")).unwrap_err();
        assert!(err.to_string().contains("write failed"));
    }

    #[test]
    fn usb_not_forwarded_to_gnu_gdb() {
        for ty in ["arm-none-eabi-gdb", "gdb", "x86_64-gdb"] {
            for field in ["jlink", "jlinkIndex", "jlinkSerial", "jlinkPort", "swdSpeedKhz", "swdAp"] {
                let mut cfg = serde_json::json!({"type": ty, "target": "localhost:3333"});
                cfg[field] = serde_json::json!(0);
                let err = Session::start(&cfg, true).err().unwrap();
                assert!(
                    err.to_string().contains("type=cortex-m3"),
                    "expected cortex-m3 hint for {ty}/{field}, got {err}"
                );
            }
        }
    }
}
