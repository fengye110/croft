//! Single-target, all-stop Cortex-M3 debug adapter.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    sync::mpsc::{RecvTimeoutError, sync_channel},
    time::Duration,
};
pub mod arm;
pub mod flash_target;
mod image;
pub mod jlink;
mod link;
mod locals;
mod rsp;
mod session;
pub mod target;
use session::Session;

pub use arm::RamStubOverlap;
pub use flash_target::{FlashTarget, RamStubExecResult};
pub use jlink::enumerate_jlink_probes;
pub use target::{
    AccessClass, DEFAULT_SWD_SPEED_KHZ, JlinkAccessStatus, JlinkProbeInfo, JlinkSelector,
    JlinkSnapshot, LinkHealth, MAX_SWD_SPEED_KHZ, MIN_SWD_SPEED_KHZ, TargetError, TargetErrorCode,
    TargetPeer, TargetSpec,
};

/// 当前进程是否允许写入 Cortex-M3 目标内存与外设寄存器。
/// 与调试会话共享 `CROFT_M3_ALLOW_WRITES=0` 禁写开关。
pub fn writes_enabled() -> bool {
    session::writes_enabled()
}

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
struct Writer(u64);
impl Writer {
    fn send(&mut self, mut msg: Value) -> Result<()> {
        self.0 += 1;
        msg["seq"] = json!(self.0);
        let data = serde_json::to_vec(&msg)?;
        let mut w = io::stdout().lock();
        write!(w, "Content-Length: {}\r\n\r\n", data.len())?;
        w.write_all(&data)?;
        w.flush()?;
        Ok(())
    }
    fn event(&mut self, name: &str, body: Value) -> Result<()> {
        self.send(json!({"type":"event","event":name,"body":body}))
    }
    fn stop(&mut self, why: &str) -> Result<()> {
        self.event(
            "stopped",
            json!({"threadId":1,"allThreadsStopped":true,"reason":why}),
        )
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
pub fn serve_stdio() -> Result<()> {
    let (tx, rx) = sync_channel(64);
    std::thread::spawn(move || {
        let mut r = io::stdin().lock();
        while let Ok(v) = read_dap(&mut r) {
            if tx.send(v).is_err() {
                break;
            }
        }
    });
    let mut output = Writer(0);
    let mut session: Option<Session> = None;
    let mut pending = None;
    let mut init = false;
    loop {
        if let Some(s) = session.as_mut() {
            let result = s.poll();
            for (name, body) in std::mem::take(&mut s.events) {
                output.event(name, body)?;
            }
            match result {
                Ok(Some(reason)) if !s.hit_ids.is_empty()=>output.event("stopped",json!({"threadId":1,"reason":reason,"allThreadsStopped":true,"hitBreakpointIds":s.hit_ids}))?,
                Ok(Some(reason)) => output.stop(reason)?,
                Ok(None) if !s.c.lost => (),
                other => {
                    output.event("output",json!({"category":"stderr","output":format!("RSP connection lost {other:?}. Breakpoints may remain.\n")}))?;
                    output.event("terminated", json!({}))?;
                    break;
                }
            }
        }
        let wait = if session.as_ref().is_some_and(|s| s.running) {
            1
        } else {
            200
        };
        let q = match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(q) => q,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(_) => {
                if let Some(s) = session.as_mut() {
                    s.close()?
                }
                break;
            }
        };
        let cmd = q["command"].as_str().unwrap_or("");
        let a = &q["arguments"];
        match cmd {
            "initialize" if !init => {
                init = true;
                output.reply(&q,Ok(json!({"supportsConditionalBreakpoints":true,"supportsHitConditionalBreakpoints":true,"supportsLogPoints":true,"supportsExceptionInfoRequest":true,"supportsConfigurationDoneRequest":true,"supportsReadMemoryRequest":true,"supportsDisassembleRequest":true,"supportsInstructionBreakpoints":true,"supportsFunctionBreakpoints":true,"supportsDataBreakpoints":true,"supportsSteppingGranularity":true,"supportsWriteMemoryRequest":session::writes_enabled(),"supportsSetVariable":session::writes_enabled()})))?
            }
            "attach" if init && session.is_none() => {
                let mut logs = Vec::new();
                let result = Session::attach(a, &mut logs);
                // 连接、ELF 信息、加载与设置 PC/SP 等关键操作同时写入
                // Debug Console（DAP output 事件）和 stderr（Debug Adapter 通道）。
                for line in logs {
                    eprintln!("{line}");
                    output.event(
                        "output",
                        json!({"category":"console","output":format!("{line}\n")}),
                    )?;
                }
                match result {
                    Ok(s) => {
                        session = Some(s);
                        pending = Some(q);
                        output.event("initialized", json!({}))?
                    }
                    Err(e) => output.reply(&q, Err(e))?,
                }
            }
            "configurationDone" if pending.is_some() => {
                let started = session
                    .as_mut()
                    .context("attach first")
                    .and_then(Session::start_after_configuration_done);
                output.reply(&q, Ok(json!({})))?;
                match started {
                    Ok(true) => {
                        output.reply(&pending.take().unwrap(), Ok(json!({})))?;
                        output.event(
                            "continued",
                            json!({"threadId":1,"allThreadsContinued":true}),
                        )?;
                    }
                    Ok(false) => {
                        output.reply(&pending.take().unwrap(), Ok(json!({})))?;
                        output.stop("entry")?;
                    }
                    Err(e) => output.reply(&pending.take().unwrap(), Err(e))?,
                }
            }
            "disconnect" => {
                if let Some(p) = pending.take() {
                    output.reply(&p, Err(anyhow::anyhow!("cancelled")))?
                }
                let result = session
                    .as_mut()
                    .map(Session::close)
                    .transpose()
                    .map(|_| json!({}));
                output.reply(&q, result)?;
                output.event("terminated", json!({}))?;
                break;
            }
            _ => {
                let result = if pending.is_some() && !cmd.starts_with("set") {
                    Err(anyhow::anyhow!("configuring"))
                } else {
                    session
                        .as_mut()
                        .context("attach first")
                        .and_then(|s| s.handle(cmd, a))
                };
                let cont =
                    result.is_ok() && matches!(cmd, "continue" | "stepIn" | "next" | "stepOut");
                output.reply(&q, result)?;
                if cont {
                    output.event(
                        "continued",
                        json!({"threadId":1,"allThreadsContinued":true}),
                    )?
                }
            }
        }
    }
    Ok(())
}
#[test]
fn dap() {
    let mut b = &b"Content-Length: 2\r\n\r\n{}"[..];
    assert_eq!(read_dap(&mut b).unwrap(), json!({}));
    assert!(read_dap(&mut b).is_err())
}
