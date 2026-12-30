//! 统一调试会话目标链路抽象（TCP GDB RSP 与 J-Link USB SWD）。
//!
//! 将原 `Session` 对 `rsp::Client` 的直接调用收敛到此层，确保 USB 模式绝不拼装或依赖裸 RSP 报文。

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};

#[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
use crate::target::{TargetError, TargetErrorCode};
use crate::{
    rsp::{self, Regs},
    target::TargetSpec,
};

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
use crate::{
    arm::{DebugCore, MemAp, SwdDp, cm3},
    jlink::{JlinkDevice, JlinkProbeSession, enumerate_jlink_probes, usbfs::UsbfsHandle},
    target::{AccessClass, LinkHealth, ProbeLease, TargetPeer},
};

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
struct JlinkDebugTarget {
    dp: SwdDp<JlinkDevice<UsbfsHandle>>,
    ap: MemAp,
    core: DebugCore,
    peer: TargetPeer,
    version_desc: String,
    request_timeout: Duration,
    _lease: ProbeLease,
    closed: bool,
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
impl JlinkDebugTarget {
    fn open(spec: &TargetSpec, connect_ms: u64, request_ms: u64) -> Result<Self> {
        let TargetSpec::JlinkUsb {
            selector,
            speed_khz: requested_speed_khz,
            ap_sel,
            expect_serial,
            expect_snapshot,
        } = spec
        else {
            anyhow::bail!("internal error: non-USB TargetSpec passed to JlinkDebugTarget::open");
        };

        let total_timeout = Duration::from_millis(connect_ms.max(1_000));
        let deadline = Instant::now() + total_timeout;

        let snapshot = enumerate_jlink_probes().map_err(anyhow::Error::new)?;
        let chosen = snapshot
            .select(selector, expect_serial.as_deref(), expect_snapshot.as_deref())
            .map_err(anyhow::Error::new)?
            .clone();
        let lock_serial = snapshot.is_serial_unique_in_snapshot(&chosen);

        let probe_session = JlinkProbeSession::open(&chosen, lock_serial, total_timeout)
            .map_err(anyhow::Error::new)?;
        let (probe_info, device, lease) = probe_session.into_parts();

        let firmware_version = device.firmware_version.clone();
        let vtref_mv = device.vtref_mv;
        let mut dp = SwdDp::new(device);

        dp.connect_and_power_up(deadline)
            .map_err(anyhow::Error::new)?;
        let mut ap = MemAp::discover_cortex_m3(&mut dp, *ap_sel, deadline)
            .map_err(anyhow::Error::new)?;
        let initial_cpuid = ap.cpuid();

        let target_speed = dp
            .wire()
            .clamp_speed_khz(*requested_speed_khz)
            .map_err(anyhow::Error::new)?;
        if target_speed != dp.wire().configured_speed_khz {
            dp.wire_mut()
                .set_speed_khz(target_speed, deadline)
                .map_err(anyhow::Error::new)?;
            dp.verify_dpidr(deadline).map_err(anyhow::Error::new)?;
            let recheck_cpuid = ap
                .read32(&mut dp, crate::arm::mem_ap::SCB_CPUID_ADDR, deadline)
                .map_err(anyhow::Error::new)?;
            ensure!(
                recheck_cpuid == initial_cpuid,
                "切换 SWD 频率至 {target_speed} kHz 后 CPUID 回读不一致: 初始 {initial_cpuid:#010x}，当前 {recheck_cpuid:#010x}"
            );
        }
        let configured_speed_khz = dp.wire().configured_speed_khz;

        // 停机并快照初始核状态（纯连接不复位、不修改 PC/SP）
        let _snap = cm3::halt_and_snapshot(&mut dp, &mut ap, deadline)
            .map_err(anyhow::Error::new)?;

        let fw_label = firmware_version.as_deref().unwrap_or("J-Link");
        let version_desc = format!(
            "{fw_label} VTref={vtref_mv}mV SWD={configured_speed_khz}kHz AP={} CPUID={initial_cpuid:#010x}",
            ap.ap_sel()
        );
        let peer = TargetPeer::Usb {
            serial: probe_info.serial,
            product: probe_info.product,
            vid: probe_info.vid,
            pid: probe_info.pid,
            bus: probe_info.bus,
            address: probe_info.address,
            port_path: probe_info.port_path,
            interface: probe_info.interface,
            requested_speed_khz: *requested_speed_khz,
            configured_speed_khz,
            firmware_version,
            vtref_mv: Some(vtref_mv),
        };

        Ok(Self {
            dp,
            ap,
            core: DebugCore::new(),
            peer,
            version_desc,
            request_timeout: Duration::from_millis(request_ms.max(500)),
            _lease: lease,
            closed: false,
        })
    }

