//! N20 芯片配置与时钟初始化（参考 `spiburn/src/main.c::SystemInit` 与 `pll.c`）。

use croft_cortex_m3_debug::FlashTarget;

use super::{ChipConfig, ClockProfile, RegBit, ensure_clk_gate_on};
use crate::DownloadError;

// N20 SYSCTL 寄存器相对 `sysctl_base` 的偏移（来自 `spiburn/src/pll.c` 与 `sysctl_reg.h`）
const PLL0_CUSTOM_OFF: u32 = 0x00;
const PLL0_SEL_OFF: u32 = 0x04;
const PLL1_CUSTOM_OFF: u32 = 0x08;
const PLL1_SEL_OFF: u32 = 0x0C;
const APB_DIV_OFF: u32 = 0x18;
const CLK_GATE0_OFF: u32 = 0x24;
const CLK_GATE1_OFF: u32 = 0x28;
const OSC_TO_PLL_OFF: u32 = 0x2C;
const PLL_RESET_OFF: u32 = 0x30;
const DEV_RESET1_OFF: u32 = 0x34;

// `OSC_TO_PLL`（+0x2C）时钟域选择位：0 = 25 MHz OSC，1 = PLL
const PLL_AXI_BIT: u32 = 0;
const PLL_APB_BIT: u32 = 1;
const PLL_AHB_BIT: u32 = 2;
const PLL_SFC_BIT: u32 = 4;

// `PLL_RESET_REG`（+0x30）与 `PLL*_SEL_REG` 位定义
const PLL0_RESET_BIT: u32 = 14;
const PLL1_RESET_BIT: u32 = 15;
const PLL_BYPASS_BIT: u32 = 8;
const PLL_SEL_SHIFT: u32 = 10;

/// N20 预定义 PLL 选择表（单位 MHz，与 `pll.c::sysctl_pll_selector_tbl` 一致）。
const PLL_SELECTOR_MHZ: [u32; 5] = [25, 350, 375, 450, 500];

/// 返回 N20 芯片的默认配置。
pub fn config() -> ChipConfig {
    ChipConfig {
        name: "n20",
        esram_base: 0x2000_0000,
        esram_size: 512 * 1024,
        osc_clk_hz: 25_000_000,
        sysctl_base: 0x3000_7000,
        clock_profile: ClockProfile::N20Osc25Mhz,
        ssi_base: 0x3000_6000,
        ssi_clk_gate: Some(RegBit::new(CLK_GATE0_OFF, 11)),
        ssi_reset: Some(RegBit::new(DEV_RESET1_OFF, 6)),
        // 核实自 `spiburn/src/sfc.c` 与 `sysctl_reset.h`：
        // SFC_REG_BASE = 0x10041000, SFC_MEM_BASE = 0x28000000,
        // sfc_ahb 门控 +0x24 bit 5, sfc 门控 +0x28 bit 15。
        sfc_reg_base: Some(0x1004_1000),
        sfc_mem_base: Some(0x2800_0000),
        sfc_ahb_clk_gate: Some(RegBit::new(CLK_GATE0_OFF, 5)),
        sfc_clk_gate: Some(RegBit::new(CLK_GATE1_OFF, 15)),
        // 核实自 `hw_regs.h`、`uart_dev.h` 与 `drv_uart.c`：
        // UART0 = 0x30002000，门控 +0x24 bit 8，复位 +0x34 bit 3。
        uart_base: 0x3000_2000,
        uart_clk_gate: Some(RegBit::new(CLK_GATE0_OFF, 8)),
        uart_reset: Some(RegBit::new(DEV_RESET1_OFF, 3)),
        uart_baud: 115_200,
        uart_tx_fifo_depth: 16,
    }
}

