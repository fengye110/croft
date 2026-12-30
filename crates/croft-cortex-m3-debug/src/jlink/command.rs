//! J-Link USB 二进制命令集与抽象传输接口。
//!
//! 命令号与能力位严格参照 probe-rs 0.32.0 (`probe-rs/src/probe/jlink/`) 与设计文档 v2.0 4.2 节：
//! - `0xE8` GET_CAPS
//! - `0xED` GET_CAPS_EX (bit 31)
//! - `0x01` GET_VERSION
//! - `0xF0` GET_HW_VERSION (bit 1)
//! - `0xD4` GET_MAX_MEM_BLOCK (**bit 11**, 非 bit 10)
//! - `0xC0` GET_SPEEDS (bit 9)
//! - `0x07` GET_STATE (前 2 字节为 VTref mV)
//! - `0xC7` SELECT_IF (bit 17; 0xFF 查询掩码, 0x01 选择 SWD)
//! - `0x05` SET_SPEED (无回复)
//! - `0xCF` SWD I/O (采样 + 1B status)

use std::time::{Duration, Instant};

use super::stream::{SwdBitStream, decode_swd_io_response, max_swd_bits_for_out_budget};
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
use crate::target::{JlinkProbeInfo, ProbeLease};
use crate::target::{DEFAULT_SWD_SPEED_KHZ, TargetError, TargetErrorCode};

// J-Link 命令码
const CMD_GET_VERSION: u8 = 0x01;
const CMD_SET_SPEED: u8 = 0x05;
const CMD_GET_STATE: u8 = 0x07;
const CMD_GET_SPEEDS: u8 = 0xC0;
const CMD_SELECT_IF: u8 = 0xC7;
const CMD_GET_MAX_MEM_BLOCK: u8 = 0xD4;
const CMD_GET_CAPS: u8 = 0xE8;
const CMD_GET_CAPS_EX: u8 = 0xED;
const CMD_GET_HW_VERSION: u8 = 0xF0;

const SELECT_IF_QUERY: u8 = 0xFF;
const SELECT_IF_SWD: u8 = 0x01;

/// J-Link 基础与扩展能力位（按位号定义）。
pub const CAP_GET_HW_VERSION: u8 = 1;
pub const CAP_SPEED_INFO: u8 = 9;
pub const CAP_GET_MAX_BLOCK_SIZE: u8 = 11;
pub const CAP_SELECT_IF: u8 = 17;
pub const CAP_GET_CAPS_EX: u8 = 31;

/// 未支持 `GET_MAX_MEM_BLOCK (0xD4)` 时的保守单次 OUT 字节预算。
pub const DEFAULT_FALLBACK_MAX_BLOCK_BYTES: usize = 1024;
/// 本地主机端单次 `0xCF` 命令 OUT 上限（受探针 `0xD4` 声明值与 65535 位硬上限双重约束）。
pub const HOST_MAX_CF_OUT_BYTES: usize = 16_384;
/// 版本字符串最大允许字节数。
const MAX_VERSION_STRING_LEN: usize = 4096;
/// 默认最低允许的目标参考电压（mV）。
pub const DEFAULT_MIN_VTREF_MV: u16 = 1200;

/// 已解析的 J-Link 能力位集合（含基础 32 位与可选 256 位扩展）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JlinkCapabilities {
    pub raw_basic: u32,
    pub raw_ex: Option<[u8; 32]>,
}

impl JlinkCapabilities {
    pub fn from_basic(raw_basic: u32) -> Self {
        Self {
            raw_basic,
            raw_ex: None,
        }
    }

