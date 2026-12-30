//! 内嵌 Cortex-M3 位置无关（PIC）RAM Flashloader 驱动。
//!
//! 原理：将 1704 字节的 Thumb-2 机器码写入芯片 eSRAM 末尾，主机将至多 64 KiB 镜像块
//! 批量写入 eSRAM，然后由目标 Cortex-M3 本地以 50 MHz 全速操作参数化 `DW_apb_ssi`
//! 完成页编程、高速回读与 IEEE 802.3 CRC32 校验。
//!
//! 严格遵守设计文档 v2.0 第 7.4 节回退契约：
//! - 仅在未触碰目标或明确判定不支持运行（例如模拟通道拒绝写寄存器）时才允许回退纯 MMIO；
//! - 取消、非预期停机（PC != `code_addr + 6`）、栈保护破坏、魔数不符或链路失联均直接报错中止。

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use croft_cortex_m3_debug::{AccessClass, FlashTarget, LinkHealth, RamStubExecResult, RamStubOverlap};

use crate::{DownloadError, chip::ChipConfig, ssi::SsiController};

/// 由 `src/stub/flash_stub.c` 编译生成的纯位置无关 Cortex-M3 Thumb-2 机器码。
const FLASH_STUB_BIN: &[u8] = include_bytes!("stub/flash_stub.bin");

/// 当前版本 `flash_stub.bin` 完成停机指令 `BKPT #0` (`0xBE00`) 相对入口的固定偏移（`0x2007F006`）。
const STUB_BKPT_OFFSET: u32 = 6;

const OP_NOP: u32 = 0;
const OP_PROGRAM: u32 = 1;
const OP_READ_TO_RAM: u32 = 2;
const OP_VERIFY_CRC32: u32 = 3;

const STUB_MAGIC: u32 = 0x5354_5542; // "STUB"
const STUB_RESERVED_TAIL: u32 = 4096;
const STUB_ARGS_TAIL_OFF: u32 = 1024;
const STUB_ARGS_BYTES: u32 = 40;
/// 栈保护哨兵字（置于参数块末尾，检测栈向下增长是否越界踩踏参数区）。
const STACK_GUARD_MAGIC: u32 = 0xA55A_3C96;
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

/// RAM Flashloader 探测状态分类。
#[derive(Debug)]
pub enum LoaderInitOutcome {
    Ready(RamFlashLoader),
    /// 未修改 Flash/SSI 状态且已确认不支持，安全回退到纯 MMIO。
    FallbackMmio(String),
}

/// 已加载到目标芯片 eSRAM 的 RAM Flashloader 句柄。
#[derive(Debug, Clone, Copy)]
pub struct RamFlashLoader {
    code_addr: u32,
    bkpt_addr: u32,
    args_addr: u32,
    guard_addr: u32,
    sp: u32,
    buf_addr: u32,
    /// 可选第二块等大独立 eSRAM 缓冲地址（用于 USB 乒乓双缓冲，物理不与 buf_addr/code/args/栈重叠）。
    buf2_addr: Option<u32>,
    buf_size: usize,
}

impl RamFlashLoader {
    /// 尝试在目标芯片 eSRAM 末尾部署并探测 RAM Flashloader。
    ///
    /// - 仅在 eSRAM 容量不足或目标在未触碰运行前即拒绝执行时返回 `Ok(None)` 安全回退；
    /// - 取消、非预期停机、魔数错误、栈保护破坏或链路错误一律向上报错，禁止静默降级。
    pub fn try_init(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        cancel: &AtomicBool,
    ) -> Result<Option<Self>, DownloadError> {
        match Self::try_init_classified(target, chip, cancel)? {
            LoaderInitOutcome::Ready(loader) => Ok(Some(loader)),
            LoaderInitOutcome::FallbackMmio(_) => Ok(None),
        }
    }

