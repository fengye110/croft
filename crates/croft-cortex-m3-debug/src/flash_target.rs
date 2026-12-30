//! 面向 SSI / SFC Flash 烧录的双后端目标访问外观（GDB RSP / TCP 与 J-Link USB SWD）。
//!
//! 两条路径互不自动切换：
//! - `TargetSpec::GdbServer`：沿用既有 `rsp::Client`，保留全部既有包协商与行为；
//! - `TargetSpec::JlinkUsb`：直连本机 J-Link USB（Linux `usbfs`），经 ADIv5 SWD / AHB-AP
//!   直接控制单核 Cortex-M3，无需外部 GDB Server 或 JLinkExe。

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use crate::{
    arm::RamStubOverlap,
    rsp,
    target::{
        AccessClass, LinkHealth, TargetError, TargetErrorCode, TargetPeer, TargetSpec,
    },
};

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
use crate::{
    arm::{MemAp, StubExecError, SwdDp, cm3},
    jlink::{JlinkProbeSession, enumerate_jlink_probes},
};

/// 受控 RAM Flashloader 执行结果（显式区分完成、未触碰拒绝与取消）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RamStubExecResult {
    /// 已在预期 `BKPT #0` 正常停机并恢复现场，携带 `r0` 返回值。
    Completed(u32),
    /// 目标在未修改任何寄存器/运行前即判定不支持 RAM 执行，允许上层安全回退纯 MMIO。
    UnsupportedBeforeTouch(String),
    /// 用户取消执行（已尝试中断停机并恢复核心现场），禁止回退。
    Cancelled(String),
}

enum FlashBackend {
    Rsp(rsp::Client),
    #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
    JlinkUsb(Box<JlinkFlashBackend>),
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
struct JlinkFlashBackend {
    dp: SwdDp<crate::jlink::JlinkDevice<crate::jlink::usbfs::UsbfsHandle>>,
    ap: MemAp,
    _lease: crate::target::ProbeLease,
    request_timeout: Duration,
    max_cf_out_bytes: usize,
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
impl Drop for JlinkFlashBackend {
    fn drop(&mut self) {
        self.dp.wire_mut().close();
    }
}

/// 面向 SSI / SFC Flash 烧录的双后端目标访问句柄。
pub struct FlashTarget {
    backend: FlashBackend,
    peer: TargetPeer,
    cpuid: u32,
}

impl FlashTarget {
    /// 默认连接超时（毫秒）。
    pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 5_000;
    /// 默认单次请求超时（毫秒）。
    pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 2_000;

    /// 连接已运行的 GDB Server（兼容旧 TCP 入口），完成 RSP 协商、停机确认与 CPUID 校验。
    pub fn connect(addr: &str) -> Result<Self> {
        Self::connect_with_timeouts(
            addr,
            Self::DEFAULT_CONNECT_TIMEOUT_MS,
            Self::DEFAULT_REQUEST_TIMEOUT_MS,
        )
    }

    /// 使用自定义连接与单次请求超时连接 GDB Server（兼容旧 TCP 入口）。
    pub fn connect_with_timeouts(
        addr: &str,
        connect_timeout_ms: u64,
        request_timeout_ms: u64,
    ) -> Result<Self> {
        Self::connect_spec(
            &TargetSpec::GdbServer {
                addr: addr.to_string(),
            },
            connect_timeout_ms,
            request_timeout_ms,
        )
    }

