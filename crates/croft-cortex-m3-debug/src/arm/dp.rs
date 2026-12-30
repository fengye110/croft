//! ADIv5 SWD Debug Port (DP) 控制、电源初始化、ORUNDETECT 与事务执行。

use std::time::{Duration, Instant};

use super::swd::{
    DecodedFrame, EncodedFrame, SWD_FRAME_BITS, SwdAck, SwdOp, TRAILING_IDLE_BITS,
    append_line_reset, append_swd_frame, append_swj_to_swd, decode_swd_frame,
};
use crate::{
    jlink::{
        command::{BulkTransport, JlinkDevice},
        stream::SwdBitStream,
    },
    target::{LinkHealth, TargetError, TargetErrorCode},
};

// DP 寄存器字节偏移
pub const DP_DPIDR: u8 = 0x00; // R
pub const DP_ABORT: u8 = 0x00; // W
pub const DP_CTRL_STAT: u8 = 0x04; // R/W
pub const DP_SELECT: u8 = 0x08; // W
pub const DP_RDBUFF: u8 = 0x0C; // R

// DP ABORT 清除位
pub const ABORT_DAPABORT: u32 = 1 << 0;
pub const ABORT_STKCMPCLR: u32 = 1 << 1;
pub const ABORT_STKERRCLR: u32 = 1 << 2;
pub const ABORT_WDERRCLR: u32 = 1 << 3;
pub const ABORT_ORUNERRCLR: u32 = 1 << 4;
pub const ABORT_CLEAR_ALL_STICKY: u32 =
    ABORT_STKCMPCLR | ABORT_STKERRCLR | ABORT_WDERRCLR | ABORT_ORUNERRCLR; // 0x1E

// DP CTRL/STAT 位定义
pub const CTRL_ORUNDETECT: u32 = 1 << 0;
pub const CTRL_STICKYORUN: u32 = 1 << 1;
pub const CTRL_STICKYERR: u32 = 1 << 5;
pub const CTRL_WDATAERR: u32 = 1 << 7;
pub const CTRL_CDBGPWRUPREQ: u32 = 1 << 28;
pub const CTRL_CDBGPWRUPACK: u32 = 1 << 29;
pub const CTRL_CSYSPWRUPREQ: u32 = 1 << 30;
pub const CTRL_CSYSPWRUPACK: u32 = 1 << 31;

const PWRUP_REQ_MASK: u32 = CTRL_CDBGPWRUPREQ | CTRL_CSYSPWRUPREQ; // 0x5000_0000
const PWRUP_ACK_MASK: u32 = CTRL_CDBGPWRUPACK | CTRL_CSYSPWRUPACK; // 0xA000_0000

/// 单笔 WAIT 最大重试次数（同时受总 deadline 限制）。
const MAX_WAIT_RETRIES: usize = 64;

/// 抽象 SWD 原始位流传输接口（实体探针走 `JlinkDevice`，测试可注入 Mock）。
pub trait SwdWire {
    fn max_swd_bits(&self) -> usize;
    fn swd_io(&mut self, stream: &SwdBitStream, deadline: Instant) -> Result<Vec<u8>, TargetError>;
    fn is_desynced(&self) -> bool;
}

impl<T: BulkTransport> SwdWire for JlinkDevice<T> {
    fn max_swd_bits(&self) -> usize {
        self.max_swd_bits
    }

    fn swd_io(&mut self, stream: &SwdBitStream, deadline: Instant) -> Result<Vec<u8>, TargetError> {
        JlinkDevice::swd_io(self, stream, deadline)
    }

    fn is_desynced(&self) -> bool {
        JlinkDevice::is_desynced(self)
    }
}

/// 批量流水线执行结果：显式区分全成功与中途失败点，绝不丢失确认前缀边界。
#[derive(Debug)]
pub struct BatchResult {
    pub frames: Vec<DecodedFrame>,
    /// 首个非 OK（或 parity 错误）帧索引；`None` 表示整批所有帧均 ACK=OK 且 parity 正确。
    pub first_error_index: Option<usize>,
}

/// ADIv5 SWD Debug Port 状态机。
pub struct SwdDp<W: SwdWire> {
    wire: W,
    dpidr: u32,
    select_cache: Option<u32>,
    orundetect_enabled: bool,
    health: LinkHealth,
}

