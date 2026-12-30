//! 基址无关的 DW_apb_uart 驱动，用于初始化目标串口并在 Flash 擦/读/写节点输出状态。
//!
//! 所有寄存器地址均按 `uart_base + offset` 计算，参考 `spiburn/src/uart.c` 与
//! `libraries/HAL_Drivers/uart/drv_uart.c`。

use std::time::{Duration, Instant};

use croft_cortex_m3_debug::{AccessClass, FlashTarget};

use crate::{
    DownloadError,
    chip::{ChipConfig, ensure_clk_gate_on, pulse_reset},
};

// DW_apb_uart 寄存器相对 `uart_base` 偏移
const UART_THR_DLL_OFF: u32 = 0x00;
const UART_DLH_IER_OFF: u32 = 0x04;
const UART_FCR_OFF: u32 = 0x08;
const UART_LCR_OFF: u32 = 0x0C;
const UART_MCR_OFF: u32 = 0x10;
const UART_LSR_OFF: u32 = 0x14;
/// DW_apb_uart Shadow THR 窗口（`STHR0..STHR15`，16 个连续 32 位寄存器，当 `CPR.SHADOW(bit 10)=1` 时可用）
const UART_STHR_BASE_OFF: u32 = 0x30;
const UART_DLF_OFF: u32 = 0xC0;
const UART_CPR_OFF: u32 = 0xF4;

// LSR 位定义
const LSR_THRE: u32 = 1 << 5; // TX 保持寄存器 / FIFO 空
const LSR_TEMT: u32 = 1 << 6; // 发送器完全空

/// 单次等待 TX 空闲或刷空的超时上限。
const UART_POLL_TIMEOUT: Duration = Duration::from_millis(500);

/// DW_apb_uart 控制器句柄（不持有绝对常量，所有访问基于 `self.base`）。
#[derive(Debug, Clone)]
pub struct UartController {
    enabled: bool,
    base: u32,
    baud_rate: u32,
    apb_clk_hz: u32,
    tx_fifo_depth: usize,
    cpr: u32,
}

impl UartController {
    /// 创建一个禁用状态的串口句柄（不传 `--uart` 时使用，零 MMIO 访问，全部日志方法为空操作）。
    pub const fn disabled(chip: &ChipConfig, apb_clk_hz: u32) -> Self {
        Self {
            enabled: false,
            base: chip.uart_base,
            baud_rate: chip.uart_baud,
            apb_clk_hz,
            tx_fifo_depth: chip.uart_tx_fifo_depth,
            cpr: 0,
        }
    }

