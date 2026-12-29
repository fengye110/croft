//! 基址无关的 DW_apb_ssi 驱动（参考 `spiburn/src/ssi.c`）。
//!
//! 构造时接收来自 `ChipConfig`（或 `--ssi-base` 覆盖）的 `ssi_base`，
//! 内部全部寄存器访问按 `ssi_base + offset` 计算，不写死任何芯片绝对地址。

use std::time::{Duration, Instant};

use croft_cortex_m3_debug::FlashTarget;

use crate::{
    DownloadError,
    chip::{ChipConfig, ensure_clk_gate_on, pulse_reset},
};

// DW_apb_ssi 寄存器相对 `ssi_base` 偏移
const CTRLR0_OFF: u32 = 0x00;
const CTRLR1_OFF: u32 = 0x04;
const SSIENR_OFF: u32 = 0x08;
const SER_OFF: u32 = 0x10;
const BAUDR_OFF: u32 = 0x14;
const TXFTLR_OFF: u32 = 0x18;
const RXFTLR_OFF: u32 = 0x1C;
const TXFLR_OFF: u32 = 0x20;
const RXFLR_OFF: u32 = 0x24;
const SR_OFF: u32 = 0x28;
const IMR_OFF: u32 = 0x2C;
const RISR_OFF: u32 = 0x34;
const ICR_OFF: u32 = 0x48;
const DMACR_OFF: u32 = 0x4C;
const DMATDLR_OFF: u32 = 0x50;
const DMARDLR_OFF: u32 = 0x54;
const SSI_VERSION_OFF: u32 = 0x5C;
const DR_OFF: u32 = 0x60;
const RX_SAMPLE_DLY_OFF: u32 = 0xF0;
const SPI_CTRLR0_OFF: u32 = 0xF4;

// SR 状态位
const SR_BUSY: u32 = 1 << 0;
const SR_TFE: u32 = 1 << 2;
const SR_DCOL: u32 = 1 << 6;

// RISR 原始中断错误位（Synopsys DW_apb_ssi v4.01a：bit0=TXEIS, bit1=TXOIS, bit2=RXUIS, bit3=RXOIS, bit4=RXFIS, bit5=MSTIS）
const RISR_TXOI: u32 = 1 << 1;
const RISR_RXUI: u32 = 1 << 2;
const RISR_RXOI: u32 = 1 << 3;
const RISR_MSTI: u32 = 1 << 5;

// SPI_CTRLR0 地址长度编码（参考 `spiburn/src/ssi.c`）
const SSI_ADDR_0_BITS: u32 = 0b0000;
const SSI_ADDR_24_BITS: u32 = 0b0110;

// 传输频率目标（与 `spiburn/src/ssi.c` 一致）
pub const FREQ_INIT_HZ: u32 = 7_000_000;
pub const FREQ_WRITE_HZ: u32 = 5_000_000;
pub const FREQ_READ_HZ: u32 = 25_000_000;
const FLASH_MAX_FREQ_HZ: u32 = 25_000_000;

/// 事务所需最小 FIFO 深度（见设计稿第 3.4.1 节）。
const MIN_TX_FIFO_DEPTH: u32 = 5;
const MIN_RX_FIFO_DEPTH: u32 = 3;

/// 等待 SSI 空闲或单笔 FIFO 事务完成的超时上限。
const SSI_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

/// 计算不超目标频率且不超 25 MHz 的最小合法偶数分频系数（`2..=65534`）。
pub fn calc_baudr(apb_clk_hz: u32, target_hz: u32) -> Result<u32, DownloadError> {
    let limit = target_hz.min(FLASH_MAX_FREQ_HZ);
    if apb_clk_hz == 0 || limit == 0 {
        return Err(DownloadError::Hardware {
            stage: "ssi-clock",
            addr: None,
            message: format!("SSI 分频参数非法: apb_clk_hz={apb_clk_hz}, target_hz={target_hz}"),
        });
    }
    let mut div = apb_clk_hz.div_ceil(limit).max(2);
    if !div.is_multiple_of(2) {
        div = div.saturating_add(1);
    }
    if div > 65_534 {
        return Err(DownloadError::Hardware {
            stage: "ssi-clock",
            addr: None,
            message: format!(
                "SSI 分频系数超出硬件上限 65534: apb={apb_clk_hz}, target={target_hz}, div={div}"
            ),
        });
    }
    Ok(div)
}

