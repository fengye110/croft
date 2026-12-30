//! J-Link `0xCF` SWD 位流打包与解包（纯逻辑层，LSB-first）。
//!
//! 方向平面：`1` = 探针驱动 SWDIO，`0` = 释放 SWDIO 并采样。
//! 输入阶段的发送位与尾字节无效高位统一清零。

use crate::target::{TargetError, TargetErrorCode};

/// 单条 `0xCF` 命令支持的最大有效 SWCLK 周期数（16 位无符号上限）。
pub const MAX_CF_BITS: usize = 65_535;
/// J-Link SWD I/O 命令码（在 `SELECT_IF(SWD)` 之后使用）。
pub const CMD_HW_SWD_IO: u8 = 0xCF;

/// 按输出字节预算 `out_budget` 计算单条 `0xCF` 命令允许的最大有效位数 `Bmax`。
///
/// 公式：`Bmax = min(65535, 8 * floor((M - 4) / 2))`。`M < 6` 直接拒绝。
pub fn max_swd_bits_for_out_budget(out_budget: usize) -> Result<usize, TargetError> {
    if out_budget < 6 {
        return Err(TargetError::new(
            TargetErrorCode::InvalidCaps,
            format!("J-Link SWD OUT 字节预算过小: {out_budget}（最小 6 字节）"),
        ));
    }
    let max_plane_bytes = (out_budget - 4) / 2;
    let bits = max_plane_bytes.saturating_mul(8).min(MAX_CF_BITS);
    if bits == 0 {
        return Err(TargetError::new(
            TargetErrorCode::InvalidCaps,
            format!("J-Link SWD OUT 字节预算 {out_budget} 无法容纳任何有效位"),
        ));
    }
    Ok(bits)
}

/// LSB-first 的 SWD 位流构造器（分别维护方向平面和数据平面）。
#[derive(Debug, Clone, Default)]
pub struct SwdBitStream {
    bits: usize,
    dir: Vec<u8>,
    out: Vec<u8>,
}

impl SwdBitStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity_bits(bits: usize) -> Self {
        let bytes = bits.div_ceil(8);
        Self {
            bits: 0,
            dir: Vec::with_capacity(bytes),
            out: Vec::with_capacity(bytes),
        }
    }

    pub fn len_bits(&self) -> usize {
        self.bits
    }

    pub fn is_empty(&self) -> bool {
        self.bits == 0
    }

    /// 推送 1 位：若 `drive = true` 则驱动 SWDIO 为 `value`；若 `drive = false` 则释放并把发送位清零。
    #[inline]
    pub fn push_bit(&mut self, drive: bool, value: bool) {
        let byte_idx = self.bits >> 3;
        let bit_idx = self.bits & 7;
        if byte_idx == self.dir.len() {
            self.dir.push(0);
            self.out.push(0);
        }
        let mask = 1u8 << bit_idx;
        if drive {
            self.dir[byte_idx] |= mask;
            if value {
                self.out[byte_idx] |= mask;
            }
        }
        self.bits += 1;
    }

    /// 连续推送 `count` 位驱动输出（LSB-first，从 `val` 的低位开始）。
    pub fn push_out_bits(&mut self, mut val: u64, count: usize) {
        for _ in 0..count {
            self.push_bit(true, (val & 1) != 0);
            val >>= 1;
        }
    }

    /// 连续推送 `count` 位输入采样周期（释放 SWDIO，发送位为 0）。
    pub fn push_in_bits(&mut self, count: usize) {
        for _ in 0..count {
            self.push_bit(false, false);
        }
    }

    /// 连续推送 `count` 位高电平输出（常用于 SWD line reset）。
    pub fn push_ones(&mut self, count: usize) {
        for _ in 0..count {
            self.push_bit(true, true);
        }
    }

    /// 连续推送 `count` 位低电平输出（常用于 SWD 空闲周期）。
    pub fn push_zeros(&mut self, count: usize) {
        for _ in 0..count {
            self.push_bit(true, false);
        }
    }

    /// 编码为 `0xCF` OUT 报文，返回 `(request_bytes, expected_in_bytes)`。
    pub fn encode_cf(&self) -> Result<(Vec<u8>, usize), TargetError> {
        encode_swd_io_request(self.bits, &self.dir, &self.out)
    }
}

/// 将已构造的 `bits`、`dir`、`out` 编码为 `0xCF 0x00 <bits_lo> <bits_hi> <dir> <out>`。
///
/// 会强制校验 `1 <= bits <= 65535`，并将输入周期发送位及尾字节多余高位清零。
pub fn encode_swd_io_request(
    bits: usize,
    dir: &[u8],
    out: &[u8],
) -> Result<(Vec<u8>, usize), TargetError> {
    if bits == 0 || bits > MAX_CF_BITS {
        return Err(TargetError::new(
            TargetErrorCode::ProtocolError,
            format!("SWD 位流长度 {bits} 非法（有效范围 1..={MAX_CF_BITS}）"),
        ));
    }
    let plane_bytes = bits.div_ceil(8);
    if dir.len() != plane_bytes || out.len() != plane_bytes {
        return Err(TargetError::new(
            TargetErrorCode::ProtocolError,
            format!(
                "SWD 平面长度不匹配: bits={bits} 需 {plane_bytes} 字节，实际 dir={} out={}",
                dir.len(),
                out.len()
            ),
        ));
    }

    let mut req = Vec::with_capacity(4 + plane_bytes * 2);
    let bits_u16 = bits as u16;
    req.push(CMD_HW_SWD_IO);
    req.push(0x00);
    req.extend_from_slice(&bits_u16.to_le_bytes());

    let rem = bits & 7;
    let tail_mask: u8 = if rem == 0 { 0xFF } else { (1u8 << rem) - 1 };

    // 方向平面：尾字节无效高位清零
    for (i, &d) in dir.iter().enumerate() {
        let masked = if i + 1 == plane_bytes {
            d & tail_mask
        } else {
            d
        };
        req.push(masked);
    }

    // 数据平面：输入阶段（dir=0）发送位与尾字节无效高位全部清零
    for (i, (&d, &o)) in dir.iter().zip(out.iter()).enumerate() {
        let valid_dir = if i + 1 == plane_bytes {
            d & tail_mask
        } else {
            d
        };
        req.push(o & valid_dir);
    }

    // 响应长度 = N 字节采样数据 + 1 字节状态
    Ok((req, plane_bytes + 1))
}

