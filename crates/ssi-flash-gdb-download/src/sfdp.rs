//! JEDEC SFDP（Serial Flash Discoverable Parameters，JESD216）动态解析。
//!
//! 通过 `0x5A + 24-bit addr + 8 dummy clocks` 读取 SFDP Header 与 Basic Flash Parameter Table (BFPT)，
//! 自动提取芯片容量、1-1-2 两线读 / 1-1-4 四线读指令及 Dummy/Mode 时钟数、
//! 4K/32K/64K 擦除指令与 QE 使能位要求，用于兼容未收录在静态 ID 表中的国产替代料。

use crate::nor::{FlashOp, QeMethod};

/// 标准 SFDP 读指令。
pub const CMD_READ_SFDP: u8 = 0x5A;
/// SFDP Header 魔数 `"SFDP"`（小端 `0x50444653`）。
pub const SFDP_SIGNATURE: [u8; 4] = *b"SFDP";

/// 从 SFDP Basic Flash Parameter Table 解析出的核心能力。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SfdpInfo {
    pub major_rev: u8,
    pub minor_rev: u8,
    pub capacity_bytes: u64,
    pub read_1_1_2: Option<FlashOp>,
    pub read_1_1_4: Option<FlashOp>,
    pub erase_4k_cmd: Option<u8>,
    pub erase_32k_cmd: Option<u8>,
    pub erase_64k_cmd: Option<u8>,
    pub qe_method: Option<QeMethod>,
    /// 原始 SFDP Header 前 16 字节（含固定 `"SFDP"` 签名，可用作空片时的非平凡校准样本）。
    pub header_bytes: [u8; 16],
}

/// 解析 16 字节 SFDP Header，返回 `(major_rev, minor_rev, bfpt_offset, bfpt_dwords)`。
pub fn parse_sfdp_header(header: &[u8]) -> Option<(u8, u8, u32, usize)> {
    if header.len() < 16 || header[0..4] != SFDP_SIGNATURE {
        return None;
    }
    let minor_rev = header[4];
    let major_rev = header[5];
    // 第 0 个 Parameter Header 从字节 8 开始（JESD216 规定 Basic Flash Parameter Table ID = 0x00）
    let param_id_lsb = header[8];
    if param_id_lsb != 0x00 {
        return None;
    }
    let dword_len = header[11] as usize;
    if dword_len < 9 {
        return None;
    }
    let ptp = (header[12] as u32) | ((header[13] as u32) << 8) | ((header[14] as u32) << 16);
    Some((major_rev, minor_rev, ptp, dword_len.min(16)))
}