    /// 按统一 `TargetSpec` 建立目标连接（TCP RSP 或 J-Link USB SWD）。
    pub fn connect_spec(
        spec: &TargetSpec,
        connect_timeout_ms: u64,
        request_timeout_ms: u64,
    ) -> Result<Self> {
        match spec {
            TargetSpec::GdbServer { addr } => {
                let mut client =
                    rsp::Client::connect(addr, connect_timeout_ms, request_timeout_ms)
                        .with_context(|| format!("connect GDB server {addr}"))?;
                // 烧录路径不依赖 target.xml 的完整调试描述，传入 `m3-lab-v1` 作为兜底寄存器布局。
                client
                    .init(Some("m3-lab-v1"))
                    .context("initialize Cortex-M3 RSP target")?;
                let cpuid = client
                    .read32(0xe000_ed00)
                    .context("read Cortex-M3 CPUID")?;
                let connected = client.peer();
                let peer = TargetPeer::Tcp {
                    configured: addr.clone(),
                    connected,
                };
                Ok(Self {
                    backend: FlashBackend::Rsp(client),
                    peer,
                    cpuid,
                })
            }
            TargetSpec::JlinkUsb {
                selector,
                speed_khz,
                ap_sel,
                expect_serial,
                expect_snapshot,
            } => Self::connect_jlink_usb(
                selector,
                *speed_khz,
                *ap_sel,
                expect_serial.as_deref(),
                expect_snapshot.as_deref(),
                connect_timeout_ms,
                request_timeout_ms,
            ),
        }
    }

    #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
    fn connect_jlink_usb(
        selector: &crate::target::JlinkSelector,
        requested_speed_khz: u16,
        ap_sel: Option<u8>,
        expect_serial: Option<&str>,
        expect_snapshot: Option<&str>,
        connect_timeout_ms: u64,
        request_timeout_ms: u64,
    ) -> Result<Self> {
        let total_timeout = Duration::from_millis(connect_timeout_ms.max(1_000));
        let deadline = Instant::now() + total_timeout;

        // 1. 枚举本机快照并按选择器解析唯一设备（多台或权限不足时拒绝盲选）
        let snapshot = enumerate_jlink_probes().map_err(anyhow::Error::new)?;
        let chosen = snapshot
            .select(selector, expect_serial, expect_snapshot)
            .map_err(anyhow::Error::new)?
            .clone();
        let lock_serial = snapshot.is_serial_unique_in_snapshot(&chosen);

        // 2. 获取跨进程锁 -> 打开 usbfs 并复核身份 -> 探针命令握手（初始保守速度）
        let probe_session =
            JlinkProbeSession::open(&chosen, lock_serial, total_timeout).map_err(anyhow::Error::new)?;

        let (probe_info, device, lease) = probe_session.into_parts();

        let max_cf_out_bytes = device.max_mem_block_bytes;
        let firmware_version = device.firmware_version.clone();
        let vtref_mv = device.vtref_mv;
        let mut dp = SwdDp::new(device);

        // 3. SWD 同步、DPIDR 识别、清粘滞错、上电并启用 ORUNDETECT
        dp.connect_and_power_up(deadline).map_err(|e| {
            anyhow::Error::new(TargetError::new(
                e.code,
                format!(
                    "{} [fw={:?}, hw={:#x?}, vtref={}mV, max_block={}]",
                    e.message,
                    firmware_version,
                    dp.wire().hw_version,
                    vtref_mv,
                    max_cf_out_bytes
                ),
            ))
        })?;

        // 4. 扫描 AHB-AP（或使用显式指定 APSEL）并通过 0xE000ED00 校验 Cortex-M3 CPUID
        let mut ap = MemAp::discover_cortex_m3(&mut dp, ap_sel, deadline)
            .map_err(anyhow::Error::new)?;
        let initial_cpuid = ap.cpuid();

        // 5. 若用户请求的目标 SWD 频率不同于初始频率，在识别完成后切速并二次核验 DPIDR + CPUID
        let target_speed = dp
            .wire()
            .clamp_speed_khz(requested_speed_khz)
            .map_err(anyhow::Error::new)?;
        if target_speed != dp.wire().configured_speed_khz {
            dp.wire_mut()
                .set_speed_khz(target_speed, deadline)
                .map_err(anyhow::Error::new)?;
            dp.verify_dpidr(deadline).map_err(anyhow::Error::new)?;
            let recheck_cpuid = ap
                .read32(&mut dp, crate::arm::mem_ap::SCB_CPUID_ADDR, deadline)
                .map_err(anyhow::Error::new)?;
            if recheck_cpuid != initial_cpuid {
                return Err(anyhow::Error::new(TargetError::new(
                    TargetErrorCode::ProtocolError,
                    format!(
                        "切换 SWD 频率至 {target_speed} kHz 后 CPUID 回读不一致: 初始 {initial_cpuid:#010x}，当前 {recheck_cpuid:#010x}"
                    ),
                )));
            }
        }
        let configured_speed_khz = dp.wire().configured_speed_khz;

        // 6. 捕获初始核心状态并确保停机（不复位、不修改 PC/SP）
        let _snap = cm3::halt_and_snapshot(&mut dp, &mut ap, deadline)
            .map_err(anyhow::Error::new)?;

        let peer = TargetPeer::Usb {
            serial: probe_info.serial,
            product: probe_info.product,
            vid: probe_info.vid,
            pid: probe_info.pid,
            bus: probe_info.bus,
            address: probe_info.address,
            port_path: probe_info.port_path,
            interface: probe_info.interface,
            requested_speed_khz,
            configured_speed_khz,
            firmware_version,
            vtref_mv: Some(vtref_mv),
        };

        Ok(Self {
            backend: FlashBackend::JlinkUsb(Box::new(JlinkFlashBackend {
                dp,
                ap,
                _lease: lease,
                request_timeout: Duration::from_millis(request_timeout_ms.max(500)),
                max_cf_out_bytes,
            })),
            peer,
            cpuid: initial_cpuid,
        })
    }

