//! 内嵌 Cortex-M3 位置无关（PIC）RAM Flashloader 驱动。
//!
//! 原理：将仅 1280 字节的 Thumb-2 机器码写入芯片 eSRAM 末尾，主机通过大包二进制 `X`
//! 将 64 KiB 镜像块批量写入 eSRAM，然后由目标 Cortex-M3 本地以 50 MHz 全速操作参数化
//! `DW_apb_ssi` 完成页编程、高速回读与 IEEE 802.3 CRC32 校验，彻底消除每页 25 次 RSP 往返瓶颈。
//!
//! 若目标 GDB Server 不支持写寄存器或运行（例如只允许内存访问的模拟通道），自动返回
//! `Ok(None)` 无缝回退到纯主机侧 MMIO 模式。

use std::{
    sync::atomic::AtomicBool,
    time::Duration,
};

use croft_cortex_m3_debug::FlashTarget;

use crate::{DownloadError, chip::ChipConfig, ssi::SsiController};

/// 由 `src/stub/flash_stub.c` 编译生成的纯位置无关 Cortex-M3 Thumb-2 机器码。
const FLASH_STUB_BIN: &[u8] = include_bytes!("stub/flash_stub.bin");

const OP_NOP: u32 = 0;
const OP_PROGRAM: u32 = 1;
const OP_READ_TO_RAM: u32 = 2;
const OP_VERIFY_CRC32: u32 = 3;

const STUB_MAGIC: u32 = 0x5354_5542; // "STUB"
const STUB_RESERVED_TAIL: u32 = 4096;
const STUB_ARGS_TAIL_OFF: u32 = 1024;
const MIN_ESRAM_FOR_STUB: u32 = 16 * 1024;
const MAX_DATA_BUF_SIZE: usize = 64 * 1024;

/// 增量计算标准 IEEE 802.3 CRC32（与 `flash_stub.c::crc32_byte` 逐位一致）。
/// 初始值传 `0xFFFF_FFFF`，全部喂完后按位取反 `!crc` 得到最终 CRC32。
pub fn ieee_crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    crc
}

/// 已加载到目标芯片 eSRAM 的 RAM Flashloader 句柄。
#[derive(Debug, Clone, Copy)]
pub struct RamFlashLoader {
    code_addr: u32,
    args_addr: u32,
    sp: u32,
    buf_addr: u32,
    buf_size: usize,
}

impl RamFlashLoader {
    /// 尝试在目标芯片 eSRAM 末尾部署并探测 RAM Flashloader。
    ///
    /// - 目标不支持运行（或 eSRAM 不足 16 KiB）时返回 `Ok(None)`，由调用方透明回退纯 MMIO 模式。
    pub fn try_init(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>, DownloadError> {
        if chip.esram_size < MIN_ESRAM_FOR_STUB {
            return Ok(None);
        }
        let code_addr = chip
            .esram_base
            .wrapping_add(chip.esram_size - STUB_RESERVED_TAIL);
        let args_addr = chip
            .esram_base
            .wrapping_add(chip.esram_size - STUB_ARGS_TAIL_OFF);
        let sp = chip.esram_base.wrapping_add(chip.esram_size);
        let buf_addr = chip.esram_base;
        let buf_size = ((chip.esram_size - STUB_RESERVED_TAIL) as usize).min(MAX_DATA_BUF_SIZE);

        // 先试探测运行环境：把 stub 和 OP_NOP 参数写入 eSRAM
        if target.write_mem(code_addr, FLASH_STUB_BIN).is_err() {
            return Ok(None);
        }
        let nop_args = [
            OP_NOP, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        if target.write_words_burst(args_addr, &nop_args).is_err() {
            return Ok(None);
        }

        let ret = match target.exec_ram_stub(
            code_addr,
            sp,
            args_addr,
            Duration::from_secs(2),
            cancel,
        ) {
            Ok(Some(r0)) => r0,
            Ok(None) => return Ok(None),
            Err(_) if !target.is_lost() => return Ok(None),
            Err(e) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-stub-init",
                    addr: Some(code_addr),
                    message: format!("探测 RAM Flashloader 失败: {e:#}"),
                });
            }
        };
        if ret != 0 {
            return Ok(None);
        }
        let magic = target.read32(args_addr.wrapping_add(32)).unwrap_or(0);
        if magic != STUB_MAGIC {
            return Ok(None);
        }