    pub fn with_ex(raw_basic: u32, raw_ex: [u8; 32]) -> Result<Self, TargetError> {
        let ex_lo = u32::from_le_bytes([raw_ex[0], raw_ex[1], raw_ex[2], raw_ex[3]]);
        // 检查基础能力与扩展能力前 32 位的一致性（已知公共位）
        const KNOWN_MASK: u32 = (1 << CAP_GET_HW_VERSION)
            | (1 << CAP_SPEED_INFO)
            | (1 << CAP_GET_MAX_BLOCK_SIZE)
            | (1 << CAP_SELECT_IF)
            | (1 << CAP_GET_CAPS_EX);
        if (raw_basic & KNOWN_MASK) != (ex_lo & KNOWN_MASK) {
            return Err(TargetError::new(
                TargetErrorCode::InvalidCaps,
                format!(
                    "J-Link GET_CAPS ({raw_basic:#010x}) 与 GET_CAPS_EX 低 32 位 ({ex_lo:#010x}) 的关键能力位矛盾"
                ),
            ));
        }
        Ok(Self {
            raw_basic,
            raw_ex: Some(raw_ex),
        })
    }

    pub fn has(&self, bit: u8) -> bool {
        if let Some(ex) = self.raw_ex {
            let idx = (bit / 8) as usize;
            let shift = bit % 8;
            idx < ex.len() && ((ex[idx] >> shift) & 1) != 0
        } else {
            bit < 32 && ((self.raw_basic >> bit) & 1) != 0
        }
    }
}

/// 探针时钟能力（由 `0xC0 GET_SPEEDS` 读取）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JlinkSpeedInfo {
    pub base_freq_hz: u32,
    pub min_div: u16,
}

impl JlinkSpeedInfo {
    pub fn max_speed_khz(&self) -> u32 {
        if self.min_div == 0 {
            0
        } else {
            (self.base_freq_hz / self.min_div as u32) / 1000
        }
    }
}