/// 校验并解包 `0xCF` 响应（`N` 字节采样 + `1` 字节状态）。
///
/// 状态字节非零时立即报错，绝不向 SWD 解码器交付不可信采样数据。
pub fn decode_swd_io_response(bits: usize, resp: &[u8]) -> Result<Vec<u8>, TargetError> {
    if bits == 0 || bits > MAX_CF_BITS {
        return Err(TargetError::new(
            TargetErrorCode::ProtocolError,
            format!("解码 SWD 响应时位数 {bits} 非法"),
        ));
    }
    let plane_bytes = bits.div_ceil(8);
    let expected = plane_bytes + 1;
    if resp.len() != expected {
        return Err(TargetError::new(
            TargetErrorCode::ProtocolError,
            format!(
                "J-Link SWD 响应长度异常: 期望 {expected} 字节（{plane_bytes}B 数据 + 1B 状态），实际 {} 字节",
                resp.len()
            ),
        ));
    }
    let status = resp[plane_bytes];
    if status != 0 {
        return Err(TargetError::new(
            TargetErrorCode::ProtocolError,
            format!("J-Link SWD 0xCF 执行返回非零状态 {status:#04x}"),
        ));
    }
    let mut sampled = resp[..plane_bytes].to_vec();
    let rem = bits & 7;
    if rem != 0 {
        let tail_mask = (1u8 << rem) - 1;
        if let Some(last) = sampled.last_mut() {
            *last &= tail_mask;
        }
    }
    Ok(sampled)
}

/// 从 LSB-first 采样缓冲中提取 `[bit_offset, bit_offset + count)` 的无符号位值（`count <= 32`）。
#[inline]
pub fn extract_bits_u32(sampled: &[u8], bit_offset: usize, count: usize) -> u32 {
    debug_assert!(count <= 32);
    let mut val = 0u32;
    for i in 0..count {
        let pos = bit_offset + i;
        let byte = sampled[pos >> 3];
        let bit = (byte >> (pos & 7)) & 1;
        val |= (bit as u32) << i;
    }
    val
}

/// 从 LSB-first 采样缓冲中提取单比特。
#[inline]
pub fn extract_bit(sampled: &[u8], bit_offset: usize) -> bool {
    ((sampled[bit_offset >> 3] >> (bit_offset & 7)) & 1) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_doc_test_vectors_a_and_b() {
        // 测试向量 A：8 位纯输出 0xA5 -> OUT: CF 00 08 00 FF A5
        let mut a = SwdBitStream::new();
        a.push_out_bits(0xA5, 8);
        let (req_a, exp_in_a) = a.encode_cf().unwrap();
        assert_eq!(req_a, vec![0xCF, 0x00, 0x08, 0x00, 0xFF, 0xA5]);
        assert_eq!(exp_in_a, 2);
        let sampled_a = decode_swd_io_response(8, &[0x3C, 0x00]).unwrap();
        assert_eq!(sampled_a, vec![0x3C]);

        // 测试向量 B：9 位，前 8 位输出 0xA5，第 9 位输入 -> OUT: CF 00 09 00 FF 00 A5 00
        let mut b = SwdBitStream::new();
        b.push_out_bits(0xA5, 8);
        b.push_in_bits(1);
        let (req_b, exp_in_b) = b.encode_cf().unwrap();
        assert_eq!(req_b, vec![0xCF, 0x00, 0x09, 0x00, 0xFF, 0x00, 0xA5, 0x00]);
        assert_eq!(exp_in_b, 3);
        let sampled_b = decode_swd_io_response(9, &[0xAA, 0xFF, 0x00]).unwrap();
        // 尾字节无效高位必须被掩码清零，仅保留第 9 位
        assert_eq!(sampled_b, vec![0xAA, 0x01]);
        assert!(extract_bit(&sampled_b, 8));
    }

    #[test]
    fn swd_bit_limits_and_nonzero_status_rejected() {
        assert!(encode_swd_io_request(0, &[], &[]).is_err());
        assert!(encode_swd_io_request(65_536, &[0; 8192], &[0; 8192]).is_err());
        // 65535 位合法边界
        let (req, exp_in) = encode_swd_io_request(65_535, &[0xFF; 8192], &[0xFF; 8192]).unwrap();
        assert_eq!(req.len(), 4 + 8192 * 2);
        assert_eq!(exp_in, 8193);
        // 尾字节第 7 位被清零（65535 % 8 == 7 -> mask 0x7F）
        assert_eq!(req[4 + 8191], 0x7F);
        assert_eq!(req[4 + 8192 + 8191], 0x7F);

        // 非零状态字节直接报错，绝不向解码器交付
        assert!(decode_swd_io_response(8, &[0x00, 0x01]).is_err());
        // 预算计算：M < 6 拒绝，M = 1024 -> 4080 bits
        assert!(max_swd_bits_for_out_budget(5).is_err());
        assert_eq!(max_swd_bits_for_out_budget(6).unwrap(), 8);
        assert_eq!(max_swd_bits_for_out_budget(1024).unwrap(), 4080);
    }
}
