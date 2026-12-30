//! ARM ADIv5 SWD 物理帧编码与解码（单核 SWD，默认 turnaround=1，总帧长 46 周期）。
//!
//! - 物理总线总周期（Read 与 Write 严格对称，均为 46 周期）：
//!   - Request：0..8 (`dir=1`)
//!   - Read：`dir=0` 共 38 周期（8..46）
//!   - Write：`dir=0` 共 5 周期（8..13）+ `dir=1` 写数据 32 周期（13..45）+ `dir=1` 校验 1 周期（45）
//! - J-Link `0xCF` 采样边沿（下降沿采样目标在上升沿后立刻驱动的输出）：
//!   - ACK 落在 `start + 8..11`（3 bits LSB-first: OK=1, WAIT=2, FAULT=4）
//!   - Read Data 落在 `start + 11..43`（32 bits LSB-first）
//!   - Read Parity 落在 `start + 43`

use crate::jlink::stream::{SwdBitStream, extract_bit, extract_bits_u32};

/// 单笔完整 SWD 帧的时钟周期数（不含尾随空闲周期）。
pub const SWD_FRAME_BITS: usize = 46;
/// SWJ-DP 切换序列常量（JTAG -> SWD，LSB-first 传输 `0xE79E`）。
pub const JTAG_TO_SWD_SEQ: u16 = 0xE79E;
/// 线路复位高电平周期数（规范要求 >= 50，取 56）。
pub const LINE_RESET_HIGH_BITS: usize = 56;
/// 事务末尾推荐的最小低电平空闲周期数。
pub const TRAILING_IDLE_BITS: usize = 8;

/// SWD 3-bit ACK 响应（按 LSB-first 归一化）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwdAck {
    Ok,
    Wait,
    Fault,
    ProtocolError(u8),
}

impl SwdAck {
    pub const fn from_raw(raw: u8) -> Self {
        match raw & 0x7 {
            0b001 => Self::Ok,
            0b010 => Self::Wait,
            0b100 => Self::Fault,
            other => Self::ProtocolError(other),
        }
    }
}

/// 计算 32 位数据的偶校验位（1 的个数为奇数时返回 true）。
#[inline]
pub const fn parity_u32(val: u32) -> bool {
    (val.count_ones() & 1) != 0
}

/// 构造 SWD 8 位请求字节（LSB-first）。
///
/// 例如读 DP DPIDR (`ap=false, rnw=true, addr=0x00`) -> `0xA5`。
#[inline]
pub const fn build_swd_request(ap: bool, rnw: bool, reg_addr: u8) -> u8 {
    let ap_bit = ap as u8;
    let rnw_bit = rnw as u8;
    let a2 = (reg_addr >> 2) & 1;
    let a3 = (reg_addr >> 3) & 1;
    let parity = ap_bit ^ rnw_bit ^ a2 ^ a3;
    1u8 | (ap_bit << 1)
        | (rnw_bit << 2)
        | (a2 << 3)
        | (a3 << 4)
        | (parity << 5)
        | (1u8 << 7) // Stop=0 (bit6), Park=1 (bit7)
}

/// 向位流追加 JTAG-to-SWD 切换与线路复位序列：
/// 56 高 -> `0xE79E` (16 bit LSB-first) -> 56 高 -> 8 低空闲。
pub fn append_swj_to_swd(stream: &mut SwdBitStream) {
    stream.push_ones(LINE_RESET_HIGH_BITS);
    stream.push_out_bits(JTAG_TO_SWD_SEQ as u64, 16);
    stream.push_ones(LINE_RESET_HIGH_BITS);
    stream.push_zeros(TRAILING_IDLE_BITS);
}

/// 向位流追加纯 SWD 线路复位（56 高 + 8 低空闲）。
pub fn append_line_reset(stream: &mut SwdBitStream) {
    stream.push_ones(LINE_RESET_HIGH_BITS);
    stream.push_zeros(TRAILING_IDLE_BITS);
}

/// 单笔 SWD 操作描述（用于在位流中批量编码与对齐解码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwdOp {
    Read { ap: bool, addr: u8 },
    Write { ap: bool, addr: u8, value: u32 },
}

/// 记录单笔 SWD 帧在位流中的起始偏移与类型。
#[derive(Debug, Clone, Copy)]
pub struct EncodedFrame {
    pub op: SwdOp,
    pub start_bit: usize,
}

/// 单笔 SWD 帧的解码结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedFrame {
    pub ack: SwdAck,
    pub data: u32,
    pub parity_ok: bool,
}

/// 向位流追加一笔固定 46 周期的 SWD 读/写帧，返回帧偏移元数据。
pub fn append_swd_frame(stream: &mut SwdBitStream, op: SwdOp) -> EncodedFrame {
    let start_bit = stream.len_bits();
    match op {
        SwdOp::Read { ap, addr } => {
            let req = build_swd_request(ap, true, addr);
            // 0..8: Request (主机驱动)
            stream.push_out_bits(req as u64, 8);
            // 8..46: 1 Trn + 3 ACK + 32 Data + 1 Parity + 1 Trn = 38 周期释放采样
            stream.push_in_bits(1 + 3 + 32 + 1 + 1);
        }
        SwdOp::Write { ap, addr, value } => {
            let req = build_swd_request(ap, false, addr);
            let par = parity_u32(value);
            // 0..8: Request (主机驱动)
            stream.push_out_bits(req as u64, 8);
            // 8..13: 1 Trn + 3 ACK + 1 Trn = 5 周期释放
            stream.push_in_bits(1 + 3 + 1);
            // 13..45: 32-bit Write Data (主机驱动)
            stream.push_out_bits(value as u64, 32);
            // 45: Parity (主机驱动)
            stream.push_bit(true, par);
        }
    }
    debug_assert_eq!(stream.len_bits() - start_bit, SWD_FRAME_BITS);
    EncodedFrame { op, start_bit }
}

/// 从 `0xCF` 返回的采样字节中解码指定帧。
pub fn decode_swd_frame(sampled: &[u8], frame: EncodedFrame) -> DecodedFrame {
    let ack_raw = extract_bits_u32(sampled, frame.start_bit + 8, 3) as u8;
    let ack = SwdAck::from_raw(ack_raw);
    match frame.op {
        SwdOp::Read { .. } => {
            if ack == SwdAck::Ok {
                let data = extract_bits_u32(sampled, frame.start_bit + 11, 32);
                let par = extract_bit(sampled, frame.start_bit + 43);
                let parity_ok = par == parity_u32(data);
                DecodedFrame {
                    ack,
                    data,
                    parity_ok,
                }
            } else {
                // 非 OK 时绝不采信数据阶段
                DecodedFrame {
                    ack,
                    data: 0,
                    parity_ok: false,
                }
            }
        }
        SwdOp::Write { .. } => DecodedFrame {
            ack,
            data: 0,
            parity_ok: true,
        },
    }
}