/// 抽象 USB Bulk 传输通道（真实硬件走 `UsbfsHandle`，单元测试可注入 Mock 传输）。
pub trait BulkTransport {
    fn max_packet_in(&self) -> u16;
    fn max_packet_out(&self) -> u16;
    fn bulk_write(&mut self, data: &[u8], deadline: Instant) -> Result<usize, TargetError>;
    fn bulk_read(&mut self, buf: &mut [u8], deadline: Instant) -> Result<usize, TargetError>;
    fn close(&mut self);
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
impl BulkTransport for super::usbfs::UsbfsHandle {
    fn max_packet_in(&self) -> u16 {
        super::usbfs::UsbfsHandle::max_packet_in(self)
    }
    fn max_packet_out(&self) -> u16 {
        super::usbfs::UsbfsHandle::max_packet_out(self)
    }
    fn bulk_write(&mut self, data: &[u8], deadline: Instant) -> Result<usize, TargetError> {
        super::usbfs::UsbfsHandle::bulk_write(self, data, deadline)
    }
    fn bulk_read(&mut self, buf: &mut [u8], deadline: Instant) -> Result<usize, TargetError> {
        super::usbfs::UsbfsHandle::bulk_read(self, buf, deadline)
    }
    fn close(&mut self) {
        super::usbfs::UsbfsHandle::close(self)
    }
}

/// 面向 J-Link 命令与 SWD 位流传输的会话封装。
pub struct JlinkDevice<T: BulkTransport> {
    transport: T,
    desynced: bool,
    pub caps: JlinkCapabilities,
    pub firmware_version: Option<String>,
    pub hw_version: Option<u32>,
    pub speed_info: Option<JlinkSpeedInfo>,
    pub max_mem_block_bytes: usize,
    pub max_swd_bits: usize,
    pub vtref_mv: u16,
    pub configured_speed_khz: u16,
}

impl<T: BulkTransport> JlinkDevice<T> {
    /// 按设计稿 v2.0 4.2 节顺序完成探针握手：
    /// `E8 -> 可选 ED -> VERSION / HW_VERSION / D4 / C0 -> 07 (VTref) -> C7 FF -> C7 01 -> 05 (初始速度)`。
    pub fn handshake(transport: T, timeout: Duration) -> Result<Self, TargetError> {
        let deadline = Instant::now() + timeout;
        let mut dev = Self {
            transport,
            desynced: false,
            caps: JlinkCapabilities::from_basic(0),
            firmware_version: None,
            hw_version: None,
            speed_info: None,
            max_mem_block_bytes: DEFAULT_FALLBACK_MAX_BLOCK_BYTES,
            max_swd_bits: max_swd_bits_for_out_budget(DEFAULT_FALLBACK_MAX_BLOCK_BYTES)?,
            vtref_mv: 0,
            configured_speed_khz: DEFAULT_SWD_SPEED_KHZ,
        };

        // 1. GET_CAPS (0xE8)
        let caps_bytes = dev.cmd_read(&[CMD_GET_CAPS], 4, deadline)?;
        let raw_basic = u32::from_le_bytes(caps_bytes.try_into().unwrap());
        let mut caps = JlinkCapabilities::from_basic(raw_basic);

        // 2. 可选 GET_CAPS_EX (0xED, bit 31)
        if caps.has(CAP_GET_CAPS_EX) {
            let ex_bytes = dev.cmd_read(&[CMD_GET_CAPS_EX], 32, deadline)?;
            let ex_arr: [u8; 32] = ex_bytes.try_into().unwrap();
            caps = JlinkCapabilities::with_ex(raw_basic, ex_arr)?;
        }
        dev.caps = caps;

        // 3. 必须支持 SELECT_IF (bit 17)，否则拒绝，绝不回退 JTAG
        if !dev.caps.has(CAP_SELECT_IF) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedInterface,
                format!(
                    "该 J-Link 不支持 SELECT_IF 能力（bit 17 未置位，caps={:#010x}），无法切换到 SWD 模式",
                    dev.caps.raw_basic
                ),
            ));
        }

        // 4. VERSION (0x01)
        dev.firmware_version = Some(dev.read_version_string(deadline)?);

        // 5. 可选 GET_HW_VERSION (0xF0, bit 1)
        if dev.caps.has(CAP_GET_HW_VERSION) {
            let hw = dev.cmd_read(&[CMD_GET_HW_VERSION], 4, deadline)?;
            dev.hw_version = Some(u32::from_le_bytes(hw.try_into().unwrap()));
        }

        // 6. 可选 GET_MAX_MEM_BLOCK (0xD4, bit 11 — 注意绝非 bit 10)
        let out_budget = if dev.caps.has(CAP_GET_MAX_BLOCK_SIZE) {
            let mb = dev.cmd_read(&[CMD_GET_MAX_MEM_BLOCK], 4, deadline)?;
            let reported = u32::from_le_bytes(mb.try_into().unwrap()) as usize;
            if reported < 6 {
                return Err(TargetError::new(
                    TargetErrorCode::InvalidCaps,
                    format!("J-Link 报告的 GET_MAX_MEM_BLOCK={reported} 过小"),
                ));
            }
            reported.min(HOST_MAX_CF_OUT_BYTES)
        } else {
            DEFAULT_FALLBACK_MAX_BLOCK_BYTES
        };
        dev.max_mem_block_bytes = out_budget;
        dev.max_swd_bits = max_swd_bits_for_out_budget(out_budget)?;

        // 7. 可选 GET_SPEEDS (0xC0, bit 9)
        if dev.caps.has(CAP_SPEED_INFO) {
            let sp = dev.cmd_read(&[CMD_GET_SPEEDS], 6, deadline)?;
            let base_freq_hz = u32::from_le_bytes([sp[0], sp[1], sp[2], sp[3]]);
            let min_div = u16::from_le_bytes([sp[4], sp[5]]);
            if base_freq_hz == 0 || min_div == 0 {
                return Err(TargetError::new(
                    TargetErrorCode::InvalidCaps,
                    format!("J-Link GET_SPEEDS 返回非法零值: base_freq={base_freq_hz}, min_div={min_div}"),
                ));
            }
            dev.speed_info = Some(JlinkSpeedInfo {
                base_freq_hz,
                min_div,
            });
        }

        // 8. GET_STATE (0x07) 检查 VTref
        let state = dev.cmd_read(&[CMD_GET_STATE], 8, deadline)?;
        dev.vtref_mv = u16::from_le_bytes([state[0], state[1]]);
        if dev.vtref_mv < DEFAULT_MIN_VTREF_MV {
            return Err(TargetError::new(
                TargetErrorCode::VrefOutOfRange,
                format!(
                    "目标板 VTref 电压过低: {} mV（要求 >= {DEFAULT_MIN_VTREF_MV} mV），请检查目标板上电与 SWD 接线",
                    dev.vtref_mv
                ),
            ));
        }

        // 9. SELECT_IF 查询支持掩码，核对 bit 1 (SWD)
        let if_mask_bytes = dev.cmd_read(&[CMD_SELECT_IF, SELECT_IF_QUERY], 4, deadline)?;
        let if_mask = u32::from_le_bytes(if_mask_bytes.try_into().unwrap());
        if (if_mask & (1 << SELECT_IF_SWD)) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedInterface,
                format!("J-Link 不支持 SWD 接口（SELECT_IF 支持掩码={if_mask:#010x}）"),
            ));
        }

        // 10. SELECT_IF 切换到 SWD
        let _prev_if = dev.cmd_read(&[CMD_SELECT_IF, SELECT_IF_SWD], 4, deadline)?;

        // 11. 初始识别阶段保守设速（不超过 1000 kHz 且不超过探针能力上限）
        let init_speed = dev.clamp_speed_khz(DEFAULT_SWD_SPEED_KHZ)?;
        dev.set_speed_khz(init_speed, deadline)?;

        Ok(dev)
    }

    /// 校验并裁剪目标 SWD 速度到探针支持范围（kHz）。
    pub fn clamp_speed_khz(&self, requested_khz: u16) -> Result<u16, TargetError> {
        if requested_khz == 0 || requested_khz == 0xFFFF {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                format!("非法 SWD 速度 {requested_khz} kHz（禁止 0 与 65535）"),
            ));
        }
        if let Some(info) = self.speed_info {
            let max_khz = info.max_speed_khz();
            if max_khz == 0 {
                return Err(TargetError::new(
                    TargetErrorCode::InvalidCaps,
                    "探针报告的最大 SWD 速度为 0",
                ));
            }
            let clamped = (requested_khz as u32).min(max_khz).min(u16::MAX as u32 - 1);
            return Ok(clamped.max(1) as u16);
        }
        Ok(requested_khz)
    }

    /// 设置 SWD 时钟频率（`0x05 LL HH`，无回复）。
    pub fn set_speed_khz(&mut self, speed_khz: u16, deadline: Instant) -> Result<(), TargetError> {
        if speed_khz == 0 || speed_khz == 0xFFFF {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                format!("非法 SWD 速度 {speed_khz} kHz"),
            ));
        }
        let le = speed_khz.to_le_bytes();
        self.write_all_strict(&[CMD_SET_SPEED, le[0], le[1]], deadline)?;
        self.configured_speed_khz = speed_khz;
        Ok(())
    }

    /// 重新查询目标电压状态（`0x07`）。
    pub fn read_vtref_mv(&mut self, deadline: Instant) -> Result<u16, TargetError> {
        let state = self.cmd_read(&[CMD_GET_STATE], 8, deadline)?;
        let mv = u16::from_le_bytes([state[0], state[1]]);
        self.vtref_mv = mv;
        Ok(mv)
    }

    /// 执行一次 `0xCF` SWD 位流传输，返回按 LSB-first 排列的采样字节（校验状态字节为 0）。
    pub fn swd_io(&mut self, stream: &SwdBitStream, deadline: Instant) -> Result<Vec<u8>, TargetError> {
        let bits = stream.len_bits();
        if bits == 0 || bits > self.max_swd_bits {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!(
                    "SWD 位流长度 {bits} 超出本次会话上限 {} bits",
                    self.max_swd_bits
                ),
            ));
        }
        let (req, expected_in) = stream.encode_cf()?;
        let resp = self.cmd_read(&req, expected_in, deadline)?;
        decode_swd_io_response(bits, &resp)
    }

    pub fn is_desynced(&self) -> bool {
        self.desynced
    }

    pub fn close(&mut self) {
        self.transport.close();
    }

    fn read_version_string(&mut self, deadline: Instant) -> Result<String, TargetError> {
        let len_bytes = self.cmd_read(&[CMD_GET_VERSION], 2, deadline)?;
        let len = u16::from_le_bytes([len_bytes[0], len_bytes[1]]) as usize;
        if len == 0 || len > MAX_VERSION_STRING_LEN {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("J-Link VERSION 字符串长度异常: {len}"),
            ));
        }
        let raw = self.read_exact_strict(len, deadline)?;
        let nul_end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let sanitized: String = String::from_utf8_lossy(&raw[..nul_end])
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        Ok(sanitized.trim().to_string())
    }

    fn cmd_read(
        &mut self,
        out: &[u8],
        expected_in: usize,
        deadline: Instant,
    ) -> Result<Vec<u8>, TargetError> {
        self.write_all_strict(out, deadline)?;
        self.read_exact_strict(expected_in, deadline)
    }

    /// 严格写出整条命令：一旦出现 OUT 短写，立即标失步并关闭，绝不续写或重放。
    fn write_all_strict(&mut self, out: &[u8], deadline: Instant) -> Result<(), TargetError> {
        if self.desynced {
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                "J-Link 传输层已失步，拒绝发送新命令",
            ));
        }
        match self.transport.bulk_write(out, deadline) {
            Ok(n) if n == out.len() => Ok(()),
            Ok(n) => {
                self.desynced = true;
                self.transport.close();
                Err(TargetError::new(
                    TargetErrorCode::OutcomeUnknown,
                    format!(
                        "J-Link USB OUT 短写: 期望 {} 字节，实际仅发送 {n} 字节（已标记失步并关闭句柄）",
                        out.len()
                    ),
                ))
            }
            Err(e) => {
                self.desynced = true;
                Err(e)
            }
        }
    }

    /// 在同一 deadline 内严格读取预期长度字节：
    /// - 预期长度恰好为 `max_packet_in` 整数倍时，按 probe-rs 做法为单次读缓冲预留 +1 字节空间，
    ///   但完成条件仍为 `expected`，若收到意外多余字节则立即报错失步；
    /// - 连续零字节读或超限直接报错失步。
    fn read_exact_strict(
        &mut self,
        expected: usize,
        deadline: Instant,
    ) -> Result<Vec<u8>, TargetError> {
        if self.desynced {
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                "J-Link 传输层已失步，拒绝读取响应",
            ));
        }
        let mps_in = (self.transport.max_packet_in() as usize).max(1);
        let mut collected = Vec::with_capacity(expected);
        let mut zero_reads = 0u8;

        while collected.len() < expected {
            let remaining = expected - collected.len();
            // 仅当剩余预期长度恰好为 IN MPS 整数倍时，额外分配 1 字节缓冲空间（不修改完成长度）
            let alloc_len = if remaining.is_multiple_of(mps_in) {
                remaining + 1
            } else {
                remaining
            };
            let mut tmp = vec![0u8; alloc_len];
            match self.transport.bulk_read(&mut tmp, deadline) {
                Ok(0) => {
                    zero_reads += 1;
                    if zero_reads >= 2 {
                        self.desynced = true;
                        return Err(TargetError::new(
                            TargetErrorCode::ProtocolError,
                            format!(
                                "J-Link USB IN 连续返回零长度包（已收 {}/{expected} 字节）",
                                collected.len()
                            ),
                        ));
                    }
                }
                Ok(n) if n > remaining => {
                    self.desynced = true;
                    return Err(TargetError::new(
                        TargetErrorCode::ProtocolError,
                        format!(
                            "J-Link USB IN 收到未预期的多余字节: 期望剩余 {remaining} 字节，实际收到 {n} 字节"
                        ),
                    ));
                }
                Ok(n) => {
                    zero_reads = 0;
                    collected.extend_from_slice(&tmp[..n]);
                }
                Err(e) => {
                    self.desynced = true;
                    return Err(e);
                }
            }
        }
        Ok(collected)
    }
}