        Ok(Some(Self {
            code_addr,
            args_addr,
            sp,
            buf_addr,
            buf_size,
        }))
    }

    pub const fn buf_size(&self) -> usize {
        self.buf_size
    }

    /// 构造通用参数字 `[baudr_rw, mode_cfg, ctrl_cfg]`，完整透传主机协商结果与参数化 `ssi_base`。
    fn pack_ssi_cfg(ssi: &SsiController) -> (u32, u32, u32) {
        let t = ssi.timing();
        let baudr_rw = (t.read_baudr & 0xFFFF) | ((t.write_baudr & 0xFFFF) << 16);
        let mode_cfg = (t.read_cmd as u32)
            | ((t.bus_lines as u32) << 8)
            | ((t.prog_cmd as u32) << 16)
            | ((t.prog_lines as u32) << 24);
        let tx_d = ssi.tx_depth().min(255);
        let rx_d = ssi.rx_depth().min(255);
        let ctrl_cfg = (t.read_wait_cycles as u32)
            | ((t.rx_sample_delay & 0xFF) << 8)
            | (tx_d << 16)
            | (rx_d << 24);
        (baudr_rw, mode_cfg, ctrl_cfg)
    }

    /// 使用目标 Cortex-M3 本地高速编程任意长度连续区间（已擦除，自动跳过全 `0xFF` 页）。
    pub fn program_region(
        &self,
        target: &mut FlashTarget,
        ssi: &SsiController,
        start_addr: u32,
        data: &[u8],
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        let (baudr_rw, mode_cfg, ctrl_cfg) = Self::pack_ssi_cfg(ssi);
        let mut off = 0usize;
        while off < data.len() {
            let chunk_len = (data.len() - off).min(self.buf_size);
            let cur_addr = start_addr + off as u32;
            let chunk = &data[off..off + chunk_len];

            // 若整批全为 0xFF，零写入直接跳过
            if chunk.iter().all(|&b| b == 0xFF) {
                off += chunk_len;
                continue;
            }

            target
                .write_mem(self.buf_addr, chunk)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-write",
                    addr: Some(self.buf_addr),
                    message: format!("批量写入 eSRAM ({chunk_len}B) 失败: {e:#}"),
                })?;

            let args = [
                OP_PROGRAM,
                ssi.base(),
                self.buf_addr,
                cur_addr,
                chunk_len as u32,
                baudr_rw,
                mode_cfg,
                ctrl_cfg,
                0,
                0,
            ];
            target
                .write_words_burst(self.args_addr, &args)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(cur_addr),
                    message: format!("写入 RAM stub 参数块失败: {e:#}"),
                })?;

            let timeout = Duration::from_secs(20);
            let r0 = target
                .exec_ram_stub(self.code_addr, self.sp, self.args_addr, timeout, cancel)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(cur_addr),
                    message: format!("执行 RAM Flashloader 编程失败: {e:#}"),
                })?
                .ok_or_else(|| DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(cur_addr),
                    message: "目标意外拒绝执行 RAM Flashloader".into(),
                })?;
            if r0 != 0 {
                let diag = target.read32(self.args_addr.wrapping_add(36)).unwrap_or(0);
                return Err(DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(cur_addr),
                    message: format!(
                        "RAM Flashloader 编程返回错误码 {r0:#x} (SR={:#06x}, RISR={:#04x}, RXFLR={})",
                        (diag >> 16) & 0xFFFF,
                        (diag >> 8) & 0xFF,
                        diag & 0xFF
                    ),
                });
            }
            off += chunk_len;
        }
        Ok(())
    }

    /// 使用目标 Cortex-M3 本地高速读取任意长度 Flash 数据到主机内存（用于 `--dump-flash` 与差异定位）。
    pub fn read_data(
        &self,
        target: &mut FlashTarget,
        ssi: &SsiController,
        start_addr: u32,
        len: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, DownloadError> {
        let (baudr_rw, mode_cfg, ctrl_cfg) = Self::pack_ssi_cfg(ssi);
        let mut out = Vec::with_capacity(len);
        let mut off = 0usize;
        while off < len {
            let chunk_len = (len - off).min(self.buf_size);
            let cur_addr = start_addr + off as u32;
            let args = [
                OP_READ_TO_RAM,
                ssi.base(),
                self.buf_addr,
                cur_addr,
                chunk_len as u32,
                baudr_rw,
                mode_cfg,
                ctrl_cfg,
                0,
                0,
            ];
            target
                .write_words_burst(self.args_addr, &args)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(cur_addr),
                    message: format!("写入 RAM stub 读参数失败: {e:#}"),
                })?;

            let r0 = target
                .exec_ram_stub(
                    self.code_addr,
                    self.sp,
                    self.args_addr,
                    Duration::from_secs(10),
                    cancel,
                )
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(cur_addr),
                    message: format!("执行 RAM Flashloader 读取失败: {e:#}"),
                })?
                .ok_or_else(|| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(cur_addr),
                    message: "目标意外拒绝执行 RAM Flashloader".into(),
                })?;
            if r0 != 0 {
                let diag = target.read32(self.args_addr.wrapping_add(36)).unwrap_or(0);
                return Err(DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(cur_addr),
                    message: format!(
                        "RAM Flashloader 读取返回错误码 {r0:#x} (SR={:#06x}, RISR={:#04x}, RXFLR={})",
                        (diag >> 16) & 0xFFFF,
                        (diag >> 8) & 0xFF,
                        diag & 0xFF
                    ),
                });
            }

            let part = target
                .read_mem(self.buf_addr, chunk_len)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(self.buf_addr),
                    message: format!("从 eSRAM 回读数据 ({chunk_len}B) 失败: {e:#}"),
                })?;
            out.extend_from_slice(&part);
            off += chunk_len;
        }
        Ok(out)
    }

    /// 使用目标 Cortex-M3 本地全速读取整段 Flash 并计算标准 IEEE 802.3 CRC32（无需把数据回传到主机）。
    pub fn verify_crc32(
        &self,
        target: &mut FlashTarget,
        ssi: &SsiController,
        start_addr: u32,
        len: usize,
        cancel: &AtomicBool,
    ) -> Result<u32, DownloadError> {
        let (baudr_rw, mode_cfg, ctrl_cfg) = Self::pack_ssi_cfg(ssi);
        let mut crc = 0xFFFF_FFFFu32;
        let mut off = 0usize;
        // 每次最多校验 256 KiB，兼顾零回传开销与中途取消响应
        const CRC_SLICE: usize = 256 * 1024;
        while off < len {
            let chunk_len = (len - off).min(CRC_SLICE);
            let cur_addr = start_addr + off as u32;
            let args = [
                OP_VERIFY_CRC32,
                ssi.base(),
                0,
                cur_addr,
                chunk_len as u32,
                baudr_rw,
                mode_cfg,
                ctrl_cfg,
                crc,
                0,
            ];
            target
                .write_words_burst(self.args_addr, &args)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: format!("写入 RAM stub CRC32 参数失败: {e:#}"),
                })?;

            let r0 = target
                .exec_ram_stub(
                    self.code_addr,
                    self.sp,
                    self.args_addr,
                    Duration::from_secs(15),
                    cancel,
                )
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: format!("执行 RAM Flashloader CRC32 校验失败: {e:#}"),
                })?
                .ok_or_else(|| DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: "目标意外拒绝执行 RAM Flashloader".into(),
                })?;
            if r0 != 0 {
                let diag = target.read32(self.args_addr.wrapping_add(36)).unwrap_or(0);
                return Err(DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: format!(
                        "RAM Flashloader CRC32 返回错误码 {r0:#x} (SR={:#06x}, RISR={:#04x}, RXFLR={})",
                        (diag >> 16) & 0xFFFF,
                        (diag >> 8) & 0xFF,
                        diag & 0xFF
                    ),
                });
            }
            crc = target
                .read32(self.args_addr.wrapping_add(32))
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: format!("读取 RAM stub CRC32 输出失败: {e:#}"),
                })?;
            off += chunk_len;
        }
        Ok(!crc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ieee_crc32_matches_standard_test_vector() {
        let full = !ieee_crc32_update(0xFFFF_FFFF, b"123456789");
        assert_eq!(full, 0xCBF4_3926);

        let part1 = ieee_crc32_update(0xFFFF_FFFF, b"1234");
        let part2 = ieee_crc32_update(part1, b"56789");
        assert_eq!(!part2, 0xCBF4_3926);
    }

    #[test]
    fn flash_stub_binary_is_nonempty_and_word_aligned() {
        assert!(!FLASH_STUB_BIN.is_empty());
        assert_eq!(FLASH_STUB_BIN.len() % 4, 0);
        // 入口偏移 0 必须是 `cpsid i` (0xB672)
        assert_eq!(&FLASH_STUB_BIN[0..2], &[0x72, 0xB6]);
    }
}