    fn deadline(&self) -> Instant {
        Instant::now() + self.request_timeout
    }

    fn bulk_deadline(&self, len: usize) -> Instant {
        let extra_ms = ((len as u64).div_ceil(1024)).saturating_mul(50);
        Instant::now() + self.request_timeout.max(Duration::from_millis(2_000 + extra_ms))
    }

    fn is_lost(&self) -> bool {
        matches!(self.dp.health(), LinkHealth::Lost)
    }

    fn peer_label(&self) -> String {
        self.peer.to_string()
    }

    fn version(&self) -> String {
        self.version_desc.clone()
    }

    fn word(&mut self, addr: u32) -> Result<u32> {
        let dl = self.deadline();
        self.ap
            .read32(&mut self.dp, addr, dl)
            .map_err(anyhow::Error::new)
    }

    fn mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>> {
        let dl = self.bulk_deadline(len);
        self.ap
            .read_mem(&mut self.dp, addr, len, AccessClass::Ram, dl)
            .map_err(anyhow::Error::new)
    }

    fn write_mem(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        self.core
            .ensure_write_no_swbp_overlap(addr, data.len())
            .map_err(anyhow::Error::new)?;
        let dl = self.bulk_deadline(data.len());
        self.ap
            .write_mem(&mut self.dp, addr, data, AccessClass::Ram, dl)
            .map_err(anyhow::Error::new)
    }

    fn overlay_code(&self, addr: u32, buf: &mut [u8]) -> Result<()> {
        self.core
            .overlay_code(addr, buf)
            .map_err(anyhow::Error::new)
    }

    fn read_reg(&mut self, name: &str) -> Result<u32> {
        let dl = self.deadline();
        self.core
            .read_reg(&mut self.dp, &mut self.ap, name, dl)
            .map_err(anyhow::Error::new)
    }

    fn write_reg(&mut self, name: &str, value: u32) -> Result<()> {
        let dl = self.deadline();
        self.core
            .write_reg(&mut self.dp, &mut self.ap, name, value, dl)
            .map_err(anyhow::Error::new)
    }

    fn regs(&mut self) -> Result<Regs> {
        let dl = self.deadline();
        self.core
            .read_all_regs(&mut self.dp, &mut self.ap, dl)
            .map_err(anyhow::Error::new)
    }

    fn run(&mut self, step: bool) -> Result<()> {
        let dl = self.deadline();
        self.core
            .run(&mut self.dp, &mut self.ap, step, dl)
            .map_err(anyhow::Error::new)
    }

    fn interrupt(&mut self) -> Result<()> {
        let dl = self.deadline();
        self.core
            .interrupt(&mut self.dp, &mut self.ap, dl)
            .map_err(anyhow::Error::new)
    }

    fn poll(&mut self) -> Result<Option<String>> {
        let dl = self.deadline();
        self.core
            .poll_stop(&mut self.dp, &mut self.ap, dl)
            .map_err(anyhow::Error::new)
    }

    fn point(&mut self, add: bool, kind: u8, addr: u32, len: u32) -> Result<()> {
        let dl = self.deadline();
        self.core
            .set_point(
                &mut self.dp,
                &mut self.ap,
                add,
                kind,
                addr,
                len,
                crate::writes_enabled(),
                dl,
            )
            .map_err(anyhow::Error::new)
    }