/// 绑定了跨进程租约锁的实体 J-Link USB 探针会话（仅 Linux + `jlink-usb` 可用）。
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
pub struct JlinkProbeSession {
    pub probe: JlinkProbeInfo,
    pub device: JlinkDevice<super::usbfs::UsbfsHandle>,
    _lease: ProbeLease,
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
impl JlinkProbeSession {
    pub fn open(
        probe: &JlinkProbeInfo,
        lock_serial: bool,
        timeout: Duration,
    ) -> Result<Self, TargetError> {
        let lease = ProbeLease::acquire(probe, lock_serial)?;
        let handle = super::usbfs::UsbfsHandle::open(probe)?;
        let device = JlinkDevice::handshake(handle, timeout)?;
        Ok(Self {
            probe: probe.clone(),
            device,
            _lease: lease,
        })
    }

    pub fn into_parts(
        self,
    ) -> (
        JlinkProbeInfo,
        JlinkDevice<super::usbfs::UsbfsHandle>,
        ProbeLease,
    ) {
        (self.probe, self.device, self._lease)
    }
}

/// 非 Linux / 未启用 `jlink-usb` 时的占位类型。
#[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
pub struct JlinkProbeSession;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct MockTransport {
        mps_in: u16,
        mps_out: u16,
        writes: Vec<Vec<u8>>,
        reads: VecDeque<Result<Vec<u8>, TargetError>>,
        short_write_limit: Option<usize>,
        closed: bool,
    }

