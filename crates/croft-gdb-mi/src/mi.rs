//! GDB/MI records. Lists such as stack=[frame={...},frame={...}] preserve order.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, sync_channel},
    time::{Duration, Instant},
};

pub fn quote(s: &str) -> Result<String> {
    ensure!(
        !s.chars().any(char::is_control),
        "control character in MI input"
    );
    Ok(serde_json::to_string(s)?)
}

/// 展示给用户的已发送命令文本：把常用 MI 操作还原成等价的 GDB CLI 形式，
/// 内部查询与 MI 专有断点命令保留原样；`-interpreter-exec ... console`
/// 直接展示其内的 CLI 命令，便于在 OUTPUT 中阅读与搜索。
/// 环境变量值（`set environment KEY=VALUE`）与启动参数（`set args`）打码，
/// 避免 launch.json 中的 token/密码明文出现在 OUTPUT。
pub fn display_command(command: &str) -> String {
    if let Some(rest) = command.strip_prefix("-interpreter-exec ") {
        let payload = rest.strip_prefix("console ").or_else(|| {
            rest.find(" console ")
                .map(|i| &rest[i + " console ".len()..])
        });
        if let Some(payload) = payload
            && let Ok(text) = serde_json::from_str::<String>(payload.trim())
        {
            return redact_gdb_command(&text);
        }
    }
    let (head, tail) = command.split_once(' ').unwrap_or((command, ""));
    let mapped = match head {
        "-target-select" => Some(format!("target {tail}")),
        "-target-download" => Some(String::from("load")),
        "-target-attach" => Some(format!("attach {tail}")),
        "-target-detach" => Some(String::from("detach")),
        "-file-exec-and-symbols" => Some(format!("file {tail}")),
        "-exec-arguments" => Some(String::from("set args ***")),
        "-exec-run" if tail.starts_with("--start") => Some(String::from("start")),
        "-exec-run" => Some(format!("run {tail}").trim_end().to_owned()),
        "-exec-continue" => Some(String::from("continue")),
        "-exec-interrupt" => Some(String::from("interrupt")),
        "-exec-step-instruction" => Some(String::from("stepi")),
        "-exec-next-instruction" => Some(String::from("nexti")),
        "-exec-step" => Some(String::from("step")),
        "-exec-next" => Some(String::from("next")),
        "-exec-finish" => Some(String::from("finish")),
        "-gdb-set" => Some(format!("set {tail}").trim_end().to_owned()),
        "-gdb-exit" => Some(String::from("quit")),
        _ => None,
    };
    redact_gdb_command(&mapped.unwrap_or_else(|| command.to_string()))
}