/// 解析 SFDP Basic Flash Parameter Table（BFPT，小端 DWORD 数组）。
pub fn parse_sfdp_bfpt(
    header: &[u8; 16],
    major_rev: u8,
    minor_rev: u8,
    bfpt_bytes: &[u8],
) -> Option<SfdpInfo> {
    if bfpt_bytes.len() < 9 * 4 {
        return None;
    }
    let dwords: Vec<u32> = bfpt_bytes
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();

    // DW2 (index 1): Flash Density（单位 bit）
    let dw2 = dwords[1];
    let capacity_bytes = if (dw2 & 0x8000_0000) == 0 {
        let bits = (dw2 as u64).checked_add(1)?;
        bits / 8
    } else {
        let exp = dw2 & 0x7FFF_FFFF;
        if exp < 3 || exp > 40 {
            return None;
        }
        1u64 << (exp - 3)
    };
    if capacity_bytes < 64 * 1024 || capacity_bytes > 256 * 1024 * 1024 {
        return None;
    }

    let dw1 = dwords[0];
    let dw3 = dwords[2];
    let dw4 = dwords[3];

    // JESD216 BFPT DW4 (index 3) 低 16 位描述 1-1-2 Fast Read（如 GD25WQ16E: 0x3B08）
    // DW1 bit 16 = 1-1-2 支持标志；仅采纳无 Mode Cycle 的 1-1-2 指令（防止误发 0xBB 进 XIP 模式）
    let read_1_1_2 = if (dw1 & (1 << 16)) != 0 {
        let op = ((dw4 >> 8) & 0xFF) as u8;
        let wait = (dw4 & 0x1F) as u8;
        let mode = ((dw4 >> 5) & 0x07) as u8;
        if op != 0 && op != 0xFF && op != 0xBB && mode == 0 {
            Some(FlashOp {
                opcode: op,
                cmd_lines: 1,
                addr_lines: 1,
                data_lines: 2,
                mode_cycles: mode,
                dummy_cycles: wait,
            })
        } else {
            None
        }
    } else {
        None
    };

    // JESD216 BFPT DW3 (index 2) 高 16 位描述 1-1-4 Fast Read（如 0x6B08）
    // DW1 bit 22 = 1-1-4 支持标志；仅采纳无 Mode Cycle 的 1-1-4 指令（防止误发 0xEB 进 XIP 模式）
    let read_1_1_4 = if (dw1 & (1 << 22)) != 0 {
        let op = ((dw3 >> 24) & 0xFF) as u8;
        let wait = ((dw3 >> 16) & 0x1F) as u8;
        let mode = ((dw3 >> 21) & 0x07) as u8;
        if op != 0 && op != 0xFF && op != 0xEB && mode == 0 {
            Some(FlashOp {
                opcode: op,
                cmd_lines: 1,
                addr_lines: 1,
                data_lines: 4,
                mode_cycles: mode,
                dummy_cycles: wait,
            })
        } else {
            None
        }
    } else {
        None
    };

    // DW8 & DW9 (index 7, 8): 4 组 Erase Type (size_exp, opcode)
    let mut erase_4k_cmd = None;
    let mut erase_32k_cmd = None;
    let mut erase_64k_cmd = None;
    for &dw in &[dwords[7], dwords[8]] {
        for shift in [0u32, 16u32] {
            let exp = ((dw >> shift) & 0xFF) as u8;
            let cmd = ((dw >> (shift + 8)) & 0xFF) as u8;
            if cmd == 0 || cmd == 0xFF {
                continue;
            }
            match exp {
                12 => erase_4k_cmd = Some(cmd),  // 2^12 = 4 KiB
                15 => erase_32k_cmd = Some(cmd), // 2^15 = 32 KiB
                16 => erase_64k_cmd = Some(cmd), // 2^16 = 64 KiB
                _ => {}
            }
        }
    }

    // DW15 (index 14, JESD216B): Quad Enable Requirements (bits 22..20)
    let qe_method = if dwords.len() >= 15 {
        let qer = (dwords[14] >> 20) & 0x7;
        match qer {
            0 => Some(QeMethod::NoneRequired),
            1 | 4 | 5 => Some(QeMethod::Sr2Bit1),
            2 => Some(QeMethod::Sr1Bit6),
            _ => None,
        }
    } else {
        None
    };

    Some(SfdpInfo {
        major_rev,
        minor_rev,
        capacity_bytes,
        read_1_1_2,
        read_1_1_4,
        erase_4k_cmd,
        erase_32k_cmd,
        erase_64k_cmd,
        qe_method,
        header_bytes: *header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_real_gd25wq16e_sfdp() {
        // 实板 GD25WQ16E 读出的真实 SFDP header 与核心 BFPT DWORD
        let hdr: [u8; 16] = [
            0x53, 0x46, 0x44, 0x50, 0x06, 0x01, 0x01, 0xFF,
            0x00, 0x06, 0x01, 0x10, 0x30, 0x00, 0x00, 0xFF,
        ];
        let (maj, min, ptp, dws) = parse_sfdp_header(&hdr).unwrap();
        assert_eq!((maj, min, ptp, dws), (1, 6, 0x30, 16));

        let mut bfpt_dw = [0u32; 16];
        bfpt_dw[0] = 0xFFF1_20E5; // DW1: supports 1-1-2 (bit16) & 1-1-4 (bit22)
        bfpt_dw[1] = 0x00FF_FFFF; // DW2: 16 Mbit = 2 MiB
        bfpt_dw[2] = 0x6B08_EB44; // DW3: 1-1-4 = 0x6B (8 dummy), 1-4-4 = 0xEB
        bfpt_dw[3] = 0xBB42_3B08; // DW4: 1-2-2 = 0xBB, 1-1-2 = 0x3B (8 dummy)
        bfpt_dw[7] = 0x520F_200C; // DW8: 4K=0x20, 32K=0x52
        bfpt_dw[8] = 0xFF00_D810; // DW9: 64K=0xD8
        bfpt_dw[14] = 0x0040_0000; // DW15: QER=4 -> Sr2Bit1
        let mut raw = Vec::with_capacity(64);
        for w in bfpt_dw {
            raw.extend_from_slice(&w.to_le_bytes());
        }

        let info = parse_sfdp_bfpt(&hdr, maj, min, &raw).unwrap();
        assert_eq!(info.capacity_bytes, 2 * 1024 * 1024);
        assert_eq!(info.read_1_1_2.unwrap().opcode, 0x3B);
        assert_eq!(info.read_1_1_2.unwrap().dummy_cycles, 8);
        assert_eq!(info.read_1_1_4.unwrap().opcode, 0x6B);
        assert_eq!(info.read_1_1_4.unwrap().dummy_cycles, 8);
        assert_eq!(info.erase_4k_cmd, Some(0x20));
        assert_eq!(info.erase_32k_cmd, Some(0x52));
        assert_eq!(info.erase_64k_cmd, Some(0xD8));
        assert_eq!(info.qe_method, Some(QeMethod::Sr2Bit1));

        // 非法魔数拒绝
        let bad = [0xFFu8; 16];
        assert!(parse_sfdp_header(&bad).is_none());
    }
}