    impl MockTransport {
        fn new(reads: Vec<Vec<u8>>) -> Self {
            Self {
                mps_in: 64,
                mps_out: 64,
                writes: Vec::new(),
                reads: reads.into_iter().map(Ok).collect(),
                short_write_limit: None,
                closed: false,
            }
        }
    }

    impl BulkTransport for MockTransport {
        fn max_packet_in(&self) -> u16 {
            self.mps_in
        }
        fn max_packet_out(&self) -> u16 {
            self.mps_out
        }
        fn bulk_write(&mut self, data: &[u8], _deadline: Instant) -> Result<usize, TargetError> {
            self.writes.push(data.to_vec());
            if let Some(lim) = self.short_write_limit {
                return Ok(lim.min(data.len()));
            }
            Ok(data.len())
        }
        fn bulk_read(&mut self, buf: &mut [u8], _deadline: Instant) -> Result<usize, TargetError> {
            let next = self.reads.pop_front().unwrap_or_else(|| Ok(Vec::new()))?;
            let n = next.len().min(buf.len());
            buf[..n].copy_from_slice(&next[..n]);
            Ok(n)
        }
        fn close(&mut self) {
            self.closed = true;
        }
    }

    #[test]
    fn handshake_uses_bit11_not_bit10_and_validates_caps() {
        // 仅 bit 10 (ExecCode) + bit 17 (SELECT_IF) 置位，bit 11 (GetMaxBlockSize) 未置位 -> 不得发 0xD4
        let caps_only_bit10: u32 = (1 << 10) | (1 << CAP_SELECT_IF);
        let ver = b"J-Link Mock\0";
        let state = [0xE4u8, 0x0C, 0, 0, 0, 0, 0, 0]; // 3300 mV
        let mock = MockTransport::new(vec![
            caps_only_bit10.to_le_bytes().to_vec(),
            (ver.len() as u16).to_le_bytes().to_vec(),
            ver.to_vec(),
            state.to_vec(),
            (1u32 << SELECT_IF_SWD).to_le_bytes().to_vec(), // C7 FF
            0u32.to_le_bytes().to_vec(),                    // C7 01
        ]);
        let dev = JlinkDevice::handshake(mock, Duration::from_secs(2)).unwrap();
        assert_eq!(dev.max_mem_block_bytes, DEFAULT_FALLBACK_MAX_BLOCK_BYTES);
        assert_eq!(dev.vtref_mv, 3300);
        // 确认未发送 0xD4 命令
        assert!(!dev.transport.writes.iter().any(|w| w.first() == Some(&CMD_GET_MAX_MEM_BLOCK)));

        // bit 11 置位 -> 发送 0xD4 并按报告值与 HOST_MAX_CF_OUT_BYTES 取小
        let caps_bit11: u32 = (1 << CAP_GET_MAX_BLOCK_SIZE) | (1 << CAP_SELECT_IF);
        let mock2 = MockTransport::new(vec![
            caps_bit11.to_le_bytes().to_vec(),
            (ver.len() as u16).to_le_bytes().to_vec(),
            ver.to_vec(),
            2048u32.to_le_bytes().to_vec(), // 0xD4 -> 2048 B
            state.to_vec(),
            (1u32 << SELECT_IF_SWD).to_le_bytes().to_vec(),
            0u32.to_le_bytes().to_vec(),
        ]);
        let dev2 = JlinkDevice::handshake(mock2, Duration::from_secs(2)).unwrap();
        assert_eq!(dev2.max_mem_block_bytes, 2048);
        assert!(dev2.transport.writes.iter().any(|w| w.first() == Some(&CMD_GET_MAX_MEM_BLOCK)));
    }