impl<W: SwdWire> SwdDp<W> {
    pub fn new(wire: W) -> Self {
        Self {
            wire,
            dpidr: 0,
            select_cache: None,
            orundetect_enabled: false,
            health: LinkHealth::Healthy,
        }
    }

    pub fn wire(&self) -> &W {
        &self.wire
    }

    pub fn wire_mut(&mut self) -> &mut W {
        &mut self.wire
    }

    pub fn dpidr(&self) -> u32 {
        self.dpidr
    }

    pub fn health(&self) -> LinkHealth {
        if self.wire.is_desynced() {
            LinkHealth::Lost
        } else {
            self.health
        }
    }

    pub fn mark_health(&mut self, health: LinkHealth) {
        self.health = health;
        if health != LinkHealth::Healthy {
            self.invalidate_caches();
        }
    }

    pub fn invalidate_caches(&mut self) {
        self.select_cache = None;
    }

    /// 计算单次 `0xCF` 批量调用最多能容纳多少个 SWD 帧（含帧间与末尾空闲周期）。
    pub fn max_frames_per_batch_with_idle(&self, inter_frame_idle: usize) -> usize {
        let max_bits = self.wire.max_swd_bits();
        let stride = SWD_FRAME_BITS + inter_frame_idle;
        if max_bits <= stride + TRAILING_IDLE_BITS {
            return 1;
        }
        ((max_bits - TRAILING_IDLE_BITS) / stride).max(1)
    }

    pub fn max_frames_per_batch(&self) -> usize {
        self.max_frames_per_batch_with_idle(0)
    }