    #[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
    fn connect_jlink_usb(
        _selector: &crate::target::JlinkSelector,
        _requested_speed_khz: u16,
        _ap_sel: Option<u8>,
        _expect_serial: Option<&str>,
        _expect_snapshot: Option<&str>,
        _connect_timeout_ms: u64,
        _request_timeout_ms: u64,
    ) -> Result<Self> {
        Err(anyhow::Error::new(TargetError::new(
            TargetErrorCode::FeatureDisabled,
            "当前构建未启用 Linux jlink-usb 特性（请使用 --features jlink-usb 构建），绝不自动回退 TCP",
        )))
    }

    /// 实际连上的 GDB Server 对端地址（仅 TCP 模式可用；通用代码应使用 `peer_info()`）。
    pub fn peer(&self) -> std::net::SocketAddr {
        self.peer
            .tcp_addr()
            .expect("FlashTarget::peer() 仅适用于 TCP 目标；USB 目标请调用 peer_info()")
    }

    /// 当前目标是否为 J-Link USB 直连。
    pub fn is_usb(&self) -> bool {
        self.peer.is_usb()
    }

    /// 实际连上的通用目标对端身份（TCP 或 USB）。
    pub fn peer_info(&self) -> &TargetPeer {
        &self.peer
    }

    /// 目标芯片 Cortex-M3 CPUID（`0xE000ED00`）。
    pub fn cpuid(&self) -> u32 {
        self.cpuid
    }

    /// 协商后的单包/块能力上限（TCP 为 RSP PacketSize，USB 为 `0xCF` OUT 字节预算）。
    pub fn packet_size(&self) -> usize {
        match &self.backend {
            FlashBackend::Rsp(client) => client.limit(),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => j.max_cf_out_bytes,
        }
    }

    /// 链路健康状态（细分正常、需重同步、结果未知与已断线）。
    pub fn link_health(&self) -> LinkHealth {
        match &self.backend {
            FlashBackend::Rsp(client) => {
                if client.lost {
                    LinkHealth::Lost
                } else {
                    LinkHealth::Healthy
                }
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => j.dp.health(),
        }
    }

    /// 连接是否已断开或进入不可继续的错误态。
    pub fn is_lost(&self) -> bool {
        matches!(self.link_health(), LinkHealth::Lost)
    }

    /// 查询目标当前是否仍处于停机状态。
    pub fn is_stopped(&mut self) -> Result<bool> {
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.query_stopped(),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + j.request_timeout;
                cm3::is_halted(&mut j.dp, &mut j.ap, dl).map_err(anyhow::Error::new)
            }
        }
    }

    /// 读取目标内存（默认按普通 RAM 类别处理；SFC 窗口请调用 `read_mem_classed`）。
    pub fn read_mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>> {
        self.read_mem_classed(addr, len, AccessClass::Ram)
    }