    #[test]
    fn handshake_rejects_missing_select_if_zero_div_and_low_vtref() {
        // 缺 bit 17 -> UnsupportedInterface
        let m1 = MockTransport::new(vec![0u32.to_le_bytes().to_vec()]);
        assert_eq!(
            JlinkDevice::handshake(m1, Duration::from_secs(1)).err().unwrap().code,
            TargetErrorCode::UnsupportedInterface
        );

        // GET_CAPS 与 GET_CAPS_EX 矛盾 -> InvalidCaps
        let basic = (1u32 << CAP_SELECT_IF) | (1u32 << CAP_GET_CAPS_EX);
        let mut ex = [0u8; 32];
        ex[0..4].copy_from_slice(&(1u32 << CAP_GET_CAPS_EX).to_le_bytes()); // 少了 bit 17
        let m2 = MockTransport::new(vec![basic.to_le_bytes().to_vec(), ex.to_vec()]);
        assert_eq!(
            JlinkDevice::handshake(m2, Duration::from_secs(1)).err().unwrap().code,
            TargetErrorCode::InvalidCaps
        );

        // GET_SPEEDS min_div=0 -> InvalidCaps
        let caps_sp = (1u32 << CAP_SELECT_IF) | (1u32 << CAP_SPEED_INFO);
        let ver = b"Mock\0";
        let m3 = MockTransport::new(vec![
            caps_sp.to_le_bytes().to_vec(),
            (ver.len() as u16).to_le_bytes().to_vec(),
            ver.to_vec(),
            vec![0x00, 0x10, 0x00, 0x00, 0x00, 0x00], // min_div = 0
        ]);
        assert_eq!(
            JlinkDevice::handshake(m3, Duration::from_secs(1)).err().unwrap().code,
            TargetErrorCode::InvalidCaps
        );

        // VTref 低于 1200 mV -> VrefOutOfRange
        let caps_min = 1u32 << CAP_SELECT_IF;
        let m4 = MockTransport::new(vec![
            caps_min.to_le_bytes().to_vec(),
            (ver.len() as u16).to_le_bytes().to_vec(),
            ver.to_vec(),
            [0x00, 0x00, 0, 0, 0, 0, 0, 0].to_vec(), // 0 mV
        ]);
        assert_eq!(
            JlinkDevice::handshake(m4, Duration::from_secs(1)).err().unwrap().code,
            TargetErrorCode::VrefOutOfRange
        );
    }

    #[test]
    fn short_write_marks_desync_and_closes_transport() {
        let mut mock = MockTransport::new(vec![]);
        mock.short_write_limit = Some(1);
        let mut dev = JlinkDevice {
            transport: mock,
            desynced: false,
            caps: JlinkCapabilities::from_basic(0),
            firmware_version: None,
            hw_version: None,
            speed_info: None,
            max_mem_block_bytes: 1024,
            max_swd_bits: 4080,
            vtref_mv: 3300,
            configured_speed_khz: 1000,
        };
        let err = dev.set_speed_khz(1000, Instant::now() + Duration::from_secs(1)).unwrap_err();
        assert_eq!(err.code, TargetErrorCode::OutcomeUnknown);
        assert!(dev.is_desynced());
        assert!(dev.transport.closed);
    }
}