    /// 仅当 `enable == true` 时初始化板端串口；否则返回禁用句柄（不访问任何 UART 寄存器）。
    pub fn init_optional(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        apb_clk_hz: u32,
        enable: bool,
    ) -> Result<Self, DownloadError> {
        if !enable {
            return Ok(Self::disabled(chip, apb_clk_hz));
        }
        Self::init(target, chip, apb_clk_hz)
    }

    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 初始化板端 UART（默认 115200 8N1、使能并复位收发 FIFO）。
    pub fn init(
        target: &mut FlashTarget,
        chip: &ChipConfig,
        apb_clk_hz: u32,
    ) -> Result<Self, DownloadError> {
        let base = chip.uart_base;
        let baud_rate = chip.uart_baud;
        if baud_rate == 0 || apb_clk_hz < baud_rate * 16 {
            return Err(DownloadError::Hardware {
                stage: "uart-init",
                addr: None,
                message: format!(
                    "UART 分频参数非法: apb_clk_hz={apb_clk_hz}, baud_rate={baud_rate}"
                ),
            });
        }

        if let Some(gate) = chip.uart_clk_gate {
            ensure_clk_gate_on(target, chip.sysctl_base, gate, "UART")?;
        }
        if let Some(reset) = chip.uart_reset {
            pulse_reset(target, chip.sysctl_base, reset)?;
        }

        // 与 `uart.c` / `drv_uart.c` 一致的分频计算
        let baud_div = apb_clk_hz / (baud_rate * 16);
        let dlh = (baud_div >> 8) & 0xFF;
        let dll = baud_div & 0xFF;
        let dlf = (apb_clk_hz / baud_rate) & 0x0F;

        let cpr = target
            .read32(base.wrapping_add(UART_CPR_OFF))
            .map_err(|e| Self::err("uart-init", base, format!("读取 UART_CPR 失败: {e:#}")))?;
        let cpr_fifo_size = (16usize).saturating_mul(((cpr >> 16) & 0xFF) as usize);
        let tx_fifo_depth = if cpr_fifo_size > 0 {
            cpr_fifo_size
        } else {
            chip.uart_tx_fifo_depth.max(1)
        };

        // 关闭全部 UART 中断
        Self::w32(target, base, UART_DLH_IER_OFF, 0x00, "IER")?;
        // 8N1 + 使能 DLAB（bit 7）
        Self::w32(target, base, UART_LCR_OFF, 0x83, "LCR(DLAB=1)")?;
        // 写分频寄存器
        Self::w32(target, base, UART_DLH_IER_OFF, dlh, "DLH")?;
        Self::w32(target, base, UART_THR_DLL_OFF, dll, "DLL")?;
        Self::w32(target, base, UART_DLF_OFF, dlf, "DLF")?;
        // 关闭 DLAB，保持 8N1
        Self::w32(target, base, UART_LCR_OFF, 0x03, "LCR(DLAB=0)")?;
        // 配置并复位收发 FIFO
        Self::w32(target, base, UART_FCR_OFF, 0x00, "FCR(0)")?;
        Self::w32(target, base, UART_FCR_OFF, 0x07, "FCR(enable+reset)")?;
        // 清 MCR
        Self::w32(target, base, UART_MCR_OFF, 0x00, "MCR")?;

        Ok(Self {
            enabled: true,
            base,
            baud_rate,
            apb_clk_hz,
            tx_fifo_depth,
            cpr,
        })
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    pub const fn baud_rate(&self) -> u32 {
        self.baud_rate
    }

    pub const fn apb_clk_hz(&self) -> u32 {
        self.apb_clk_hz
    }

    pub const fn cpr(&self) -> u32 {
        self.cpr
    }

    /// 将字节流输出到串口。若硬件支持 `CPR.SHADOW(bit 10)=1`，利用 `STHR0..STHR15`
    /// 单条多字节 RSP 报文一次推送最多 16 字节，否则退回逐字节写 `THR`。
    pub fn write_bytes(&self, target: &mut FlashTarget, data: &[u8]) -> Result<(), DownloadError> {
        if !self.enabled || data.is_empty() {
            return Ok(());
        }
        let burst = self.tx_fifo_depth.clamp(1, 16);
        let has_shadow = (self.cpr & (1 << 10)) != 0;
        let sthr_addr = self.base.wrapping_add(UART_STHR_BASE_OFF);
        for chunk in data.chunks(burst) {
            self.wait_lsr_bit(target, LSR_THRE, "THRE")?;
            if has_shadow {
                let words: Vec<u32> = chunk.iter().map(|&b| b as u32).collect();
                target
                    .write_words_classed(sthr_addr, &words, AccessClass::UartShadow)
                    .map_err(|e| Self::err("uart-tx", sthr_addr, format!("批量写 STHR 失败: {e:#}")))?;
            } else {
                for &b in chunk {
                    Self::w32(target, self.base, UART_THR_DLL_OFF, b as u32, "THR")?;
                }
            }
        }
        Ok(())
    }

    /// 输出一行以 `\r\n` 结尾的串口状态日志。
    pub fn write_line(&self, target: &mut FlashTarget, line: &str) -> Result<(), DownloadError> {
        if !self.enabled {
            return Ok(());
        }
        let mut buf = Vec::with_capacity(line.len() + 2);
        buf.extend_from_slice(line.as_bytes());
        buf.extend_from_slice(b"\r\n");
        self.write_bytes(target, &buf)
    }

    /// 等待发送移位寄存器与 TX FIFO 完全刷空（`LSR.TEMT`）。
    pub fn flush(&self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        if !self.enabled {
            return Ok(());
        }
        self.wait_lsr_bit(target, LSR_TEMT, "TEMT")
    }

    pub fn log_start(
        &self,
        target: &mut FlashTarget,
        chip_name: &str,
        ssi_base: u32,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] start chip={chip_name} apb={}MHz ssi={ssi_base:#010x} uart={:#010x}",
            self.apb_clk_hz / 1_000_000,
            self.base
        );
        self.write_line(target, &line)
    }