/// 基址无关的 DW_apb_ssi 控制器。
#[derive(Debug, Clone)]
pub struct SsiController {
    base: u32,
    apb_clk_hz: u32,
    tx_depth: u32,
    rx_depth: u32,
    version: u32,
    current_baudr: u32,
}

impl SsiController {
    /// 复位、检查版本、动态探测 TX/RX FIFO 深度并初始化 SSI 控制器。
    pub fn init(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        apb_clk_hz: u32,
    ) -> Result<Self, DownloadError> {
        let base = chip.ssi_base;

        if let Some(gate) = chip.ssi_clk_gate {
            ensure_clk_gate_on(target, chip.sysctl_base, gate, "SSI")?;
        }

        // 1. 先停用控制器再执行外设复位，复位后再次确认 SSIENR=0、SER=0。
        Self::w32(target, base, SSIENR_OFF, 0, "SSIENR")?;
        if let Some(reset) = chip.ssi_reset {
            pulse_reset(target, chip.sysctl_base, reset)?;
        }
        Self::w32(target, base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(target, base, SER_OFF, 0, "SER")?;

        // 2. 版本检查（DW_apb_ssi v4.xx 高字节为 ASCII '4'）。
        let version = Self::r32(target, base, SSI_VERSION_OFF, "SSI_VERSION")?;
        if (version >> 24) != (b'4' as u32) {
            return Err(DownloadError::Hardware {
                stage: "ssi-init",
                addr: Some(base.wrapping_add(SSI_VERSION_OFF)),
                message: format!(
                    "SSI 版本校验失败 (ssi_base={base:#010x}): SSI_VERSION={version:#010x}，期望高字节为 '4'(0x34)"
                ),
            });
        }

        // 3. 关闭 IRQ 与 DMA，清理旧中断和默认寄存器。
        Self::w32(target, base, CTRLR0_OFF, 0x0007_0000, "CTRLR0")?;
        Self::w32(target, base, CTRLR1_OFF, 0, "CTRLR1")?;
        Self::w32(target, base, IMR_OFF, 0, "IMR")?;
        Self::w32(target, base, DMACR_OFF, 0, "DMACR")?;
        Self::w32(target, base, DMATDLR_OFF, 0, "DMATDLR")?;
        Self::w32(target, base, DMARDLR_OFF, 0, "DMARDLR")?;
        Self::w32(target, base, RX_SAMPLE_DLY_OFF, 0, "RX_SAMPLE_DLY")?;
        Self::w32(target, base, SPI_CTRLR0_OFF, 0x0000_0200, "SPI_CTRLR0")?;
        let _ = Self::r32(target, base, ICR_OFF, "ICR")?;

        // 4. 独立动态探测 TX / RX FIFO 深度（严禁回退到固定值）。
        let tx_depth = Self::probe_fifo_depth(target, base, TXFTLR_OFF, "TXFTLR")?;
        let rx_depth = Self::probe_fifo_depth(target, base, RXFTLR_OFF, "RXFTLR")?;

        if tx_depth < MIN_TX_FIFO_DEPTH {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(base.wrapping_add(TXFTLR_OFF)),
                message: format!(
                    "实测 TX FIFO 深度不足: tx_depth={tx_depth}，至少需要 {MIN_TX_FIFO_DEPTH}"
                ),
            });
        }
        if rx_depth < MIN_RX_FIFO_DEPTH {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(base.wrapping_add(RXFTLR_OFF)),
                message: format!(
                    "实测 RX FIFO 深度不足: rx_depth={rx_depth}，至少需要 {MIN_RX_FIFO_DEPTH}"
                ),
            });
        }

        // 5. 设置初始化分频、清空 RX FIFO，恢复并读回确认 TXFTLR=0、RXFTLR=rx_depth-1。
        let init_baudr = calc_baudr(apb_clk_hz, FREQ_INIT_HZ)?;
        Self::w32(target, base, BAUDR_OFF, init_baudr, "BAUDR")?;
        Self::clear_rx_fifo(target, base, rx_depth)?;

        let expected_rxftlr = rx_depth - 1;
        Self::w32(target, base, RXFTLR_OFF, expected_rxftlr, "RXFTLR")?;
        let got_rxftlr = Self::r32(target, base, RXFTLR_OFF, "RXFTLR")?;
        if got_rxftlr != expected_rxftlr {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(base.wrapping_add(RXFTLR_OFF)),
                message: format!(
                    "恢复 RXFTLR 失败: 写入 {expected_rxftlr}，读回 {got_rxftlr}"
                ),
            });
        }

        Self::w32(target, base, TXFTLR_OFF, 0, "TXFTLR")?;
        let got_txftlr = Self::r32(target, base, TXFTLR_OFF, "TXFTLR")?;
        if got_txftlr != 0 {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(base.wrapping_add(TXFTLR_OFF)),
                message: format!("恢复 TXFTLR 失败: 写入 0，读回 {got_txftlr}"),
            });
        }

        Ok(Self {
            base,
            apb_clk_hz,
            tx_depth,
            rx_depth,
            version,
            current_baudr: init_baudr,
        })
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    pub const fn tx_depth(&self) -> u32 {
        self.tx_depth
    }

    pub const fn rx_depth(&self) -> u32 {
        self.rx_depth
    }

    pub const fn version(&self) -> u32 {
        self.version
    }

    /// 执行一次单线 1-1-1 TX-only 事务（命令 + 可选 24 位地址 + 数据，全部预装至 TX FIFO 后再拉片选）。
    pub fn tx_only(
        &mut self,
        target: &mut FlashTarget,
        freq_hz: u32,
        cmd: u8,
        addr24: Option<u32>,
        payload: &[u8],
    ) -> Result<(), DownloadError> {
        let total_frames = 1 + if addr24.is_some() { 3 } else { 0 } + payload.len();
        if total_frames > self.tx_depth as usize {
            return Err(DownloadError::Hardware {
                stage: "ssi-tx",
                addr: addr24,
                message: format!(
                    "单笔 TX 帧数 {total_frames} 超过实测 tx_depth ({})",
                    self.tx_depth
                ),
            });
        }

        self.wait_idle(target)?;
        self.prepare_common(target, freq_hz, addr24.is_some(), 0b01, None)?;

        // 开启 SSI 但保持片选关闭，预装全部帧后再置位 SER=1
        Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
        let txflr0 = Self::r32(target, self.base, TXFLR_OFF, "TXFLR")?;
        if txflr0 != 0 {
            self.force_disable(target);
            return Err(DownloadError::Hardware {
                stage: "ssi-tx",
                addr: addr24,
                message: format!("预装前 TXFLR 不为 0: {txflr0}"),
            });
        }

        let preload_res = self.preload_tx(target, cmd, addr24, payload);
        if let Err(e) = preload_res {
            self.force_disable(target);
            return Err(e);
        }

        let txflr = Self::r32(target, self.base, TXFLR_OFF, "TXFLR")?;
        if txflr as usize != total_frames {
            self.force_disable(target);
            return Err(DownloadError::Hardware {
                stage: "ssi-tx",
                addr: addr24,
                message: format!("预装帧数校验失败: 期望 TXFLR={total_frames}，实际 {txflr}"),
            });
        }

        // 启用 CS0 触发整笔发送
        Self::w32(target, self.base, SER_OFF, 1, "SER")?;

        let wait_res = self.wait_tx_done(target, addr24);
        let cleanup_res = self.finish_transfer(target);
        wait_res?;
        cleanup_res
    }

    /// 执行一次单线 1-1-1 EEPROM 读事务（发送命令 + 可选 24 位地址，连续接收 `rx_len` 字节）。
    pub fn eeprom_read(
        &mut self,
        target: &mut FlashTarget,
        freq_hz: u32,
        cmd: u8,
        addr24: Option<u32>,
        rx_len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        if rx_len == 0 || rx_len > self.rx_depth as usize || rx_len > 65_536 {
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: addr24,
                message: format!(
                    "单笔 RX 长度 {rx_len} 超出有效范围 1..={}",
                    self.rx_depth.min(65_536)
                ),
            });
        }
        let tx_frames = 1 + if addr24.is_some() { 3 } else { 0 };
        if tx_frames > self.tx_depth as usize {
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: addr24,
                message: format!("命令帧数 {tx_frames} 超过 tx_depth ({})", self.tx_depth),
            });
        }

        self.wait_idle(target)?;
        self.prepare_common(target, freq_hz, addr24.is_some(), 0b11, Some(rx_len))?;

        Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
        let txflr0 = Self::r32(target, self.base, TXFLR_OFF, "TXFLR")?;
        let rxflr0 = Self::r32(target, self.base, RXFLR_OFF, "RXFLR")?;
        if txflr0 != 0 || rxflr0 != 0 {
            self.force_disable(target);
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: addr24,
                message: format!("预装前 FIFO 非空: TXFLR={txflr0}, RXFLR={rxflr0}"),
            });
        }

        if let Err(e) = self.preload_tx(target, cmd, addr24, &[]) {
            self.force_disable(target);
            return Err(e);
        }

        let txflr = Self::r32(target, self.base, TXFLR_OFF, "TXFLR")?;
        if txflr as usize != tx_frames {
            self.force_disable(target);
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: addr24,
                message: format!("读事务预装帧数不符: 期望 TXFLR={tx_frames}，实际 {txflr}"),
            });
        }

        // 启用 CS0 触发命令发送与硬件接收
        Self::w32(target, self.base, SER_OFF, 1, "SER")?;

        let read_res = (|| -> Result<Vec<u8>, DownloadError> {
            self.wait_rx_done(target, addr24, rx_len)?;
            let mut out = Vec::with_capacity(rx_len);
            for _ in 0..rx_len {
                let v = Self::r32(target, self.base, DR_OFF, "DR")?;
                out.push((v & 0xFF) as u8);
            }
            let leftover = Self::r32(target, self.base, RXFLR_OFF, "RXFLR")?;
            if leftover != 0 {
                return Err(DownloadError::Hardware {
                    stage: "ssi-rx",
                    addr: addr24,
                    message: format!("取出 {rx_len} 字节后 RXFLR 仍残留 {leftover} 帧"),
                });
            }
            Ok(out)
        })();

        let cleanup_res = self.finish_transfer(target);
        let data = read_res?;
        cleanup_res?;
        Ok(data)
    }

    /// 任务结束/取消时确认空闲并释放片选、关闭控制器。
    pub fn shutdown(&mut self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        let idle = self.wait_idle(target);
        let _ = Self::clear_rx_fifo(target, self.base, self.rx_depth);
        let ser = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let enr = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
        idle?;
        ser?;
        enr
    }

    fn prepare_common(
        &mut self,
        target: &mut FlashTarget,
        freq_hz: u32,
        has_addr24: bool,
        tmod: u32,
        rx_len: Option<usize>,
    ) -> Result<(), DownloadError> {
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(target, self.base, SER_OFF, 0, "SER")?;
        Self::w32(target, self.base, IMR_OFF, 0, "IMR")?;
        let _ = Self::r32(target, self.base, ICR_OFF, "ICR")?;
        Self::clear_rx_fifo(target, self.base, self.rx_depth)?;

        let baudr = calc_baudr(self.apb_clk_hz, freq_hz)?;
        if baudr != self.current_baudr {
            Self::w32(target, self.base, BAUDR_OFF, baudr, "BAUDR")?;
            self.current_baudr = baudr;
        }

        let addr_code = if has_addr24 {
            SSI_ADDR_24_BITS
        } else {
            SSI_ADDR_0_BITS
        };
        // 单线 1-1-1，8-bit 指令，0 或 24-bit 地址（与 `spiburn/src/ssi.c` 一致）
        let spi_ctrlr0 = (0b10 << 8) | (addr_code << 2);
        Self::w32(target, self.base, SPI_CTRLR0_OFF, spi_ctrlr0, "SPI_CTRLR0")?;

        // DFS_32 = 7 (8-bit), FRF = 0 (SPI), SPI_FRF = 0 (1-line), TMOD = tmod
        let ctrlr0 = (0b111 << 16) | (tmod << 8);
        Self::w32(target, self.base, CTRLR0_OFF, ctrlr0, "CTRLR0")?;

        if let Some(len) = rx_len {
            Self::w32(target, self.base, CTRLR1_OFF, (len - 1) as u32, "CTRLR1")?;
        }
        Self::w32(target, self.base, RXFTLR_OFF, self.rx_depth - 1, "RXFTLR")?;
        Self::w32(target, self.base, TXFTLR_OFF, 0, "TXFTLR")?;
        Ok(())
    }

    fn preload_tx(
        &self,
        target: &mut FlashTarget,
        cmd: u8,
        addr24: Option<u32>,
        payload: &[u8],
    ) -> Result<(), DownloadError> {
        Self::w32(target, self.base, DR_OFF, cmd as u32, "DR(cmd)")?;
        if let Some(addr) = addr24 {
            Self::w32(target, self.base, DR_OFF, (addr >> 16) & 0xFF, "DR(a2)")?;
            Self::w32(target, self.base, DR_OFF, (addr >> 8) & 0xFF, "DR(a1)")?;
            Self::w32(target, self.base, DR_OFF, addr & 0xFF, "DR(a0)")?;
        }
        for &byte in payload {
            Self::w32(target, self.base, DR_OFF, byte as u32, "DR(data)")?;
        }
        Ok(())
    }

    fn wait_tx_done(&self, target: &mut FlashTarget, addr: Option<u32>) -> Result<(), DownloadError> {
        let deadline = Instant::now() + SSI_WAIT_TIMEOUT;
        loop {
            let risr = Self::r32(target, self.base, RISR_OFF, "RISR")?;
            if (risr & (RISR_TXOI | RISR_MSTI)) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "ssi-tx",
                    addr,
                    message: format!("SSI TX 错误: RISR={risr:#010x}"),
                });
            }
            let sr = Self::r32(target, self.base, SR_OFF, "SR")?;
            if (sr & SR_DCOL) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "ssi-tx",
                    addr,
                    message: format!("SSI TX 数据冲突: SR={sr:#010x}, RISR={risr:#010x}"),
                });
            }
            if (sr & SR_BUSY) == 0 && (sr & SR_TFE) != 0 {
                let txflr = Self::r32(target, self.base, TXFLR_OFF, "TXFLR")?;
                if txflr == 0 {
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                let txflr = Self::r32(target, self.base, TXFLR_OFF, "TXFLR").unwrap_or(0xFFFF_FFFF);
                return Err(DownloadError::Hardware {
                    stage: "ssi-tx",
                    addr,
                    message: format!(
                        "等待 SSI TX 完成超时: SR={sr:#010x}, RISR={risr:#010x}, TXFLR={txflr}"
                    ),
                });
            }
        }
    }

    fn wait_rx_done(
        &self,
        target: &mut FlashTarget,
        addr: Option<u32>,
        expected_len: usize,
    ) -> Result<(), DownloadError> {
        let deadline = Instant::now() + SSI_WAIT_TIMEOUT;
        loop {
            let risr = Self::r32(target, self.base, RISR_OFF, "RISR")?;
            if (risr & (RISR_RXOI | RISR_RXUI | RISR_MSTI)) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "ssi-rx",
                    addr,
                    message: format!("SSI RX 异常: RISR={risr:#010x}"),
                });
            }
            let sr = Self::r32(target, self.base, SR_OFF, "SR")?;
            if (sr & SR_DCOL) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "ssi-rx",
                    addr,
                    message: format!("SSI RX 数据冲突: SR={sr:#010x}, RISR={risr:#010x}"),
                });
            }
            if (sr & SR_BUSY) == 0 && (sr & SR_TFE) != 0 {
                let rxflr = Self::r32(target, self.base, RXFLR_OFF, "RXFLR")?;
                if rxflr as usize == expected_len {
                    return Ok(());
                }
                if rxflr as usize > expected_len {
                    return Err(DownloadError::Hardware {
                        stage: "ssi-rx",
                        addr,
                        message: format!(
                            "SSI RX 帧数超出预期: 期望 {expected_len}，实际 RXFLR={rxflr}"
                        ),
                    });
                }
            }
            if Instant::now() >= deadline {
                let rxflr = Self::r32(target, self.base, RXFLR_OFF, "RXFLR").unwrap_or(0xFFFF_FFFF);
                return Err(DownloadError::Hardware {
                    stage: "ssi-rx",
                    addr,
                    message: format!(
                        "等待 SSI RX 超时: 期望 {expected_len} 帧，实际 RXFLR={rxflr}, SR={sr:#010x}, RISR={risr:#010x}"
                    ),
                });
            }
        }
    }

    fn finish_transfer(&self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        let idle = self.wait_idle(target);
        let ser = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let enr = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
        idle?;
        ser?;
        enr
    }

    fn force_disable(&self, target: &mut FlashTarget) {
        let _ = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let _ = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
    }

    fn wait_idle(&self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        let deadline = Instant::now() + SSI_WAIT_TIMEOUT;
        loop {
            let sr = Self::r32(target, self.base, SR_OFF, "SR")?;
            if (sr & SR_BUSY) == 0 && (sr & SR_TFE) != 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DownloadError::Hardware {
                    stage: "ssi-idle",
                    addr: Some(self.base.wrapping_add(SR_OFF)),
                    message: format!("等待 SSI 空闲超时: SR={sr:#010x}"),
                });
            }
        }
    }

    /// 参考 `spiburn/src/ssi.c::ssi_detch_tx_rx_fifo_depth()`：
    /// 逐值写 `0..=256` 并读回，首次不一致的值即为该方向 FIFO 深度。
    fn probe_fifo_depth(
        target: &mut FlashTarget,
        base: u32,
        reg_off: u32,
        name: &str,
    ) -> Result<u32, DownloadError> {
        let reg_addr = base.wrapping_add(reg_off);
        for d in 0u32..=256 {
            Self::w32(target, base, reg_off, d, name)?;
            let got = Self::r32(target, base, reg_off, name)?;
            if got != d {
                if d == 0 {
                    return Err(DownloadError::Hardware {
                        stage: "ssi-fifo-probe",
                        addr: Some(reg_addr),
                        message: format!(
                            "探测 {name} ({reg_addr:#010x}) 失败: 写入 0 读回 {got:#x}，深度为 0"
                        ),
                    });
                }
                return Ok(d);
            }
        }
        Err(DownloadError::Hardware {
            stage: "ssi-fifo-probe",
            addr: Some(reg_addr),
            message: format!(
                "探测 {name} ({reg_addr:#010x}) 失败: 试写 0..=256 全部匹配，无法确定 FIFO 深度"
            ),
        })
    }

    fn clear_rx_fifo(
        target: &mut FlashTarget,
        base: u32,
        max_drain: u32,
    ) -> Result<(), DownloadError> {
        let cnt = Self::r32(target, base, RXFLR_OFF, "RXFLR")?;
        let limit = cnt.min(max_drain.saturating_add(16));
        for _ in 0..limit {
            let _ = Self::r32(target, base, DR_OFF, "DR")?;
        }
        let remain = Self::r32(target, base, RXFLR_OFF, "RXFLR")?;
        if remain != 0 {
            return Err(DownloadError::Hardware {
                stage: "ssi-rx-clear",
                addr: Some(base.wrapping_add(RXFLR_OFF)),
                message: format!("清空 RX FIFO 后仍残留 {remain} 帧"),
            });
        }
        Ok(())
    }

    fn r32(
        target: &mut FlashTarget,
        base: u32,
        off: u32,
        name: &str,
    ) -> Result<u32, DownloadError> {
        let addr = base.wrapping_add(off);
        target.read32(addr).map_err(|e| DownloadError::Hardware {
            stage: "ssi",
            addr: Some(addr),
            message: format!("读 SSI_{name} ({addr:#010x}) 失败: {e:#}"),
        })
    }

    fn w32(
        target: &mut FlashTarget,
        base: u32,
        off: u32,
        val: u32,
        name: &str,
    ) -> Result<(), DownloadError> {
        let addr = base.wrapping_add(off);
        target
            .write32(addr, val)
            .map_err(|e| DownloadError::Hardware {
                stage: "ssi",
                addr: Some(addr),
                message: format!("写 SSI_{name} ({addr:#010x}={val:#x}) 失败: {e:#}"),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calc_baudr_n20_25mhz_even_divisors() {
        assert_eq!(calc_baudr(25_000_000, FREQ_INIT_HZ).unwrap(), 4);
        assert_eq!(calc_baudr(25_000_000, FREQ_WRITE_HZ).unwrap(), 6);
        assert_eq!(calc_baudr(25_000_000, FREQ_READ_HZ).unwrap(), 2);
        assert_eq!(calc_baudr(50_000_000, 25_000_000).unwrap(), 2);
        assert!(calc_baudr(0, 5_000_000).is_err());
        assert!(calc_baudr(25_000_000, 0).is_err());
    }
}