    pub fn try_init_classified(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        cancel: &AtomicBool,
    ) -> Result<LoaderInitOutcome, DownloadError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled {
                verified_bytes: 0,
                total_bytes: 0,
            });
        }
        if chip.esram_size < MIN_ESRAM_FOR_STUB {
            return Ok(LoaderInitOutcome::FallbackMmio(format!(
                "eSRAM 容量 {}B 小于最低要求 {MIN_ESRAM_FOR_STUB}B",
                chip.esram_size
            )));
        }

        // 核验内嵌机器码在预期偏移处确为 `BKPT #0` (0xBE00)
        let bkpt_off = STUB_BKPT_OFFSET as usize;
        if FLASH_STUB_BIN.len() < bkpt_off + 2
            || FLASH_STUB_BIN[bkpt_off..bkpt_off + 2] != [0x00, 0xBE]
        {
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: None,
                message: "内嵌 flash_stub.bin 校验失败: 入口+6 处不是预期的 BKPT #0 (0xBE00)".into(),
            });
        }

        let code_addr = chip
            .esram_base
            .checked_add(chip.esram_size - STUB_RESERVED_TAIL)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub code_addr 溢出".into()))?;
        let args_addr = chip
            .esram_base
            .checked_add(chip.esram_size - STUB_ARGS_TAIL_OFF)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub args_addr 溢出".into()))?;
        let sp = chip
            .esram_base
            .checked_add(chip.esram_size)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub sp 溢出".into()))?;
        let guard_addr = args_addr
            .checked_add(STUB_ARGS_BYTES)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub guard_addr 溢出".into()))?;
        let bkpt_addr = code_addr
            .checked_add(STUB_BKPT_OFFSET)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub bkpt_addr 溢出".into()))?;

        // 校验代码不越过参数块、SP 按 8 字节对齐且至少留出 256 字节栈空间
        let code_end = code_addr
            .checked_add(FLASH_STUB_BIN.len() as u32)
            .ok_or_else(|| DownloadError::InvalidArg("RAM stub code_end 溢出".into()))?;
        if code_end > args_addr || !sp.is_multiple_of(8) || guard_addr + 256 > sp {
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(code_addr),
                message: format!(
                    "RAM stub 布局越界: code=[{code_addr:#010x}..{code_end:#010x}), args={args_addr:#010x}, sp={sp:#010x}"
                ),
            });
        }

        let avail_ram = (chip.esram_size - STUB_RESERVED_TAIL) as usize;
        let buf_addr = chip.esram_base;
        let buf_size = avail_ram.min(MAX_DATA_BUF_SIZE);
        let buf2_addr = if avail_ram >= buf_size.saturating_mul(2) {
            buf_addr.checked_add(buf_size as u32)
        } else {
            None
        };

        // 1. 写入 stub 机器码、清零 NOP 参数并设置栈保护字
        if let Err(e) = target.write_mem_classed(code_addr, FLASH_STUB_BIN, AccessClass::Ram) {
            if target.link_health() == LinkHealth::Healthy {
                return Ok(LoaderInitOutcome::FallbackMmio(format!(
                    "写入 stub 机器码被拒绝: {e:#}"
                )));
            }
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(code_addr),
                message: format!("写入 RAM stub 机器码失败: {e:#}"),
            });
        }
        let nop_args = [OP_NOP, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        target
            .write_words_classed(args_addr, &nop_args, AccessClass::Ram)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(args_addr),
                message: format!("写入 RAM stub NOP 参数失败: {e:#}"),
            })?;
        target
            .write32(guard_addr, STACK_GUARD_MAGIC)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(guard_addr),
                message: format!("写入 RAM stub 栈保护字失败: {e:#}"),
            })?;

        // 回读验证已写入的 stub 机器码（USB 下执行全量回读，TCP 下校验入口头）
        let verify_len = if target.is_usb() {
            FLASH_STUB_BIN.len()
        } else {
            10
        };
        let readback = target
            .read_mem_classed(code_addr, verify_len, AccessClass::Ram)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(code_addr),
                message: format!("回读 RAM stub 机器码 ({verify_len}B) 失败: {e:#}"),
            })?;
        if readback.as_slice() != &FLASH_STUB_BIN[..verify_len] {
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(code_addr),
                message: format!("RAM stub 机器码回读验证不一致（校验 {verify_len} 字节）"),
            });
        }

        // 2. 执行 OP_NOP 探测，核验完成点 BKPT、r0==0、out0==STUB_MAGIC 与栈保护字
        let r0 = match target.exec_ram_stub_checked(
            code_addr,
            sp,
            args_addr,
            Some(bkpt_addr),
            Duration::from_secs(2),
            cancel,
        ) {
            Ok(RamStubExecResult::Completed(v)) => v,
            Ok(RamStubExecResult::UnsupportedBeforeTouch(reason)) => {
                return Ok(LoaderInitOutcome::FallbackMmio(reason));
            }
            Ok(RamStubExecResult::Cancelled(_)) => {
                return Err(DownloadError::Cancelled {
                    verified_bytes: 0,
                    total_bytes: 0,
                });
            }
            Err(e) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-stub-init",
                    addr: Some(code_addr),
                    message: format!("探测 RAM Flashloader 执行失败: {e:#}"),
                });
            }
        };

        let guard_after = target.read32(guard_addr).map_err(|e| DownloadError::Hardware {
            stage: "ram-stub-init",
            addr: Some(guard_addr),
            message: format!("回读 RAM stub 栈保护字失败: {e:#}"),
        })?;
        if guard_after != STACK_GUARD_MAGIC {
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(guard_addr),
                message: format!(
                    "RAM stub 栈保护字被破坏: 期望 {STACK_GUARD_MAGIC:#010x}，实际 {guard_after:#010x}"
                ),
            });
        }

        let magic = target
            .read32(args_addr.wrapping_add(32))
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(args_addr.wrapping_add(32)),
                message: format!("回读 RAM stub 魔数失败: {e:#}"),
            })?;
        if r0 != 0 || magic != STUB_MAGIC {
            return Err(DownloadError::Hardware {
                stage: "ram-stub-init",
                addr: Some(code_addr),
                message: format!(
                    "RAM stub OP_NOP 探测返回值异常: r0={r0:#x} (期望 0), out0={magic:#010x} (期望 {STUB_MAGIC:#010x})"
                ),
            });
        }

        Ok(LoaderInitOutcome::Ready(Self {
            code_addr,
            bkpt_addr,
            args_addr,
            guard_addr,
            sp,
            buf_addr,
            buf2_addr,
            buf_size,
        }))
    }

    pub const fn buf_size(&self) -> usize {
        self.buf_size
    }

    /// 返回主/副 eSRAM 缓冲区起始地址（副缓冲区仅当可用 eSRAM >= `2 * buf_size` 时存在）。
    pub const fn buf_addrs(&self) -> (u32, Option<u32>) {
        (self.buf_addr, self.buf2_addr)
    }

    /// 是否具备乒乓双缓冲条件。
    pub const fn supports_double_buffer(&self) -> bool {
        self.buf2_addr.is_some()
    }

    /// 将一批镜像数据写入指定 eSRAM 缓冲区（校验属于已分配的合法缓冲区且不越界）。
    pub fn write_buf(
        &self,
        target: &mut FlashTarget,
        buf_addr: u32,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        let valid_addr = buf_addr == self.buf_addr || self.buf2_addr == Some(buf_addr);
        if !valid_addr || data.len() > self.buf_size {
            return Err(DownloadError::Hardware {
                stage: "ram-write",
                addr: Some(buf_addr),
                message: format!(
                    "RAM 缓冲写入参数非法: buf={buf_addr:#010x}, len={} (上限 {})",
                    data.len(),
                    self.buf_size
                ),
            });
        }
        target
            .write_mem_classed(buf_addr, data, AccessClass::Ram)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-write",
                addr: Some(buf_addr),
                message: format!("批量写入 eSRAM ({}B) 失败: {e:#}", data.len()),
            })
    }

    /// 执行一次 `OP_PROGRAM` 将指定 `buf_addr` 内已装载的数据烧写进 Flash，
    /// 可选在目标 CPU 烧写期间并发将下一批数据预写至另一块独立缓冲区 `next_write`。
    #[allow(clippy::too_many_arguments)]
    pub fn program_buf_with_overlap(
        &self,
        target: &mut FlashTarget,
        ssi: &SsiController,
        buf_addr: u32,
        flash_addr: u32,
        len: usize,
        next_write: Option<(u32, &[u8])>,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        let valid_cur = buf_addr == self.buf_addr || self.buf2_addr == Some(buf_addr);
        if !valid_cur || len > self.buf_size {
            return Err(DownloadError::Hardware {
                stage: "ram-program",
                addr: Some(flash_addr),
                message: format!(
                    "RAM 编程缓冲参数非法: buf={buf_addr:#010x}, len={len} (上限 {})",
                    self.buf_size
                ),
            });
        }
        let overlap = if let Some((next_addr, next_data)) = next_write {
            let valid_next = next_addr == self.buf_addr || self.buf2_addr == Some(next_addr);
            if !valid_next || next_addr == buf_addr || next_data.len() > self.buf_size {
                return Err(DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(flash_addr),
                    message: format!(
                        "RAM 并发预写缓冲非法或与当前缓冲重叠: cur={buf_addr:#010x}, next={next_addr:#010x}, len={}",
                        next_data.len()
                    ),
                });
            }
            Some(RamStubOverlap::WriteRam {
                addr: next_addr,
                data: next_data,
            })
        } else {
            None
        };

        let (baudr_rw, mode_cfg, ctrl_cfg) = Self::pack_ssi_cfg(ssi);
        let args = [
            OP_PROGRAM,
            ssi.base(),
            buf_addr,
            flash_addr,
            len as u32,
            baudr_rw,
            mode_cfg,
            ctrl_cfg,
            0,
            0,
        ];
        target
            .write_words_classed(self.args_addr, &args, AccessClass::Ram)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-program",
                addr: Some(flash_addr),
                message: format!("写入 RAM stub 参数块失败: {e:#}"),
            })?;

        let r0 = match target.exec_ram_stub_with_overlap(
            self.code_addr,
            self.sp,
            self.args_addr,
            Some(self.bkpt_addr),
            overlap,
            Duration::from_secs(20),
            cancel,
        ) {
            Ok(RamStubExecResult::Completed(v)) => v,
            Ok(RamStubExecResult::Cancelled(_)) => {
                return Err(DownloadError::Cancelled {
                    verified_bytes: 0,
                    total_bytes: len as u64,
                });
            }
            Ok(RamStubExecResult::UnsupportedBeforeTouch(reason)) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(flash_addr),
                    message: format!("目标意外拒绝执行 RAM Flashloader: {reason}"),
                });
            }
            Err(e) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(flash_addr),
                    message: format!("执行 RAM Flashloader 编程失败: {e:#}"),
                });
            }
        };
        self.verify_stack_guard(target, "ram-program")?;
        if r0 != 0 {
            let diag = self.read_diag(target, "ram-program", flash_addr)?;
            return Err(DownloadError::Hardware {
                stage: "ram-program",
                addr: Some(flash_addr),
                message: format!(
                    "RAM Flashloader 编程返回错误码 {r0:#x} (SR={:#06x}, RISR={:#04x}, RXFLR={})",
                    (diag >> 16) & 0xFFFF,
                    (diag >> 8) & 0xFF,
                    diag & 0xFF
                ),
            });
        }
        Ok(())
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

    fn verify_stack_guard(
        &self,
        target: &mut FlashTarget,
        stage: &'static str,
    ) -> Result<(), DownloadError> {
        let val = target
            .read32(self.guard_addr)
            .map_err(|e| DownloadError::Hardware {
                stage,
                addr: Some(self.guard_addr),
                message: format!("读取 RAM stub 栈保护字失败: {e:#}"),
            })?;
        if val != STACK_GUARD_MAGIC {
            return Err(DownloadError::Hardware {
                stage,
                addr: Some(self.guard_addr),
                message: format!(
                    "RAM stub 运行期间疑似发生栈溢出: guard={val:#010x} (期望 {STACK_GUARD_MAGIC:#010x})"
                ),
            });
        }
        Ok(())
    }

    fn read_diag(
        &self,
        target: &mut FlashTarget,
        stage: &'static str,
        cur_addr: u32,
    ) -> Result<u32, DownloadError> {
        target
            .read32(self.args_addr.wrapping_add(36))
            .map_err(|e| DownloadError::Hardware {
                stage,
                addr: Some(cur_addr),
                message: format!("读取 RAM stub 诊断字 out1 失败: {e:#}"),
            })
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
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled {
                    verified_bytes: off as u64,
                    total_bytes: data.len() as u64,
                });
            }
            let chunk_len = (data.len() - off).min(self.buf_size);
            let cur_addr = start_addr + off as u32;
            let chunk = &data[off..off + chunk_len];

            // 若整批全为 0xFF，零写入直接跳过
            if chunk.iter().all(|&b| b == 0xFF) {
                off += chunk_len;
                continue;
            }

            target
                .write_mem_classed(self.buf_addr, chunk, AccessClass::Ram)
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
                .write_words_classed(self.args_addr, &args, AccessClass::Ram)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-program",
                    addr: Some(cur_addr),
                    message: format!("写入 RAM stub 参数块失败: {e:#}"),
                })?;

            let r0 = match target.exec_ram_stub_checked(
                self.code_addr,
                self.sp,
                self.args_addr,
                Some(self.bkpt_addr),
                Duration::from_secs(20),
                cancel,
            ) {
                Ok(RamStubExecResult::Completed(v)) => v,
                Ok(RamStubExecResult::Cancelled(_)) => {
                    return Err(DownloadError::Cancelled {
                        verified_bytes: off as u64,
                        total_bytes: data.len() as u64,
                    });
                }
                Ok(RamStubExecResult::UnsupportedBeforeTouch(reason)) => {
                    return Err(DownloadError::Hardware {
                        stage: "ram-program",
                        addr: Some(cur_addr),
                        message: format!("目标意外拒绝执行 RAM Flashloader: {reason}"),
                    });
                }
                Err(e) => {
                    return Err(DownloadError::Hardware {
                        stage: "ram-program",
                        addr: Some(cur_addr),
                        message: format!("执行 RAM Flashloader 编程失败: {e:#}"),
                    });
                }
            };
            self.verify_stack_guard(target, "ram-program")?;
            if r0 != 0 {
                let diag = self.read_diag(target, "ram-program", cur_addr)?;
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
    /// USB 后端且具备双缓冲时自动采用乒乓流水线：CPU 读取下一块 Flash 与主机回读上一块 RAM 并发重叠。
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
        if len == 0 {
            return Ok(out);
        }

        // 双缓冲乒乓加速路径（仅 USB 且多于 1 块时启用）
        if target.is_usb()
            && let Some(buf2) = self.buf2_addr
            && len > self.buf_size
        {
            let mut cur_buf = self.buf_addr;
            let mut other_buf = buf2;
            let mut off = 0usize;
            let first_len = (len - off).min(self.buf_size);

            // 第 1 块：由 CPU 从 Flash 读入 cur_buf
            self.run_read_stub(
                target,
                ssi.base(),
                cur_buf,
                start_addr,
                first_len,
                (baudr_rw, mode_cfg, ctrl_cfg),
                None,
                0,
                len,
                cancel,
            )?;
            let mut pending_buf = cur_buf;
            let mut pending_len = first_len;
            off += first_len;
            std::mem::swap(&mut cur_buf, &mut other_buf);

            // 中间块：CPU 读当前块到 cur_buf，同时主机经 AHB-AP 并发回读 pending_buf 中上一块数据
            while off < len {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Cancelled {
                        verified_bytes: out.len() as u64,
                        total_bytes: len as u64,
                    });
                }
                let chunk_len = (len - off).min(self.buf_size);
                let cur_addr = start_addr + off as u32;
                let mut part = Vec::new();
                self.run_read_stub(
                    target,
                    ssi.base(),
                    cur_buf,
                    cur_addr,
                    chunk_len,
                    (baudr_rw, mode_cfg, ctrl_cfg),
                    Some(RamStubOverlap::ReadRam {
                        addr: pending_buf,
                        len: pending_len,
                        out: &mut part,
                    }),
                    out.len(),
                    len,
                    cancel,
                )?;
                if part.len() != pending_len {
                    return Err(DownloadError::Hardware {
                        stage: "ram-read",
                        addr: Some(pending_buf),
                        message: format!(
                            "并发回读 eSRAM 字节数不完整: 期望 {pending_len}B，实际 {}B",
                            part.len()
                        ),
                    });
                }
                out.extend_from_slice(&part);
                pending_buf = cur_buf;
                pending_len = chunk_len;
                off += chunk_len;
                std::mem::swap(&mut cur_buf, &mut other_buf);
            }

            // 回读最后一块
            let last_part = target
                .read_mem_classed(pending_buf, pending_len, AccessClass::Ram)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(pending_buf),
                    message: format!("从 eSRAM 回读数据 ({pending_len}B) 失败: {e:#}"),
                })?;
            if last_part.len() != pending_len {
                return Err(DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(pending_buf),
                    message: format!(
                        "从 eSRAM 回读字节数不完整: 期望 {pending_len}B，实际 {}B",
                        last_part.len()
                    ),
                });
            }
            out.extend_from_slice(&last_part);
            return Ok(out);
        }

        let mut off = 0usize;
        while off < len {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled {
                    verified_bytes: off as u64,
                    total_bytes: len as u64,
                });
            }
            let chunk_len = (len - off).min(self.buf_size);
            let cur_addr = start_addr + off as u32;
            self.run_read_stub(
                target,
                ssi.base(),
                self.buf_addr,
                cur_addr,
                chunk_len,
                (baudr_rw, mode_cfg, ctrl_cfg),
                None,
                off,
                len,
                cancel,
            )?;

            let part = target
                .read_mem_classed(self.buf_addr, chunk_len, AccessClass::Ram)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(self.buf_addr),
                    message: format!("从 eSRAM 回读数据 ({chunk_len}B) 失败: {e:#}"),
                })?;
            if part.len() != chunk_len {
                return Err(DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(self.buf_addr),
                    message: format!(
                        "从 eSRAM 回读字节数不完整: 期望 {chunk_len}B，实际 {}B",
                        part.len()
                    ),
                });
            }
            out.extend_from_slice(&part);
            off += chunk_len;
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_read_stub(
        &self,
        target: &mut FlashTarget,
        ssi_base: u32,
        buf_addr: u32,
        flash_addr: u32,
        chunk_len: usize,
        cfg: (u32, u32, u32),
        overlap: Option<RamStubOverlap<'_>>,
        verified_so_far: usize,
        total_len: usize,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        let (baudr_rw, mode_cfg, ctrl_cfg) = cfg;
        let args = [
            OP_READ_TO_RAM,
            ssi_base,
            buf_addr,
            flash_addr,
            chunk_len as u32,
            baudr_rw,
            mode_cfg,
            ctrl_cfg,
            0,
            0,
        ];
        target
            .write_words_classed(self.args_addr, &args, AccessClass::Ram)
            .map_err(|e| DownloadError::Hardware {
                stage: "ram-read",
                addr: Some(flash_addr),
                message: format!("写入 RAM stub 读参数失败: {e:#}"),
            })?;

        let r0 = match target.exec_ram_stub_with_overlap(
            self.code_addr,
            self.sp,
            self.args_addr,
            Some(self.bkpt_addr),
            overlap,
            Duration::from_secs(10),
            cancel,
        ) {
            Ok(RamStubExecResult::Completed(v)) => v,
            Ok(RamStubExecResult::Cancelled(_)) => {
                return Err(DownloadError::Cancelled {
                    verified_bytes: verified_so_far as u64,
                    total_bytes: total_len as u64,
                });
            }
            Ok(RamStubExecResult::UnsupportedBeforeTouch(reason)) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(flash_addr),
                    message: format!("目标意外拒绝执行 RAM Flashloader: {reason}"),
                });
            }
            Err(e) => {
                return Err(DownloadError::Hardware {
                    stage: "ram-read",
                    addr: Some(flash_addr),
                    message: format!("执行 RAM Flashloader 读取失败: {e:#}"),
                });
            }
        };
        self.verify_stack_guard(target, "ram-read")?;
        if r0 != 0 {
            let diag = self.read_diag(target, "ram-read", flash_addr)?;
            return Err(DownloadError::Hardware {
                stage: "ram-read",
                addr: Some(flash_addr),
                message: format!(
                    "RAM Flashloader 读取返回错误码 {r0:#x} (SR={:#06x}, RISR={:#04x}, RXFLR={})",
                    (diag >> 16) & 0xFFFF,
                    (diag >> 8) & 0xFF,
                    diag & 0xFF
                ),
            });
        }
        Ok(())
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
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled {
                    verified_bytes: off as u64,
                    total_bytes: len as u64,
                });
            }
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
                .write_words_classed(self.args_addr, &args, AccessClass::Ram)
                .map_err(|e| DownloadError::Hardware {
                    stage: "ram-verify",
                    addr: Some(cur_addr),
                    message: format!("写入 RAM stub CRC32 参数失败: {e:#}"),
                })?;

            let r0 = match target.exec_ram_stub_checked(
                self.code_addr,
                self.sp,
                self.args_addr,
                Some(self.bkpt_addr),
                Duration::from_secs(15),
                cancel,
            ) {
                Ok(RamStubExecResult::Completed(v)) => v,
                Ok(RamStubExecResult::Cancelled(_)) => {
                    return Err(DownloadError::Cancelled {
                        verified_bytes: off as u64,
                        total_bytes: len as u64,
                    });
                }
                Ok(RamStubExecResult::UnsupportedBeforeTouch(reason)) => {
                    return Err(DownloadError::Hardware {
                        stage: "ram-verify",
                        addr: Some(cur_addr),
                        message: format!("目标意外拒绝执行 RAM Flashloader: {reason}"),
                    });
                }
                Err(e) => {
                    return Err(DownloadError::Hardware {
                        stage: "ram-verify",
                        addr: Some(cur_addr),
                        message: format!("执行 RAM Flashloader CRC32 校验失败: {e:#}"),
                    });
                }
            };
            self.verify_stack_guard(target, "ram-verify")?;
            if r0 != 0 {
                let diag = self.read_diag(target, "ram-verify", cur_addr)?;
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
        // 入口偏移 0 必须是 `cpsid i` (0xB672)，偏移 6 必须是 `bkpt #0` (0xBE00)
        assert_eq!(&FLASH_STUB_BIN[0..2], &[0x72, 0xB6]);
        assert_eq!(
            &FLASH_STUB_BIN[STUB_BKPT_OFFSET as usize..STUB_BKPT_OFFSET as usize + 2],
            &[0x00, 0xBE]
        );
    }

    #[test]
    fn double_buffer_layout_isolates_ping_pong_and_stub_tail() {
        // N20 512 KiB eSRAM: buf_a=0x2000_0000(64K), buf_b=0x2001_0000(64K), code=0x2007_F000
        let n20_avail = (512 * 1024 - STUB_RESERVED_TAIL) as usize;
        let buf_size = n20_avail.min(MAX_DATA_BUF_SIZE);
        assert_eq!(buf_size, 64 * 1024);
        assert!(n20_avail >= buf_size * 2);
        let buf_a = 0x2000_0000u32;
        let buf_b = buf_a + buf_size as u32;
        let code_addr = buf_a + (512 * 1024 - STUB_RESERVED_TAIL);
        assert!(buf_a + buf_size as u32 <= buf_b);
        assert!(buf_b + buf_size as u32 <= code_addr);

        // 小容量 64 KiB eSRAM: 可用 60 KiB < 2 * buf_size，安全退回单缓冲
        let small_avail = (64 * 1024 - STUB_RESERVED_TAIL) as usize;
        let small_buf_size = small_avail.min(MAX_DATA_BUF_SIZE);
        assert!(small_avail < small_buf_size * 2);
    }
}