    /// 执行 SWJ-to-SWD 切换、读取 DPIDR、清除既有粘滞错误、请求调试/系统电源并启用 ORUNDETECT。
    pub fn connect_and_power_up(&mut self, deadline: Instant) -> Result<u32, TargetError> {
        self.invalidate_caches();
        self.orundetect_enabled = false;

        // 1. SWJ-to-SWD 切换 + 线路复位
        let mut init_stream = SwdBitStream::with_capacity_bits(160);
        append_swj_to_swd(&mut init_stream);
        self.wire.swd_io(&init_stream, deadline)?;

        // 2. 第一笔识别读 DPIDR（请求字节 0xA5）
        let dpidr = self.raw_dp_read_once(DP_DPIDR, deadline).map_err(|e| {
            TargetError::new(
                e.code,
                format!(
                    "读取 SWD DPIDR (0xA5) 失败: {}（请检查 SWDIO/SWCLK 接线、目标供电与复位状态）",
                    e.message
                ),
            )
        })?;
        if dpidr == 0 || dpidr == 0xFFFF_FFFF {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("读取到非法 DPIDR={dpidr:#010x}（线路悬空或未接入目标）"),
            ));
        }
        self.dpidr = dpidr;

        // 3. 首次有效识别后清除既有粘滞位（ABORT = 0x1E）
        self.write_abort(ABORT_CLEAR_ALL_STICKY, deadline)?;

        // 4. 复位 SELECT = 0（DPBANKSEL=0）
        self.write_select(0, deadline)?;

        // 5. 请求调试和系统电源（REQ = 0x5000_0000），轮询 ACK = 0xA000_0000
        self.dp_write(DP_CTRL_STAT, PWRUP_REQ_MASK, deadline)?;
        let mut powered = false;
        let mut last_cs = None;
        while Instant::now() < deadline {
            let cs = self.dp_read(DP_CTRL_STAT, deadline)?;
            last_cs = Some(cs);
            if (cs & PWRUP_ACK_MASK) == PWRUP_ACK_MASK && (cs & PWRUP_REQ_MASK) == PWRUP_REQ_MASK {
                powered = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if !powered {
            return Err(TargetError::new(
                TargetErrorCode::WaitTimeout,
                format!(
                    "等待 SWD 调试/系统上电确认 (CDBGPWRUPACK|CSYSPWRUPACK) 超时，最后 CTRL/STAT={last_cs:#x?} (dpidr={dpidr:#010x})"
                ),
            ));
        }

        // 6. 启用 ORUNDETECT（CTRL/STAT bit 0 = 1），使后续批处理在遇到 WAIT/FAULT 时具备确定的帧长与防乱序语义
        self.dp_write(DP_CTRL_STAT, PWRUP_REQ_MASK | CTRL_ORUNDETECT, deadline)?;
        let cs = self.dp_read(DP_CTRL_STAT, deadline)?;
        if (cs & CTRL_ORUNDETECT) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("无法启用 DP ORUNDETECT（回读 CTRL/STAT={cs:#010x}）"),
            ));
        }
        self.orundetect_enabled = true;
        self.health = LinkHealth::Healthy;
        Ok(dpidr)
    }

    /// 提速后重新验证 DPIDR 通信链路完整性。
    pub fn verify_dpidr(&mut self, deadline: Instant) -> Result<(), TargetError> {
        let cur = self.dp_read(DP_DPIDR, deadline)?;
        if cur != self.dpidr {
            self.mark_health(LinkHealth::NeedsResync);
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!(
                    "SWD 提速后 DPIDR 校验不符: 期望 {:#010x}，实际 {cur:#010x}",
                    self.dpidr
                ),
            ));
        }
        Ok(())
    }

    /// 写 DP ABORT 寄存器（按 ADIv5 规范 ABORT 永远不返回 WAIT/FAULT，除非线路失步）。
    pub fn write_abort(&mut self, flags: u32, deadline: Instant) -> Result<(), TargetError> {
        let f = self.send_single(
            SwdOp::Write {
                ap: false,
                addr: DP_ABORT,
                value: flags,
            },
            TRAILING_IDLE_BITS,
            deadline,
        )?;
        match f.ack {
            SwdAck::Ok => Ok(()),
            other => {
                self.mark_health(LinkHealth::NeedsResync);
                Err(TargetError::new(
                    TargetErrorCode::SwdFault,
                    format!("写 DP ABORT({flags:#04x}) 返回非 OK ACK: {other:?}"),
                ))
            }
        }
    }

    /// 设置 DP SELECT（带缓存，避免重复写入相同 bank）。
    pub fn write_select(&mut self, select: u32, deadline: Instant) -> Result<(), TargetError> {
        if self.select_cache == Some(select) {
            return Ok(());
        }
        self.dp_write(DP_SELECT, select, deadline)?;
        self.select_cache = Some(select);
        Ok(())
    }

    /// 读 DP 寄存器（带 WAIT 有界重试与 FAULT 诊断）。
    pub fn dp_read(&mut self, addr: u8, deadline: Instant) -> Result<u32, TargetError> {
        self.transfer_single_with_wait_retry(SwdOp::Read { ap: false, addr }, deadline)
    }

    /// 写 DP 寄存器（带 WAIT 有界重试与 FAULT 诊断）。
    pub fn dp_write(&mut self, addr: u8, value: u32, deadline: Instant) -> Result<(), TargetError> {
        let _ = self.transfer_single_with_wait_retry(
            SwdOp::Write {
                ap: false,
                addr,
                value,
            },
            deadline,
        )?;
        Ok(())
    }

    /// 读 AP 寄存器（带 WAIT 有界重试；注意 AP 读为 posted 流水线，单字读后需再读 `DP_RDBUFF`）。
    pub fn ap_read(
        &mut self,
        ap_sel: u8,
        reg_addr: u8,
        deadline: Instant,
    ) -> Result<u32, TargetError> {
        let select = ((ap_sel as u32) << 24) | ((reg_addr as u32) & 0xF0);
        self.write_select(select, deadline)?;
        self.transfer_single_with_wait_retry(
            SwdOp::Read {
                ap: true,
                addr: reg_addr & 0x0C,
            },
            deadline,
        )
    }

    /// 写 AP 寄存器（带 WAIT 有界重试）。
    pub fn ap_write(
        &mut self,
        ap_sel: u8,
        reg_addr: u8,
        value: u32,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        let select = ((ap_sel as u32) << 24) | ((reg_addr as u32) & 0xF0);
        self.write_select(select, deadline)?;
        let _ = self.transfer_single_with_wait_retry(
            SwdOp::Write {
                ap: true,
                addr: reg_addr & 0x0C,
                value,
            },
            deadline,
        )?;
        Ok(())
    }

    /// 读完成屏障：读 `DP_RDBUFF` 并按需确认 `CTRL/STAT` 无粘滞错误。
    pub fn read_rdbuff(&mut self, deadline: Instant) -> Result<u32, TargetError> {
        self.dp_read(DP_RDBUFF, deadline)
    }

    /// 检查并确保 DP 无粘滞错误（`STICKYERR | STICKYORUN | WDATAERR`）。
    pub fn check_sticky_ok(&mut self, deadline: Instant) -> Result<(), TargetError> {
        let cs = self.dp_read(DP_CTRL_STAT, deadline)?;
        let err_bits = cs & (CTRL_STICKYERR | CTRL_STICKYORUN | CTRL_WDATAERR);
        if err_bits != 0 {
            let _ = self.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
            self.invalidate_caches();
            return Err(TargetError::new(
                TargetErrorCode::SwdFault,
                format!("DP 检测到粘滞错误位: CTRL/STAT={cs:#010x} (err_mask={err_bits:#010x})"),
            ));
        }
        Ok(())
    }

    /// 将一组 SWD 帧打包成单次 `0xCF` 批量传输执行（要求已开启 `ORUNDETECT`）。
    ///
    /// `inter_frame_idle` 指定相邻两帧之间插入的低电平空闲周期数（普通 RAM 为 0，APB 外设为 8）。
    /// 返回每帧完整解码结果与首个错误帧索引；若出现错误不会擅自清错或重放，交由调用方按访问类别处理。
    pub fn execute_batch(
        &mut self,
        ops: &[SwdOp],
        inter_frame_idle: usize,
        deadline: Instant,
    ) -> Result<BatchResult, TargetError> {
        if ops.is_empty() {
            return Ok(BatchResult {
                frames: Vec::new(),
                first_error_index: None,
            });
        }
        let max_frames = self.max_frames_per_batch_with_idle(inter_frame_idle);
        if ops.len() > max_frames {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!(
                    "SWD 批量帧数 {} 超出单次 0xCF 上限 {max_frames}",
                    ops.len()
                ),
            ));
        }

        let total_bits = ops.len() * (SWD_FRAME_BITS + inter_frame_idle) + TRAILING_IDLE_BITS;
        let mut stream = SwdBitStream::with_capacity_bits(total_bits);
        let mut meta: Vec<EncodedFrame> = Vec::with_capacity(ops.len());
        for &op in ops {
            meta.push(append_swd_frame(&mut stream, op));
            if inter_frame_idle > 0 {
                stream.push_zeros(inter_frame_idle);
            }
        }
        stream.push_zeros(TRAILING_IDLE_BITS);

        let sampled = self.wire.swd_io(&stream, deadline).inspect_err(|_| {
            self.mark_health(LinkHealth::OutcomeUnknown);
        })?;

        let mut frames = Vec::with_capacity(ops.len());
        let mut first_error_index = None;
        for (idx, m) in meta.into_iter().enumerate() {
            let dec = decode_swd_frame(&sampled, m);
            if first_error_index.is_none() && (dec.ack != SwdAck::Ok || !dec.parity_ok) {
                first_error_index = Some(idx);
            }
            frames.push(dec);
        }

        Ok(BatchResult {
            frames,
            first_error_index,
        })
    }

    /// 清除 ORUN/STICKY 粘滞位并失效 SELECT 缓存（供受控恢复流程调用）。
    pub fn clear_sticky_after_error(&mut self, deadline: Instant) -> Result<u32, TargetError> {
        // 先读 CTRL/STAT 保留诊断证据（在 FAULT 下读 CTRL/STAT 仍有效）
        let cs = self.raw_dp_read_once(DP_CTRL_STAT, deadline).unwrap_or(0);
        self.write_abort(ABORT_CLEAR_ALL_STICKY, deadline)?;
        self.invalidate_caches();
        Ok(cs)
    }

    /// 执行 SWD 线路重同步并重新读取 DPIDR（仅用于确认失步恢复，不自动重放业务写）。
    pub fn line_resync(&mut self, deadline: Instant) -> Result<(), TargetError> {
        let mut s = SwdBitStream::with_capacity_bits(80);
        append_line_reset(&mut s);
        self.wire.swd_io(&s, deadline)?;
        let dpidr = self.raw_dp_read_once(DP_DPIDR, deadline)?;
        if self.dpidr != 0 && dpidr != self.dpidr {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("SWD 重同步后 DPIDR 不符: 期望 {:#010x}，实际 {dpidr:#010x}", self.dpidr),
            ));
        }
        self.write_abort(ABORT_CLEAR_ALL_STICKY, deadline)?;
        self.invalidate_caches();
        Ok(())
    }

    fn raw_dp_read_once(&mut self, addr: u8, deadline: Instant) -> Result<u32, TargetError> {
        let mut stream = SwdBitStream::with_capacity_bits(SWD_FRAME_BITS + TRAILING_IDLE_BITS);
        let frame = append_swd_frame(&mut stream, SwdOp::Read { ap: false, addr });
        stream.push_zeros(TRAILING_IDLE_BITS);
        let sampled = self.wire.swd_io(&stream, deadline).inspect_err(|_| {
            self.mark_health(LinkHealth::OutcomeUnknown);
        })?;
        let f = decode_swd_frame(&sampled, frame);
        match f.ack {
            SwdAck::Ok if f.parity_ok => Ok(f.data),
            SwdAck::Ok => Err(TargetError::new(
                TargetErrorCode::BadParity,
                format!(
                    "读 DP({addr:#04x}) 数据奇偶校验失败 (data={:#010x}, sampled={:02x?})",
                    f.data, sampled
                ),
            )),
            SwdAck::Wait => Err(TargetError::new(
                TargetErrorCode::WaitTimeout,
                format!("读 DP({addr:#04x}) 收到 WAIT (sampled={sampled:02x?})"),
            )),
            SwdAck::Fault => Err(TargetError::new(
                TargetErrorCode::SwdFault,
                format!("读 DP({addr:#04x}) 收到 FAULT (sampled={sampled:02x?})"),
            )),
            SwdAck::ProtocolError(raw) => Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("读 DP({addr:#04x}) 收到非法 ACK={raw:#05b} (sampled={sampled:02x?})"),
            )),
        }
    }

    fn send_single(
        &mut self,
        op: SwdOp,
        idle_bits: usize,
        deadline: Instant,
    ) -> Result<DecodedFrame, TargetError> {
        let mut stream = SwdBitStream::with_capacity_bits(SWD_FRAME_BITS + idle_bits);
        let frame = append_swd_frame(&mut stream, op);
        stream.push_zeros(idle_bits);
        let sampled = self.wire.swd_io(&stream, deadline).inspect_err(|_| {
            self.mark_health(LinkHealth::OutcomeUnknown);
        })?;
        Ok(decode_swd_frame(&sampled, frame))
    }

    fn transfer_single_with_wait_retry(
        &mut self,
        op: SwdOp,
        deadline: Instant,
    ) -> Result<u32, TargetError> {
        let mut idle_bits = TRAILING_IDLE_BITS;
        for attempt in 0..=MAX_WAIT_RETRIES {
            let f = self.send_single(op, idle_bits, deadline)?;
            match f.ack {
                SwdAck::Ok => {
                    if !f.parity_ok {
                        self.mark_health(LinkHealth::NeedsResync);
                        return Err(TargetError::new(
                            TargetErrorCode::BadParity,
                            format!("SWD 操作 {op:?} 读数据偶校验错误"),
                        ));
                    }
                    return Ok(f.data);
                }
                SwdAck::Wait => {
                    // 单笔操作收到 WAIT：目标明确拒绝接收该请求，可安全清 ORUNERRCLR 后退避重试
                    if self.orundetect_enabled {
                        self.write_abort(ABORT_ORUNERRCLR, deadline)?;
                    }
                    if attempt == MAX_WAIT_RETRIES || Instant::now() >= deadline {
                        return Err(TargetError::new(
                            TargetErrorCode::WaitTimeout,
                            format!("SWD 操作 {op:?} 连续 {attempt} 次 WAIT 超时"),
                        ));
                    }
                    // 逐步加大空闲周期并在后期小幅休眠
                    idle_bits = (idle_bits * 2).min(64);
                    if attempt >= 4 {
                        let sleep_us = (100u64 << (attempt - 4).min(6)).min(5_000);
                        std::thread::sleep(Duration::from_micros(sleep_us));
                    }
                }
                SwdAck::Fault => {
                    let cs = self.clear_sticky_after_error(deadline).unwrap_or(0);
                    return Err(TargetError::new(
                        TargetErrorCode::SwdFault,
                        format!(
                            "SWD 操作 {op:?} 返回 FAULT（已记录 CTRL/STAT={cs:#010x} 并清粘滞位，禁止盲重放）"
                        ),
                    ));
                }
                SwdAck::ProtocolError(raw) => {
                    self.mark_health(LinkHealth::NeedsResync);
                    return Err(TargetError::new(
                        TargetErrorCode::ProtocolError,
                        format!("SWD 操作 {op:?} 返回非法 ACK={raw:#05b}"),
                    ));
                }
            }
        }
        Err(TargetError::new(
            TargetErrorCode::WaitTimeout,
            format!("SWD 操作 {op:?} 超过最大 WAIT 重试次数"),
        ))
    }
}
