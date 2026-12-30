//! 芯片配置与时钟初始化模块。
//!
//! 所有芯片特有的基址（eSRAM、SYSCTL、SSI、SFC、UART）及门控/复位位全部收敛在
//! `ChipConfig` 中，通用驱动模块（`ssi.rs`、`sfc.rs`、`uart.rs`）不写死任何绝对地址。

pub mod n20;

use croft_cortex_m3_debug::FlashTarget;
use std::time::Duration;

use crate::DownloadError;

/// SYSCTL 带高 16 位写使能掩码的单个控制位描述。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegBit {
    /// 相对 `sysctl_base` 的字节偏移。
    pub reg_offset: u32,
    /// 位号（`0..15`）；写该位时高 16 位写使能掩码为 `1 << (16 + bit)`。
    pub bit: u8,
}

impl RegBit {
    pub const fn new(reg_offset: u32, bit: u8) -> Self {
        Self { reg_offset, bit }
    }

    /// 计算寄存器绝对物理地址。
    pub const fn addr(self, sysctl_base: u32) -> u32 {
        sysctl_base.wrapping_add(self.reg_offset)
    }

    /// 构造写掩码值：`high = true` 置 1，`high = false` 清 0。
    pub const fn masked_value(self, high: bool) -> u32 {
        let mask = 1u32 << (16 + self.bit);
        let val = if high { 1u32 << self.bit } else { 0 };
        mask | val
    }
}

/// 芯片时钟初始化策略标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockProfile {
    /// N20 SYSCTL 自动切至 PLL1=500MHz -> APB=50MHz（不支持 PLL 时回退 25 MHz OSC）。
    N20Osc25Mhz,
    /// 无 SYSCTL 模块：跳过所有时钟/门控/复位寄存器访问，APB 固定为 25 MHz（对应 `--25mhz`）。
    Fixed25MhzNoSysctl,
}

/// 目标芯片硬件配置（外设基址均参数化，支持多芯片扩展）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipConfig {
    pub name: &'static str,
    pub esram_base: u32,
    pub esram_size: u32,
    pub osc_clk_hz: u32,
    pub sysctl_base: u32,
    pub clock_profile: ClockProfile,
    /// SSI 控制器基址（可由 `--ssi-base` 覆盖）。
    pub ssi_base: u32,
    pub ssi_clk_gate: Option<RegBit>,
    pub ssi_reset: Option<RegBit>,
    /// SFC 控制器寄存器基址（`--sfc` 模式，可由 `--sfc-reg-base` 覆盖）。
    pub sfc_reg_base: Option<u32>,
    /// SFC 内存映射 Flash 基址（`--sfc` 模式，可由 `--sfc-mem-base` 覆盖）。
    pub sfc_mem_base: Option<u32>,
    pub sfc_ahb_clk_gate: Option<RegBit>,
    pub sfc_clk_gate: Option<RegBit>,
    /// 板端状态串口基址（仅传 `--uart` 时初始化并打印状态）。
    pub uart_base: u32,
    pub uart_clk_gate: Option<RegBit>,
    pub uart_reset: Option<RegBit>,
    pub uart_baud: u32,
    /// 未启用 `UART_ADD_ENCODED_PARAMS` 时的保守 TX FIFO 深度。
    pub uart_tx_fifo_depth: usize,
}

impl ChipConfig {
    /// 使用显式指定的 `ssi_base` 覆盖默认芯片配置。
    pub fn with_ssi_base(mut self, ssi_base: u32) -> Self {
        self.ssi_base = ssi_base;
        self
    }

    /// 使用显式指定的 SFC 寄存器/映射内存基址覆盖默认芯片配置。
    pub fn with_sfc_bases(mut self, reg_base: Option<u32>, mem_base: Option<u32>) -> Self {
        if let Some(r) = reg_base {
            self.sfc_reg_base = Some(r);
        }
        if let Some(m) = mem_base {
            self.sfc_mem_base = Some(m);
        }
        self
    }

    /// `--25mhz` 无 SYSCTL 模式：禁用所有 SYSCTL 时钟修改、门控与复位操作，固定 APB 为 25 MHz。
    pub fn with_fixed_25mhz_no_sysctl(mut self) -> Self {
        self.clock_profile = ClockProfile::Fixed25MhzNoSysctl;
        self.osc_clk_hz = 25_000_000;
        self.ssi_clk_gate = None;
        self.ssi_reset = None;
        self.sfc_ahb_clk_gate = None;
        self.sfc_clk_gate = None;
        self.uart_clk_gate = None;
        self.uart_reset = None;
        self
    }

    /// 烧录固定复用的 4 KiB eSRAM 扇区缓冲起始地址。
    pub const fn sector_buf_base(&self) -> u32 {
        self.esram_base
    }
}

/// 按名称查找内置芯片配置（不区分大小写）。
pub fn lookup_chip(name: &str) -> Result<ChipConfig, DownloadError> {
    match name.trim().to_ascii_lowercase().as_str() {
        "n20" => Ok(n20::config()),
        other => Err(DownloadError::InvalidArg(format!(
            "不支持的芯片 \"{other}\"（当前支持：n20）"
        ))),
    }
}

/// 写入 SYSCTL 带写掩码的单个控制位。
pub fn write_sysctl_bit(
    target: &mut FlashTarget,
    sysctl_base: u32,
    bit: RegBit,
    high: bool,
) -> Result<(), DownloadError> {
    let addr = bit.addr(sysctl_base);
    let val = bit.masked_value(high);
    target.write32(addr, val).map_err(|e| {
        DownloadError::Hardware {
            stage: "sysctl",
            addr: None,
            message: format!("写 SYSCTL 位 {addr:#010x} (bit {}={}) 失败: {e:#}", bit.bit, u8::from(high)),
        }
    })
}

/// 确保外设时钟门控已打开并回读确认。
pub fn ensure_clk_gate_on(
    target: &mut FlashTarget,
    sysctl_base: u32,
    gate: RegBit,
    label: &str,
) -> Result<(), DownloadError> {
    let addr = gate.addr(sysctl_base);
    write_sysctl_bit(target, sysctl_base, gate, true)?;
    let got = target.read32(addr).map_err(|e| DownloadError::Hardware {
        stage: "clock",
        addr: None,
        message: format!("读回 {label} 时钟门控 {addr:#010x} 失败: {e:#}"),
    })?;
    if (got & (1u32 << gate.bit)) == 0 {
        return Err(DownloadError::Hardware {
            stage: "clock",
            addr: None,
            message: format!(
                "{label} 时钟门控 {addr:#010x} bit {} 开启后读回仍为 0 (reg={got:#010x})",
                gate.bit
            ),
        });
    }
    Ok(())
}

/// 对外设执行一次低有效复位脉冲（拉低 -> 延时 -> 拉高）。
pub fn pulse_reset(
    target: &mut FlashTarget,
    sysctl_base: u32,
    reset: RegBit,
) -> Result<(), DownloadError> {
    write_sysctl_bit(target, sysctl_base, reset, false)?;
    std::thread::sleep(Duration::from_millis(2));
    write_sysctl_bit(target, sysctl_base, reset, true)?;
    std::thread::sleep(Duration::from_millis(2));
    Ok(())
}

/// 执行芯片时钟初始化，返回实测/核验后的 APB 时钟频率（Hz）。
pub fn init_clocks(target: &mut FlashTarget, chip: &ChipConfig) -> Result<u32, DownloadError> {
    match chip.clock_profile {
        ClockProfile::N20Osc25Mhz => n20::init_clocks(target, chip),
        ClockProfile::Fixed25MhzNoSysctl => Ok(25_000_000),
    }
}
