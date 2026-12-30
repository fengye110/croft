//! Single-target, all-stop Cortex-M3 debug adapter.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};
mod image;
mod locals;
mod rsp;
mod session;
use session::Session;

/// 当前进程是否允许写入 Cortex-M3 目标内存与外设寄存器。
/// 与调试会话共享 `CROFT_M3_ALLOW_WRITES=0` 禁写开关。
pub fn writes_enabled() -> bool {
    session::writes_enabled()
}

/// 面向 SSI Flash 烧录的最小 RSP 目标访问接口。
///
/// 复用现有 `rsp::Client` 的连接、协商、停机检查、CPUID 校验与内存读写能力，
/// 不加载调试 ELF，也不修改 PC/SP 或发送运行/单步命令。
pub struct FlashTarget {
    client: rsp::Client,
    cpuid: u32,
}

impl FlashTarget {
    /// 默认连接超时（毫秒）。
    pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 5_000;
    /// 默认单次 RSP 请求超时（毫秒）。
    pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 2_000;

    /// 连接已运行的 GDB Server，完成 RSP 协商、停机确认与 Cortex-M3 CPUID 校验。
    pub fn connect(addr: &str) -> Result<Self> {
        Self::connect_with_timeouts(
            addr,
            Self::DEFAULT_CONNECT_TIMEOUT_MS,
            Self::DEFAULT_REQUEST_TIMEOUT_MS,
        )
    }

    /// 使用自定义连接与单次请求超时连接 GDB Server。
    pub fn connect_with_timeouts(
        addr: &str,
        connect_timeout_ms: u64,
        request_timeout_ms: u64,
    ) -> Result<Self> {
        let mut client = rsp::Client::connect(addr, connect_timeout_ms, request_timeout_ms)
            .with_context(|| format!("connect GDB server {addr}"))?;
        // 烧录路径不读写 CPU 核心寄存器，仅验证停机状态与 Cortex-M3 CPUID；
        // 传入 `m3-lab-v1` 作为无 target.xml 时的寄存器表兜底。
        client
            .init(Some("m3-lab-v1"))
            .context("initialize Cortex-M3 RSP target")?;
        let cpuid = client.read32(0xe000_ed00).context("read Cortex-M3 CPUID")?;
        Ok(Self { client, cpuid })
    }

    /// 实际连上的 GDB Server 对端地址。
    pub fn peer(&self) -> std::net::SocketAddr {
        self.client.peer()
    }

    /// 目标芯片 Cortex-M3 CPUID（`0xE000ED00`）。
    pub fn cpuid(&self) -> u32 {
        self.cpuid
    }

    /// 协商后的 RSP `PacketSize` 上限（字节）。
    pub fn packet_size(&self) -> usize {
        self.client.limit()
    }

    /// 连接是否已断开或进入错误态。
    pub fn is_lost(&self) -> bool {
        self.client.lost
    }

    /// 查询目标当前是否仍处于停机状态。
    pub fn is_stopped(&mut self) -> Result<bool> {
        self.client.query_stopped()
    }

    /// 按 `PacketSize` 分包读取目标内存（单次最多 4096 字节）。
    pub fn read_mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>> {
        self.client.mem(addr, len)
    }

    /// 按 `PacketSize` 分包写入目标内存。
    pub fn write_mem(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        self.client.write_mem(addr, data)
    }

    /// 读取单个 4 字节对齐的 32 位 MMIO 寄存器（单条 `m<addr>,4` 报文）。
    pub fn read32(&mut self, addr: u32) -> Result<u32> {
        self.client.read32(addr)
    }

    /// 写入单个 4 字节对齐的 32 位 MMIO 寄存器（单条 `M<addr>,4:<hex>` 报文）。
    pub fn write32(&mut self, addr: u32, val: u32) -> Result<()> {
        self.client.write32(addr, val)
    }

    /// 以单条多字节 RSP 报文批量读取连续 32 位小端寄存器（如 `SSI DR0..DR35`）。
    pub fn read_words_burst(&mut self, addr: u32, count: usize) -> Result<Vec<u32>> {
        self.client.read_words(addr, count)
    }

    /// 以单条多字节 RSP 报文（优先二进制 `X`，自动回退 `M`）批量写入连续 32 位小端寄存器。
    pub fn write_words_burst(&mut self, addr: u32, words: &[u32]) -> Result<()> {
        self.client.write_words(addr, words)
    }

    /// 在目标 Cortex-M3 上执行已写入 eSRAM 的位置无关 Thumb-2 辅助例程并等待 `BKPT #0` 停机，返回 `r0`。
    ///
    /// - 若远端 GDB Server 拒绝 `P` 写寄存器或 `c` 运行（如只允许内存访问的模拟通道），
    ///   返回 `Ok(None)` 供上层无缝回退到纯 MMIO 路径；
    /// - 若超时或用户取消，自动发送 Ctrl-C 中断尝试恢复停机状态后再返回错误。
    pub fn exec_ram_stub(
        &mut self,
        entry_addr: u32,
        sp: u32,
        arg_addr: u32,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Option<u32>> {
        // 先试写 r0；若远端明确返回 E01 等拒绝错误，则判定不支持 RAM 执行并平滑回退
        if let Err(e) = self.client.write_reg("r0", arg_addr) {
            if !self.client.lost {
                return Ok(None);
            }
            return Err(e);
        }
        self.client.write_reg("sp", sp & !7)?;
        self.client.write_reg("lr", 0xFFFF_FFFF)?;
        self.client.write_reg("xpsr", 0x0100_0000)?; // Thumb bit T=1, Thread mode
        self.client.write_reg("pc", entry_addr & !1)?;

        self.client.run(false)?;
        let deadline = Instant::now() + timeout;
        let mut interrupted = false;
        loop {
            if let Some(reply) = self.client.poll()? {
                if rsp::stopped(&reply) {
                    if interrupted {
                        let pc = self.client.read_reg("pc").ok();
                        let xpsr = self.client.read_reg("xpsr").ok();
                        bail!(
                            "RAM stub execution aborted or timed out (stop={reply}, pc={pc:#x?}, xpsr={xpsr:#x?})"
                        );
                    }
                    let r0 = self.client.read_reg("r0")?;
                    return Ok(Some(r0));
                }
            }
            if !interrupted && (cancel.load(Ordering::Relaxed) || Instant::now() >= deadline) {
                let _ = self.client.interrupt();
                interrupted = true;
            } else if interrupted && Instant::now() >= deadline + Duration::from_secs(2) {
                bail!("RAM stub failed to halt after interrupt");
            }
        }
    }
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