    fn close(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        let dl = self.deadline();
        let res = if !self.is_lost() {
            self.core
                .close_and_cleanup(&mut self.dp, &mut self.ap, dl)
                .map_err(anyhow::Error::new)
        } else {
            Ok(())
        };
        self.dp.wire_mut().close();
        self.closed = true;
        res
    }
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
impl Drop for JlinkDebugTarget {
    fn drop(&mut self) {
        if !self.closed {
            if let Err(e) = self.close() {
                eprintln!("[usb] cleanup incomplete: {e:#}");
            }
        }
    }
}

enum Backend {
    Tcp(rsp::Client),
    #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
    Usb(Box<JlinkDebugTarget>),
}

/// 调试会话统一目标连接句柄。
pub(crate) struct Client {
    backend: Backend,
    pub lost: bool,
}

impl Client {
    pub fn connect(addr: &str, connect_ms: u64, request_ms: u64) -> Result<Self> {
        Ok(Self {
            backend: Backend::Tcp(rsp::Client::connect(addr, connect_ms, request_ms)?),
            lost: false,
        })
    }

    #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
    pub fn connect_usb(spec: &TargetSpec, connect_ms: u64, request_ms: u64) -> Result<Self> {
        Ok(Self {
            backend: Backend::Usb(Box::new(JlinkDebugTarget::open(
                spec, connect_ms, request_ms,
            )?)),
            lost: false,
        })
    }

    #[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
    pub fn connect_usb(_spec: &TargetSpec, _connect_ms: u64, _request_ms: u64) -> Result<Self> {
        Err(anyhow::Error::new(TargetError::new(
            TargetErrorCode::FeatureDisabled,
            "当前构建未启用 Linux jlink-usb 特性（请使用 --features jlink-usb 构建），绝不自动回退 TCP",
        )))
    }

    pub fn is_usb(&self) -> bool {
        !matches!(self.backend, Backend::Tcp(_))
    }

    pub fn peer_string(&self) -> String {
        match &self.backend {
            Backend::Tcp(c) => c.peer().to_string(),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => u.peer_label(),
        }
    }

    pub fn init(&mut self, profile: Option<&str>) -> Result<bool> {
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.init(profile);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(_) => Ok(false),
        }
    }

    pub fn version(&mut self) -> Result<String> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.version();
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => Ok(u.version()),
        }
    }

    pub fn word(&mut self, addr: u32) -> Result<u32> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.word(addr);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.word(addr);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn mem(&mut self, addr: u32, len: usize) -> Result<Vec<u8>> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.mem(addr, len);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.mem(addr, len);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn write_mem(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.write_mem(addr, data);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.write_mem(addr, data);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn write_dap(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.ok(&format!("M{addr:x},{:x}:{}", data.len(), hex::encode(data)));
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.write_mem(addr, data);
                self.lost = u.is_lost();
                r
            }
        }
    }

    #[allow(unused_variables)]
    pub fn overlay_code(&self, addr: u32, buf: &mut [u8]) -> Result<()> {
        match &self.backend {
            Backend::Tcp(_) => Ok(()),
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => u.overlay_code(addr, buf),
        }
    }

    pub fn read_reg(&mut self, name: &str) -> Result<u32> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.read_reg(name);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.read_reg(name);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn write_reg(&mut self, name: &str, value: u32) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.write_reg(name, value);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.write_reg(name, value);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn regs(&mut self) -> Result<Regs> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.regs();
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.regs();
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn run(&mut self, step: bool) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.run(step);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.run(step);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn interrupt(&mut self) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.interrupt();
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.interrupt();
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn poll(&mut self) -> Result<Option<String>> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let r = c.poll();
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.poll();
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn point(&mut self, add: bool, kind: u8, addr: u32, len: u32) -> Result<()> {
        ensure!(!self.lost, "target connection lost");
        match &mut self.backend {
            Backend::Tcp(c) => {
                let cmd = format!("{}{kind},{addr:x},{len:x}", if add { 'Z' } else { 'z' });
                let r = c.ok(&cmd);
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.point(add, kind, addr, len);
                self.lost = u.is_lost();
                r
            }
        }
    }

    pub fn detach(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::Tcp(c) => {
                if self.lost {
                    return Ok(());
                }
                let r = c.ok("D");
                self.lost = c.lost;
                r
            }
            #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
            Backend::Usb(u) => {
                let r = u.close();
                self.lost = u.is_lost();
                r
            }
        }
    }
}