    /// 按显式访问类别读取目标内存。
    pub fn read_mem_classed(
        &mut self,
        addr: u32,
        len: usize,
        class: AccessClass,
    ) -> Result<Vec<u8>> {
        let _ = class;
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.mem(addr, len),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + scaled_bulk_timeout(j.request_timeout, len);
                j.ap
                    .read_mem(&mut j.dp, addr, len, class, dl)
                    .map_err(anyhow::Error::new)
            }
        }
    }

    /// 写入目标内存（默认按普通 RAM 类别处理；SFC 窗口请调用 `write_mem_classed`）。
    pub fn write_mem(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        self.write_mem_classed(addr, data, AccessClass::Ram)
    }

    /// 按显式访问类别写入目标内存。
    pub fn write_mem_classed(
        &mut self,
        addr: u32,
        data: &[u8],
        class: AccessClass,
    ) -> Result<()> {
        let _ = class;
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.write_mem(addr, data),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + scaled_bulk_timeout(j.request_timeout, data.len());
                j.ap
                    .write_mem(&mut j.dp, addr, data, class, dl)
                    .map_err(anyhow::Error::new)
            }
        }
    }

    /// 读取单个 4 字节对齐的 32 位 MMIO 寄存器。
    pub fn read32(&mut self, addr: u32) -> Result<u32> {
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.read32(addr),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + j.request_timeout;
                j.ap.read32(&mut j.dp, addr, dl).map_err(anyhow::Error::new)
            }
        }
    }

    /// 写入单个 4 字节对齐的 32 位 MMIO 寄存器。
    pub fn write32(&mut self, addr: u32, val: u32) -> Result<()> {
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.write32(addr, val),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + j.request_timeout;
                j.ap
                    .write32(&mut j.dp, addr, val, dl)
                    .map_err(anyhow::Error::new)
            }
        }
    }

    /// 批量读取连续 32 位小端寄存器（默认按 `SsiDr` 严格副作用语义处理，绝不盲重放）。
    pub fn read_words_burst(&mut self, addr: u32, count: usize) -> Result<Vec<u32>> {
        self.read_words_classed(addr, count, AccessClass::SsiDr)
    }

    /// 按显式访问类别批量读取连续 32 位小端字。
    pub fn read_words_classed(
        &mut self,
        addr: u32,
        count: usize,
        class: AccessClass,
    ) -> Result<Vec<u32>> {
        let _ = class;
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.read_words(addr, count),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + scaled_bulk_timeout(j.request_timeout, count * 4);
                j.ap
                    .read_words(&mut j.dp, addr, count, class, dl)
                    .map_err(anyhow::Error::new)
            }
        }
    }

    /// 批量写入连续 32 位小端寄存器（默认按 `SsiDr` 严格副作用语义处理，绝不盲重放）。
    pub fn write_words_burst(&mut self, addr: u32, words: &[u32]) -> Result<()> {
        self.write_words_classed(addr, words, AccessClass::SsiDr)
    }

    /// 按显式访问类别批量写入连续 32 位小端字。
    pub fn write_words_classed(
        &mut self,
        addr: u32,
        words: &[u32],
        class: AccessClass,
    ) -> Result<()> {
        let _ = class;
        match &mut self.backend {
            FlashBackend::Rsp(client) => client.write_words(addr, words),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => {
                let dl = Instant::now() + scaled_bulk_timeout(j.request_timeout, words.len() * 4);
                j.ap
                    .write_words(&mut j.dp, addr, words, class, dl)
                    .map_err(anyhow::Error::new)
            }
        }
    }

    /// 兼容旧签名的 RAM stub 执行入口（内部委托给 `exec_ram_stub_checked`）。
    pub fn exec_ram_stub(
        &mut self,
        entry_addr: u32,
        sp: u32,
        arg_addr: u32,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Option<u32>> {
        match self.exec_ram_stub_checked(entry_addr, sp, arg_addr, None, timeout, cancel)? {
            RamStubExecResult::Completed(r0) => Ok(Some(r0)),
            RamStubExecResult::UnsupportedBeforeTouch(_) => Ok(None),
            RamStubExecResult::Cancelled(msg) => bail!("{msg}"),
        }
    }

    /// 受控 RAM Flashloader 执行事务：
    /// - 校验预期完成 `BKPT #0` 地址（`expected_bkpt_addr`）；
    /// - 修复取消后的独立 2 秒中断截止时间（不再依赖原始 `deadline + 2s`）；
    /// - 精确区分 `Completed` / `UnsupportedBeforeTouch` / `Cancelled` / 硬件错误。
    pub fn exec_ram_stub_checked(
        &mut self,
        entry_addr: u32,
        sp: u32,
        arg_addr: u32,
        expected_bkpt_addr: Option<u32>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<RamStubExecResult> {
        self.exec_ram_stub_with_overlap(
            entry_addr,
            sp,
            arg_addr,
            expected_bkpt_addr,
            None,
            timeout,
            cancel,
        )
    }

    /// 受控 RAM Flashloader 执行事务，可选在 USB SWD 后端上并发执行后台 AHB-AP 内存读写（乒乓双缓冲）。
    #[allow(clippy::too_many_arguments)]
    pub fn exec_ram_stub_with_overlap(
        &mut self,
        entry_addr: u32,
        sp: u32,
        arg_addr: u32,
        expected_bkpt_addr: Option<u32>,
        overlap: Option<RamStubOverlap<'_>>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<RamStubExecResult> {
        match &mut self.backend {
            FlashBackend::Rsp(client) => {
                let res = exec_ram_stub_rsp(
                    client,
                    entry_addr,
                    sp,
                    arg_addr,
                    expected_bkpt_addr,
                    timeout,
                    cancel,
                )?;
                if matches!(res, RamStubExecResult::Completed(_))
                    && let Some(ov) = overlap
                {
                    match ov {
                        RamStubOverlap::WriteRam { addr, data } => {
                            client.write_mem(addr, data)?;
                        }
                        RamStubOverlap::ReadRam { addr, len, out } => {
                            *out = client.mem(addr, len)?;
                        }
                    }
                }
                Ok(res)
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            FlashBackend::JlinkUsb(j) => match cm3::exec_ram_stub_with_overlap(
                &mut j.dp,
                &mut j.ap,
                entry_addr,
                sp,
                arg_addr,
                expected_bkpt_addr,
                overlap,
                timeout,
                cancel,
            ) {
                Ok(out) => Ok(RamStubExecResult::Completed(out.r0)),
                Err(StubExecError::UnsupportedBeforeTouch(reason)) => {
                    Ok(RamStubExecResult::UnsupportedBeforeTouch(reason))
                }
                Err(StubExecError::Cancelled(msg)) => Ok(RamStubExecResult::Cancelled(msg)),
                Err(StubExecError::Failed(err)) => Err(anyhow::Error::new(err)),
            },
        }
    }
}

/// 按传输字节规模放大总超时预算，避免 64 KiB 大块 SWD 读写被 2s 单请求默认值误杀。
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
fn scaled_bulk_timeout(base: Duration, bytes: usize) -> Duration {
    let extra_ms = ((bytes as u64).div_ceil(1024)).saturating_mul(50);
    base.max(Duration::from_millis(2_000 + extra_ms))
}

/// RSP 后端的受控 RAM stub 执行（保留既有寄存器写探针回退能力，修复中断截止时间并核验完成点 PC）。
fn exec_ram_stub_rsp(
    client: &mut rsp::Client,
    entry_addr: u32,
    sp: u32,
    arg_addr: u32,
    expected_bkpt_addr: Option<u32>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<RamStubExecResult> {
    // 尝试保存原核心寄存器（若远端完全拒绝写寄存器，则未触碰目标返回 UnsupportedBeforeTouch）
    let saved_regs = client.regs().ok();

    if let Err(e) = client.write_reg("r0", arg_addr) {
        if !client.lost {
            return Ok(RamStubExecResult::UnsupportedBeforeTouch(format!(
                "远端 GDB Server 拒绝写 r0: {e:#}"
            )));
        }
        return Err(e);
    }

    let setup = (|| -> Result<()> {
        client.write_reg("sp", sp & !7)?;
        client.write_reg("lr", 0xFFFF_FFFF)?;
        client.write_reg("xpsr", 0x0100_0000)?; // Thumb bit T=1, Thread mode
        client.write_reg("pc", entry_addr & !1)?;
        Ok(())
    })();
    if let Err(e) = setup {
        restore_rsp_regs(client, saved_regs.as_ref());
        return Err(e);
    }

    if let Err(e) = client.run(false) {
        restore_rsp_regs(client, saved_regs.as_ref());
        return Err(e);
    }

    let deadline = Instant::now() + timeout;
    let mut interrupt_reason: Option<&'static str> = None;
    let mut interrupt_deadline: Option<Instant> = None;

    let stop_reply = loop {
        if let Some(reply) = client.poll()? {
            if rsp::stopped(&reply) {
                break reply;
            }
        }
        let now = Instant::now();
        if interrupt_reason.is_none() {
            if cancel.load(Ordering::Relaxed) {
                interrupt_reason = Some("cancelled");
                interrupt_deadline = Some(now + Duration::from_secs(2));
                let _ = client.interrupt();
            } else if now >= deadline {
                interrupt_reason = Some("timeout");
                interrupt_deadline = Some(now + Duration::from_secs(2));
                let _ = client.interrupt();
            }
        } else if let Some(idl) = interrupt_deadline
            && now >= idl
        {
            bail!("RAM stub failed to halt within 2s after interrupt");
        }
    };

    let stop_pc = client.read_reg("pc").ok();
    let stop_xpsr = client.read_reg("xpsr").ok();
    let r0 = client.read_reg("r0");

    // 恢复执行前保存的核心寄存器
    restore_rsp_regs(client, saved_regs.as_ref());

    if let Some(reason) = interrupt_reason {
        if reason == "cancelled" {
            return Ok(RamStubExecResult::Cancelled(format!(
                "RAM stub 执行被用户取消 (stop={stop_reply}, pc={stop_pc:#x?}, xpsr={stop_xpsr:#x?})"
            )));
        }
        bail!(
            "RAM stub execution timed out (stop={stop_reply}, pc={stop_pc:#x?}, xpsr={stop_xpsr:#x?})"
        );
    }

    let r0 = r0?;
    // 核验预期完成点 PC（部分 GDB Server 在命中 BKPT #0 后报告停在 BKPT 地址本身；若地址不符则报错）
    if let (Some(exp), Some(pc)) = (expected_bkpt_addr, stop_pc) {
        let pc_aligned = pc & !1;
        let exp_aligned = exp & !1;
        if pc_aligned != exp_aligned {
            return Err(anyhow::Error::new(TargetError::new(
                TargetErrorCode::StubUnexpectedStop,
                format!(
                    "RAM stub 在非预期 PC 停机: pc={pc_aligned:#010x} (期望 BKPT@{exp_aligned:#010x}), stop={stop_reply}, xpsr={stop_xpsr:#x?}, r0={r0:#x}"
                ),
            )));
        }
    }
    if let Some(xpsr) = stop_xpsr
        && (xpsr & 0x1FF) != 0
    {
        return Err(anyhow::Error::new(TargetError::new(
            TargetErrorCode::StubUnexpectedStop,
            format!(
                "RAM stub 执行期间发生异常抢占 (IPSR={}, xpsr={xpsr:#010x}, pc={stop_pc:#x?}, stop={stop_reply})",
                xpsr & 0x1FF
            ),
        )));
    }

    Ok(RamStubExecResult::Completed(r0))
}

fn restore_rsp_regs(client: &mut rsp::Client, saved: Option<&rsp::Regs>) {
    let Some(regs) = saved else { return };
    if client.lost {
        return;
    }
    for name in [
        "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp",
        "lr", "pc", "xpsr",
    ] {
        if let Some(&val) = regs.get(name) {
            let _ = client.write_reg(name, val);
        }
    }
}