    pub fn log_start_sfc(
        &self,
        target: &mut FlashTarget,
        chip_name: &str,
        sfc_reg_base: u32,
        sfc_mem_base: u32,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] start chip={chip_name} mode=sfc apb={}MHz sfc_reg={sfc_reg_base:#010x} sfc_mem={sfc_mem_base:#010x} uart={:#010x}",
            self.apb_clk_hz / 1_000_000,
            self.base
        );
        self.write_line(target, &line)
    }

    pub fn log_probe(
        &self,
        target: &mut FlashTarget,
        jedec_id: u32,
        tx_depth: u32,
        rx_depth: u32,
        flash_addr: u64,
        size: u64,
        sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] probe id={jedec_id:#08x} fifo={tx_depth}/{rx_depth} addr={flash_addr:#010x} size={size} sectors={sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_probe_sfc(
        &self,
        target: &mut FlashTarget,
        jedec_id: u32,
        flash_addr: u64,
        size: u64,
        sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] probe mode=sfc id={jedec_id:#08x} addr={flash_addr:#010x} size={size} sectors={sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_read_start(
        &self,
        target: &mut FlashTarget,
        purpose: &str,
        addr: u32,
        size: usize,
    ) -> Result<(), DownloadError> {
        let line = format!("[ssi-flash] read start ({purpose}) addr={addr:#010x} size={size}");
        self.write_line(target, &line)
    }

    pub fn log_read_done(
        &self,
        target: &mut FlashTarget,
        purpose: &str,
        addr: u32,
        size: usize,
        outcome: Option<&str>,
    ) -> Result<(), DownloadError> {
        let line = match outcome {
            Some(status) => format!(
                "[ssi-flash] read done ({purpose}) addr={addr:#010x} size={size} {status}"
            ),
            None => format!("[ssi-flash] read done ({purpose}) addr={addr:#010x} size={size}"),
        };
        self.write_line(target, &line)
    }

    pub fn log_erase_start(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        sector_idx: usize,
        total_sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] erase start addr={addr:#010x} size={size} sector={sector_idx}/{total_sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_erase_done(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        sector_idx: usize,
        total_sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] erase done addr={addr:#010x} size={size} sector={sector_idx}/{total_sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_write_start(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        sector_idx: usize,
        total_sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] write start addr={addr:#010x} size={size} sector={sector_idx}/{total_sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_write_done(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        sector_idx: usize,
        total_sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] write done addr={addr:#010x} size={size} sector={sector_idx}/{total_sectors}"
        );
        self.write_line(target, &line)
    }

    pub fn log_erase_region_start(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        blocks: usize,
    ) -> Result<(), DownloadError> {
        let line = format!("[ssi-flash] erase start addr={addr:#010x} size={size} blocks={blocks}");
        self.write_line(target, &line)
    }

    pub fn log_erase_region_done(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
        blocks: usize,
    ) -> Result<(), DownloadError> {
        let line = format!("[ssi-flash] erase done addr={addr:#010x} size={size} blocks={blocks}");
        self.write_line(target, &line)
    }

    pub fn log_write_region_start(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
    ) -> Result<(), DownloadError> {
        let line = format!("[ssi-flash] write start addr={addr:#010x} size={size}");
        self.write_line(target, &line)
    }

    pub fn log_write_region_done(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        size: usize,
    ) -> Result<(), DownloadError> {
        let line = format!("[ssi-flash] write done addr={addr:#010x} size={size}");
        self.write_line(target, &line)
    }

    pub fn log_finish_ok(
        &self,
        target: &mut FlashTarget,
        flash_addr: u64,
        size: u64,
        sectors: usize,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] finish ok addr={flash_addr:#010x} size={size} sectors={sectors}"
        );
        self.write_line(target, &line)?;
        self.flush(target)
    }

    pub fn log_unlock_start(
        &self,
        target: &mut FlashTarget,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!("[ssi-flash] unlock start sr1={sr1:#04x} sr2={s2:#04x}"),
            None => format!("[ssi-flash] unlock start sr1={sr1:#04x}"),
        };
        self.write_line(target, &line)
    }

    pub fn log_unlock_done(
        &self,
        target: &mut FlashTarget,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!("[ssi-flash] unlock done sr1={sr1:#04x} sr2={s2:#04x} pass"),
            None => format!("[ssi-flash] unlock done sr1={sr1:#04x} pass"),
        };
        self.write_line(target, &line)
    }

    pub fn log_lock_start(
        &self,
        target: &mut FlashTarget,
        req_offset: u64,
        req_size: u64,
        actual_start: u64,
        actual_size: u64,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] lock start req={req_offset:#010x}+{req_size} actual={actual_start:#010x}+{actual_size}"
        );
        self.write_line(target, &line)
    }

    pub fn log_lock_done(
        &self,
        target: &mut FlashTarget,
        actual_start: u64,
        actual_size: u64,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!(
                "[ssi-flash] lock done actual={actual_start:#010x}+{actual_size} sr1={sr1:#04x} sr2={s2:#04x} pass"
            ),
            None => format!(
                "[ssi-flash] lock done actual={actual_start:#010x}+{actual_size} sr1={sr1:#04x} pass"
            ),
        };
        self.write_line(target, &line)
    }

    pub fn log_relock_save(
        &self,
        target: &mut FlashTarget,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!("[ssi-flash] relock save sr1={sr1:#04x} sr2={s2:#04x}"),
            None => format!("[ssi-flash] relock save sr1={sr1:#04x}"),
        };
        self.write_line(target, &line)
    }

    pub fn log_relock_start(
        &self,
        target: &mut FlashTarget,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!("[ssi-flash] relock start sr1={sr1:#04x} sr2={s2:#04x}"),
            None => format!("[ssi-flash] relock start sr1={sr1:#04x}"),
        };
        self.write_line(target, &line)
    }

    pub fn log_relock_done(
        &self,
        target: &mut FlashTarget,
        sr1: u8,
        sr2: Option<u8>,
    ) -> Result<(), DownloadError> {
        let line = match sr2 {
            Some(s2) => format!("[ssi-flash] relock done sr1={sr1:#04x} sr2={s2:#04x} pass"),
            None => format!("[ssi-flash] relock done sr1={sr1:#04x} pass"),
        };
        self.write_line(target, &line)
    }

    pub fn log_cancelled(
        &self,
        target: &mut FlashTarget,
        verified_bytes: u64,
        total_bytes: u64,
    ) -> Result<(), DownloadError> {
        let line = format!(
            "[ssi-flash] cancelled verified={verified_bytes}/{total_bytes}"
        );
        self.write_line(target, &line)?;
        self.flush(target)
    }

    pub fn log_error(
        &self,
        target: &mut FlashTarget,
        stage: &str,
        addr: Option<u32>,
        reason: &str,
    ) -> Result<(), DownloadError> {
        let short_reason: String = reason
            .chars()
            .filter(|c| c.is_ascii() && *c != '\r' && *c != '\n')
            .take(96)
            .collect();
        let line = match addr {
            Some(a) => format!("[ssi-flash] error stage={stage} addr={a:#010x} reason={short_reason}"),
            None => format!("[ssi-flash] error stage={stage} reason={short_reason}"),
        };
        self.write_line(target, &line)?;
        self.flush(target)
    }

    fn wait_lsr_bit(
        &self,
        target: &mut FlashTarget,
        bit_mask: u32,
        bit_name: &str,
    ) -> Result<(), DownloadError> {
        let lsr_addr = self.base.wrapping_add(UART_LSR_OFF);
        let deadline = Instant::now() + UART_POLL_TIMEOUT;
        loop {
            let lsr = target
                .read32(lsr_addr)
                .map_err(|e| Self::err("uart-tx", self.base, format!("读取 UART_LSR 失败: {e:#}")))?;
            if (lsr & bit_mask) != 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(Self::err(
                    "uart-tx",
                    self.base,
                    format!(
                        "等待 UART_LSR.{bit_name} 超时 (uart_base={:#010x}, LSR={lsr:#010x})",
                        self.base
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn w32(
        target: &mut FlashTarget,
        base: u32,
        off: u32,
        val: u32,
        name: &str,
    ) -> Result<(), DownloadError> {
        let addr = base.wrapping_add(off);
        target.write32(addr, val).map_err(|e| {
            Self::err(
                "uart",
                base,
                format!("写 UART_{name} ({addr:#010x}={val:#x}) 失败: {e:#}"),
            )
        })
    }

    fn err(stage: &'static str, base: u32, message: String) -> DownloadError {
        DownloadError::Hardware {
            stage,
            addr: Some(base),
            message,
        }
    }
}