/// 按 `spiburn/src/main.c::SystemInit` 初始化 N20 时钟：
/// - `rt_hw_pll_set(25, 25)`
/// - `rt_hw_ahb_clk_set(25)`
/// - `rt_hw_apb_clk_set(25)`
/// - `rt_hw_axi_clk_set(25)`
/// - `rt_hw_sfc_clk_set(25 * 1024)`
///
/// 因主机直控不执行 `startup_gcc.S`，必须先将 AXI/APB/AHB/SFC 切至 25 MHz OSC，
/// 再复位 PLL0/PLL1 并置位 `PLL_BYPASS`，避免目标原本走 PLL 时总线失锁。
pub fn init_clocks(target: &mut FlashTarget, chip: &ChipConfig) -> Result<u32, DownloadError> {
    let base = chip.sysctl_base;
    let osc_to_pll_addr = base.wrapping_add(OSC_TO_PLL_OFF);
    let pll_reset_addr = base.wrapping_add(PLL_RESET_OFF);
    let pll0_sel_addr = base.wrapping_add(PLL0_SEL_OFF);
    let pll1_sel_addr = base.wrapping_add(PLL1_SEL_OFF);

    // 1. 先切 AXI(0)、APB(1)、AHB(2)、SFC(4) 至 25 MHz OSC（高 16 位为写掩码，低 16 位写 0）。
    let osc_domains_mask =
        (1u32 << PLL_AXI_BIT) | (1u32 << PLL_APB_BIT) | (1u32 << PLL_AHB_BIT) | (1u32 << PLL_SFC_BIT);
    target
        .write32(osc_to_pll_addr, osc_domains_mask << 16)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("切换时钟域至 25MHz OSC ({osc_to_pll_addr:#010x}) 失败: {e:#}"),
        })?;

    // 2. 对应 `rt_hw_pll_set(25, 25)`：拉低 PLL0/PLL1 复位，并开启两路 PLL_BYPASS。
    let pll_rst_mask = (1u32 << PLL0_RESET_BIT) | (1u32 << PLL1_RESET_BIT);
    target
        .write32(pll_reset_addr, pll_rst_mask << 16)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("写 PLL_RESET_REG ({pll_reset_addr:#010x}) 失败: {e:#}"),
        })?;

    let bypass_val = (1u32 << (16 + PLL_BYPASS_BIT)) | (1u32 << PLL_BYPASS_BIT);
    target
        .write32(pll0_sel_addr, bypass_val)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("写 PLL0_SEL_REG ({pll0_sel_addr:#010x}) 失败: {e:#}"),
        })?;
    target
        .write32(pll1_sel_addr, bypass_val)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("写 PLL1_SEL_REG ({pll1_sel_addr:#010x}) 失败: {e:#}"),
        })?;

    // 3. 回读校验时钟源与 PLL_BYPASS。
    let osc_reg = target
        .read32(osc_to_pll_addr)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读回 OSC_TO_PLL ({osc_to_pll_addr:#010x}) 失败: {e:#}"),
        })?;
    if (osc_reg & osc_domains_mask) != 0 {
        return Err(DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!(
                "OSC_TO_PLL ({osc_to_pll_addr:#010x}) 切 25MHz OSC 校验失败: reg={osc_reg:#010x}, 期望低位掩码 {osc_domains_mask:#x} 为 0"
            ),
        });
    }

    let pll0_reg = target
        .read32(pll0_sel_addr)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读回 PLL0_SEL_REG ({pll0_sel_addr:#010x}) 失败: {e:#}"),
        })?;
    let pll1_reg = target
        .read32(pll1_sel_addr)
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读回 PLL1_SEL_REG ({pll1_sel_addr:#010x}) 失败: {e:#}"),
        })?;
    if (pll0_reg & (1u32 << PLL_BYPASS_BIT)) == 0 || (pll1_reg & (1u32 << PLL_BYPASS_BIT)) == 0 {
        return Err(DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!(
                "PLL bypass 校验失败: PLL0_SEL={pll0_reg:#010x}, PLL1_SEL={pll1_reg:#010x}"
            ),
        });
    }

    let apb_clk_hz = read_apb_clk_hz(target, chip)?;
    if apb_clk_hz != chip.osc_clk_hz {
        return Err(DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!(
                "核验 APB 时钟失败: 实测 {apb_clk_hz} Hz，期望 {} Hz",
                chip.osc_clk_hz
            ),
        });
    }

    // 4. 确保 UART 与 SSI 时钟门控打开。
    if let Some(gate) = chip.uart_clk_gate {
        ensure_clk_gate_on(target, base, gate, "UART")?;
    }
    if let Some(gate) = chip.ssi_clk_gate {
        ensure_clk_gate_on(target, base, gate, "SSI")?;
    }

    Ok(apb_clk_hz)
}

/// 按 `pll.c::rt_hw_apb_clk_get_khz()` 读取并计算当前实际 APB 时钟（Hz）。
pub fn read_apb_clk_hz(target: &mut FlashTarget, chip: &ChipConfig) -> Result<u32, DownloadError> {
    let base = chip.sysctl_base;
    let osc = target
        .read32(base.wrapping_add(OSC_TO_PLL_OFF))
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读取 OSC_TO_PLL 失败: {e:#}"),
        })?;
    if (osc & (1u32 << PLL_APB_BIT)) == 0 {
        return Ok(chip.osc_clk_hz);
    }

    let pll1_hz = read_pll_clk_hz(target, chip, true)?;
    let div_reg = target
        .read32(base.wrapping_add(APB_DIV_OFF))
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读取 APB_DIV_REG 失败: {e:#}"),
        })?;
    let div = (div_reg & 0x3f) + 1;
    Ok(pll1_hz / div)
}

fn read_pll_clk_hz(
    target: &mut FlashTarget,
    chip: &ChipConfig,
    is_pll1: bool,
) -> Result<u32, DownloadError> {
    let base = chip.sysctl_base;
    let (custom_off, sel_off) = if is_pll1 {
        (PLL1_CUSTOM_OFF, PLL1_SEL_OFF)
    } else {
        (PLL0_CUSTOM_OFF, PLL0_SEL_OFF)
    };
    let sel_reg = target
        .read32(base.wrapping_add(sel_off))
        .map_err(|e| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("读取 PLL_SEL 失败: {e:#}"),
        })?;
    if (sel_reg & (1u32 << PLL_BYPASS_BIT)) != 0 {
        return Ok(chip.osc_clk_hz);
    }
    let selector = ((sel_reg >> PLL_SEL_SHIFT) & 0x0f) as usize;
    if selector == 0 {
        let v = target
            .read32(base.wrapping_add(custom_off))
            .map_err(|e| DownloadError::Hardware {
                stage: "clock",
                addr: None,
                message: format!("读取 PLL_CUSTOM 失败: {e:#}"),
            })?;
        let clkod = ((v >> 10) & 0x0f) as u64;
        let clkf = ((v >> 4) & 0x3f) as u64;
        let clkr = (v & 0x0f) as u64;
        let hz = (chip.osc_clk_hz as u64 * (clkf + 1)) / ((clkod + 1) * (clkr + 1));
        u32::try_from(hz).map_err(|_| DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("自定义 PLL 频率溢出: {hz}"),
        })
    } else if let Some(&mhz) = PLL_SELECTOR_MHZ.get(selector) {
        Ok(mhz * 1_000_000)
    } else {
        Err(DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!("未知 PLL 选择器值: {selector}"),
        })
    }
}