/// 对展示出来的 GDB CLI 命令脱敏：环境变量只留 `KEY=***`，启动参数统一
/// 显示为 `set args ***`。
fn redact_gdb_command(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("set environment ") {
        let shown = rest
            .split_once('=')
            .map_or_else(|| rest.to_string(), |(key, _)| format!("{key}=***"));
        return format!("set environment {shown}");
    }
    if text == "set args" || text.starts_with("set args ") {
        return String::from("set args ***");
    }
    text.to_string()
}
struct Parser<'a>(&'a [u8]);
impl Parser<'_> {
    fn pop(&mut self) -> Result<u8> {
        let (&b, tail) = self.0.split_first().context("truncated MI")?;
        self.0 = tail;
        Ok(b)
    }
    fn eat(&mut self, b: u8) -> bool {
        if self.0.first() == Some(&b) {
            self.0 = &self.0[1..];
            true
        } else {
            false
        }
    }
    fn word(&mut self) -> Result<String> {
        let n = self
            .0
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-' || **c == b'_')
            .count();
        ensure!(n > 0, "missing MI identifier");
        let s = std::str::from_utf8(&self.0[..n])?.to_owned();
        self.0 = &self.0[n..];
        Ok(s)
    }
    fn string(&mut self) -> Result<String> {
        ensure!(self.eat(b'"'), "expected MI string");
        let mut out = vec![];
        loop {
            match self.pop()? {
                b'"' => break,
                b'\\' => {
                    let c = self.pop()?;
                    out.push(match c {
                        b'n' => 10,
                        b'r' => 13,
                        b't' => 9,
                        b'b' => 8,
                        b'f' => 12,
                        b'a' => 7,
                        b'v' => 11,
                        b'0'..=b'7' => {
                            let mut v = c - b'0';
                            for _ in 0..2 {
                                if !matches!(self.0.first(), Some(b'0'..=b'7')) {
                                    break;
                                }
                                v = (v << 3) | (self.pop()? - b'0')
                            }
                            v
                        }
                        _ => c,
                    })
                }
                c => out.push(c),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
    fn fields(&mut self, d: u8) -> Result<Value> {
        let mut map = Map::new();
        while !self.0.is_empty() && self.0[0] != b'}' {
            let k = self.word()?;
            ensure!(self.eat(b'='), "expected =");
            map.insert(k, self.val(d)?);
            if !self.eat(b',') {
                break;
            }
        }
        Ok(Value::Object(map))
    }
    fn val(&mut self, d: u8) -> Result<Value> {
        ensure!(d < 64, "MI nesting limit");
        if self.eat(b'{') {
            let v = self.fields(d + 1)?;
            ensure!(self.eat(b'}'), "expected }}");
            Ok(v)
        } else if self.eat(b'[') {
            let mut a = vec![];
            while !self.eat(b']') {
                if self.0.first().is_some_and(u8::is_ascii_alphabetic) {
                    self.word()?;
                    ensure!(self.eat(b'='), "expected =");
                }
                a.push(self.val(d + 1)?);
                if !self.eat(b',') {
                    ensure!(self.eat(b']'), "expected ]");
                    break;
                }
            }
            Ok(Value::Array(a))
        } else {
            Ok(json!(self.string()?))
        }
    }
}
#[derive(Debug)]
pub struct Record(pub String, pub Value);
fn parse(s: &str) -> Result<Record> {
    let mut p = Parser(s.as_bytes());
    let k = p.word()?;
    let v = if p.eat(b',') { p.fields(0)? } else { json!({}) };
    ensure!(p.0.is_empty(), "invalid MI record");
    Ok(Record(k, v))
}
pub struct Mi {
    child: Child,
    rx: Receiver<String>,
    token: u64,
    pub queue: VecDeque<Record>,
    pub lost: bool,
}
impl Mi {
    pub fn new(path: &str) -> Result<Self> {
        let mut child = Command::new(path)
            .args([
                "-nx",
                "-q",
                "--interpreter=mi2",
                "-iex",
                "set auto-load off",
            ])
            .env("LC_ALL", "C")
            .env("SHELL", "/bin/sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("Cannot start {path}, check gdbPath"))?;
        let mut r = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = sync_channel(256);
        std::thread::spawn(move || {
            loop {
                let mut buf = vec![];
                if !matches!(
                    r.by_ref().take(8 << 20).read_until(b'\n', &mut buf),
                    Ok(1..)
                ) || buf.last() != Some(&10)
                {
                    break;
                }
                if tx
                    .send(String::from_utf8_lossy(&buf).trim_end().to_owned())
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            rx,
            token: 0,
            queue: VecDeque::new(),
            lost: false,
        })
    }
    fn enqueue(&mut self, s: &str) -> Result<()> {
        if let Some(r) = s.strip_prefix('*') {
            self.queue.push_back(parse(r)?)
        } else if let Some(r) = s.strip_prefix('=') {
            // 异步通知（如 `=breakpoint-created` / `=breakpoint-deleted`）：
            // 保留给 events() 处理，GDB 控制台添加/删除断点与 watchpoint 时
            // 前端依赖这些记录同步 BREAKPOINTS / WATCH。
            self.queue.push_back(parse(r)?)
        } else if s.starts_with(['~', '@', '&']) {
            let text = Parser(&s.as_bytes()[1..]).string()?;
            self.queue.push_back(Record(
                "output".into(),
                json!({"category":if s.starts_with('@'){"stdout"}else{"console"},"output":text}),
            ))
        }
        ensure!(self.queue.len() < 8192, "MI event backlog");
        Ok(())
    }
    pub fn poll(&mut self) -> Result<Option<Record>> {
        if let Some(v) = self.queue.pop_front() {
            return Ok(Some(v));
        }
        match self.rx.try_recv() {
            Ok(s) => {
                self.enqueue(&s)?;
                Ok(self.queue.pop_front())
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(_) => bail!("GDB closed output"),
        }
    }
    pub fn cmd(&mut self, command: &str) -> Result<Value> {
        self.cmd_timeout(command, Duration::from_secs(15))
    }
    pub fn cmd_timeout(&mut self, command: &str, timeout: Duration) -> Result<Value> {
        Ok(self.cmd_record_timeout(command, timeout)?.1)
    }
    /// 发送 MI 命令并返回结果记录的类型（`done` / `running` / ...）与内容。
    /// 调用方据此判断 CLI 控制台命令是否让目标恢复运行。
    pub fn cmd_record_timeout(&mut self, command: &str, timeout: Duration) -> Result<(String, Value)> {
        ensure!(!self.lost, "GDB session lost");
        ensure!(!command.contains(['\r', '\n', '\0']), "invalid MI command");
        self.lost = true;
        self.token += 1;
        let prefix = format!("{}^", self.token);
        // 所有发往 GDB 的命令先记成 output 事件（category "gdb"），由前端显示
        // 在 OUTPUT 的调试通道中；置于发送前，保证顺序在命令自己的输出之前。
        self.queue.push_back(Record(
            "output".into(),
            json!({
                "category": "gdb",
                "output": format!("[gdb] {}\n", display_command(command)),
            }),
        ));
        ensure!(self.queue.len() < 8192, "MI event backlog");
        let w = self.child.stdin.as_mut().unwrap();
        writeln!(w, "{}{command}", self.token)?;
        w.flush()?;
        let end = Instant::now() + timeout;
        loop {
            let line = self
                .rx
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .context("GDB timeout or process exited")?;
            if let Some(s) = line.strip_prefix(&prefix) {
                let Record(k, v) = parse(s)?;
                self.lost = false;
                if k == "error" {
                    bail!("{}", v["msg"].as_str().unwrap_or("GDB error"))
                }
                ensure!(
                    matches!(k.as_str(), "running" | "done" | "connected" | "exit"),
                    "unexpected MI result {k}"
                );
                return Ok((k, v));
            }
            self.enqueue(&line)?
        }
    }
}
impl Drop for Mi {
    fn drop(&mut self) {
        if !self.lost
            && let Some(w) = self.child.stdin.as_mut()
        {
            let _ = w.write_all(b"-gdb-exit\n");
        }
        for _ in 0..30 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10))
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
#[test]
fn nested() {
    let Record(_, v) =
        parse(r#"done,stack=[frame={level="0",func="a\042"},frame={level="1",func="b"}]"#).unwrap();
    assert_eq!(v["stack"][0]["func"], "a\"");
    assert_eq!(v["stack"][1]["level"], "1");
    assert!(parse("done,a=[").is_err());
    assert!(quote("x\n-exec-run").is_err());
}

#[test]
fn display_command_maps_mi_commands_for_output() {
    assert_eq!(
        display_command("-target-select remote 127.0.0.1:3333"),
        "target remote 127.0.0.1:3333"
    );
    assert_eq!(display_command("-target-download"), "load");
    assert_eq!(
        display_command("-interpreter-exec console \"set $pc = 0x20000009\""),
        "set $pc = 0x20000009"
    );
    assert_eq!(
        display_command("-interpreter-exec --thread 1 --frame 0 console \"p/x a\""),
        "p/x a"
    );
    assert_eq!(
        display_command("-break-insert --source \"main.c\" --line 8"),
        "-break-insert --source \"main.c\" --line 8"
    );
    assert_eq!(display_command("-break-delete 1"), "-break-delete 1");
    assert_eq!(display_command("-exec-continue --thread 1"), "continue");
    assert_eq!(
        display_command("-stack-list-frames --thread 1 0 127"),
        "-stack-list-frames --thread 1 0 127"
    );
    assert_eq!(
        display_command("-gdb-set pagination off"),
        "set pagination off"
    );
    assert_eq!(
        display_command("-file-exec-and-symbols \"/tmp/a.elf\""),
        "file \"/tmp/a.elf\""
    );
    assert_eq!(
        display_command("-gdb-set environment API_TOKEN=secret"),
        "set environment API_TOKEN=***"
    );
    assert_eq!(
        display_command("-exec-arguments --password secret"),
        "set args ***"
    );
    assert_eq!(
        display_command("-interpreter-exec console \"set environment X=secret\""),
        "set environment X=***"
    );
    assert_eq!(
        display_command("-interpreter-exec console \"set args --token secret\""),
        "set args ***"
    );
}
