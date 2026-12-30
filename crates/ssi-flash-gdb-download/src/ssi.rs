//! 基址无关的 DW_apb_ssi 驱动（参考 `spiburn/src/ssi.c`）。
//!
//! 构造时接收来自 `ChipConfig`（或 `--ssi-base` 覆盖）的 `ssi_base`，
//! 内部全部寄存器访问按 `ssi_base + offset` 计算，不写死任何芯片绝对地址。

use std::time::{Duration, Instant};

use croft_cortex_m3_debug::FlashTarget;

use crate::{
    DownloadError,
    chip::{ChipConfig, ensure_clk_gate_on, pulse_reset},
    nor::{CMD_PAGE_PROGRAM, CMD_READ_1LINE, FlashModel},
    request::BusWidthMode,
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

// 传输频率目标（50 MHz APB 下：读 25 MHz div=2，写 12.5 MHz div=4，初始化 7 MHz div=8）
pub const FREQ_INIT_HZ: u32 = 7_000_000;
pub const FREQ_WRITE_HZ: u32 = 12_500_000;
pub const FREQ_READ_HZ: u32 = 25_000_000;
const FLASH_MAX_FREQ_HZ: u32 = 25_000_000;

/// DW_apb_ssi 数据寄存器窗口 `DR0..DR35`（`0x60..0xEC`）批量传输字数上限：
/// - 实测 N20 + J-Link 单条 `m` 读支持满 36 words（144 字节）；
/// - 实测 N20 + J-Link 单条 `M`/`X` 写最大支持 31 words（124 字节，32 words 返回 E01）。
const DR_READ_BURST_WORDS: usize = 36;
const DR_WRITE_BURST_WORDS: usize = 31;

/// 控制器侧实际协商出的总线线宽与采样延迟参数（与 Flash 芯片静态参数解耦）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControllerTiming {
    /// 生效的读总线线宽：`4` / `2` / `1`。
    pub bus_lines: u8,
    pub read_cmd: u8,
    pub read_wait_cycles: u8,
    /// 生效的页编程指令（`0x32` 4线 / `0xA2` 2线 / `0x02` 1线）与数据线宽。
    pub prog_cmd: u8,
    pub prog_lines: u8,
    pub read_baudr: u32,
    pub read_clk_hz: u32,
    pub write_baudr: u32,
    pub write_clk_hz: u32,
    pub rx_sample_delay: u32,
    /// 窗口扫描得到的最长连续通过区间 `[min_ok, max_ok]`（单线模式为 `None`）。
    pub rx_window: Option<(u32, u32)>,
}

impl ControllerTiming {
    pub fn describe(&self) -> String {
        let win = self
            .rx_window
            .map(|(lo, hi)| format!(",win={lo}..={hi}"))
            .unwrap_or_default();
        format!(
            "{}-line(rd={:#04x}@{:.1}MHz,wr={:#04x}/{}L@{:.1}MHz,rsd={}{win})",
            self.bus_lines,
            self.read_cmd,
            self.read_clk_hz as f64 / 1e6,
            self.prog_cmd,
            self.prog_lines,
            self.write_clk_hz as f64 / 1e6,
            self.rx_sample_delay
        )
    }
}

/// 在已通过的 `rx_sample_delay` tap 列表中寻找最长连续区间 `[min_ok, max_ok]` 并返回其中值。
pub fn pick_best_delay_window(ok_taps: &[u32]) -> Option<(u32, u32, u32)> {
    if ok_taps.is_empty() {
        return None;
    }
    let mut best_start = ok_taps[0];
    let mut best_end = ok_taps[0];
    let mut cur_start = ok_taps[0];
    let mut cur_end = ok_taps[0];
    for &tap in &ok_taps[1..] {
        if tap == cur_end + 1 {
            cur_end = tap;
        } else {
            if (cur_end - cur_start) > (best_end - best_start) {
                best_start = cur_start;
                best_end = cur_end;
            }
            cur_start = tap;
            cur_end = tap;
        }
    }
    if (cur_end - cur_start) > (best_end - best_start) {
        best_start = cur_start;
        best_end = cur_end;
    }
    let mid = best_start + (best_end - best_start) / 2;
    Some((mid, best_start, best_end))
}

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
    rx_dly_max_tap: u32,
    timing: ControllerTiming,
    timing_calibrated: bool,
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

        // 探测硬件 RX_SAMPLE_DLY 有效位宽（写 0xFF 读回，最多扫描 0..=7 共 8 个 tap）
        Self::w32(target, base, RX_SAMPLE_DLY_OFF, 0xFF, "RX_SAMPLE_DLY(probe)")?;
        let rsd_mask = Self::r32(target, base, RX_SAMPLE_DLY_OFF, "RX_SAMPLE_DLY(probe)")?;
        Self::w32(target, base, RX_SAMPLE_DLY_OFF, 0, "RX_SAMPLE_DLY")?;
        let rx_dly_max_tap = rsd_mask.min(7);

        let default_read_baudr = calc_baudr(apb_clk_hz, FREQ_READ_HZ)?;
        let default_write_baudr = calc_baudr(apb_clk_hz, FREQ_WRITE_HZ)?;
        let timing = ControllerTiming {
            bus_lines: 1,
            read_cmd: CMD_READ_1LINE,
            read_wait_cycles: 0,
            prog_cmd: CMD_PAGE_PROGRAM,
            prog_lines: 1,
            read_baudr: default_read_baudr,
            read_clk_hz: apb_clk_hz / default_read_baudr,
            write_baudr: default_write_baudr,
            write_clk_hz: apb_clk_hz / default_write_baudr,
            rx_sample_delay: 0,
            rx_window: None,
        };
        Ok(Self {
            base,
            apb_clk_hz,
            tx_depth,
            rx_depth,
            version,
            current_baudr: init_baudr,
            rx_dly_max_tap,
            timing,
            timing_calibrated: false,
        })
    }

    pub const fn base(&self) -> u32 {
        self.base
    }

    pub const fn apb_clk_hz(&self) -> u32 {
        self.apb_clk_hz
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

    pub const fn timing(&self) -> ControllerTiming {
        self.timing
    }

    /// 外部代码（如目标 RAM Flashloader）直接修改过 `BAUDR` 后调用，强制下次主机侧 MMIO 重写 `BAUDR`。
    pub fn invalidate_cached_baudr(&mut self) {
        self.current_baudr = 0;
    }

    pub const fn is_timing_calibrated(&self) -> bool {
        self.timing_calibrated
    }

    /// 自动分级探测总线宽度（4 线 -> 2 线 -> 1 线）或按强制模式（`--4line`/`--2line`/`--1line`）
    /// 动态扫描 `RX_SAMPLE_DLY` 有效通过窗口并取中值。
    ///
    /// - `quad_qe_ready`：指示芯片 QE 位是否已就绪（仅当为 `true` 时尝试 4 线 `0x6B`）；
    /// - `ref_sample`：`(addr, 16字节非平凡基准)`；若为 `None`（例如空片且无 SFDP），
    ///   `Auto` 模式先保持单线等待首次写入后再补校准，强制 `--4line`/`--2line` 则使用安全降频配置。
    pub fn negotiate_bus_and_timing(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        mode: BusWidthMode,
        quad_qe_ready: bool,
        ref_sample: Option<(u32, [u8; 16])>,
    ) -> Result<ControllerTiming, DownloadError> {
        let baudr_write = calc_baudr(self.apb_clk_hz, FREQ_WRITE_HZ)?;
        let write_clk_hz = self.apb_clk_hz / baudr_write;

        if mode == BusWidthMode::Single1Line {
            let baudr_read = calc_baudr(self.apb_clk_hz, FREQ_READ_HZ)?;
            self.timing = ControllerTiming {
                bus_lines: 1,
                read_cmd: model.read_1line.opcode,
                read_wait_cycles: 0,
                prog_cmd: model.prog_1line.opcode,
                prog_lines: 1,
                read_baudr: baudr_read,
                read_clk_hz: self.apb_clk_hz / baudr_read,
                write_baudr: baudr_write,
                write_clk_hz,
                rx_sample_delay: 0,
                rx_window: None,
            };
            self.timing_calibrated = true;
            return Ok(self.timing);
        }

        // 无非平凡参考样本（例如全 0xFF 空片）时，不能靠比对区分相位错位：
        // Auto 暂保持 1-line 待写入后补校准；强制 2/4 线按安全默认 12.5MHz (rsd=0) 先行就绪待补校准。
        let Some((ref_addr, sample)) = ref_sample else {
            if mode == BusWidthMode::Auto {
                return Ok(self.timing);
            }
            let safe_baudr = calc_baudr(self.apb_clk_hz, FREQ_WRITE_HZ)?;
            match mode {
                BusWidthMode::Quad4Line => {
                    let op = model.read_4line.ok_or_else(|| DownloadError::Hardware {
                        stage: "bus-width",
                        addr: None,
                        message: format!("型号 {} 不支持 4 线读，无法强制 --4line", model.name),
                    })?;
                    if !quad_qe_ready {
                        return Err(DownloadError::Hardware {
                            stage: "bus-width",
                            addr: None,
                            message: format!("型号 {} QE 位未就绪，无法启用强制 --4line", model.name),
                        });
                    }
                    let (prog_cmd, prog_lines) = match model.prog_4line {
                        Some(p) => (p.opcode, 4),
                        None => (model.prog_1line.opcode, 1),
                    };
                    self.timing = ControllerTiming {
                        bus_lines: 4,
                        read_cmd: op.opcode,
                        read_wait_cycles: op.total_wait_cycles(),
                        prog_cmd,
                        prog_lines,
                        read_baudr: safe_baudr,
                        read_clk_hz: self.apb_clk_hz / safe_baudr,
                        write_baudr: baudr_write,
                        write_clk_hz,
                        rx_sample_delay: 0,
                        rx_window: None,
                    };
                }
                BusWidthMode::Dual2Line => {
                    let op = model.read_2line.ok_or_else(|| DownloadError::Hardware {
                        stage: "bus-width",
                        addr: None,
                        message: format!("型号 {} 不支持 2 线读，无法强制 --2line", model.name),
                    })?;
                    let (prog_cmd, prog_lines) = match model.prog_2line {
                        Some(p) => (p.opcode, 2),
                        None => (model.prog_1line.opcode, 1),
                    };
                    self.timing = ControllerTiming {
                        bus_lines: 2,
                        read_cmd: op.opcode,
                        read_wait_cycles: op.total_wait_cycles(),
                        prog_cmd,
                        prog_lines,
                        read_baudr: safe_baudr,
                        read_clk_hz: self.apb_clk_hz / safe_baudr,
                        write_baudr: baudr_write,
                        write_clk_hz,
                        rx_sample_delay: 0,
                        rx_window: None,
                    };
                }
                _ => {}
            }
            return Ok(self.timing);
        };

        // 候选频率阶梯（从高到低自动降频重试：25 MHz -> 12.5 MHz -> 6.25 MHz）
        let mut baudr_candidates = Vec::new();
        for target_hz in [FREQ_READ_HZ, FREQ_WRITE_HZ, 6_250_000] {
            if let Ok(b) = calc_baudr(self.apb_clk_hz, target_hz)
                && !baudr_candidates.contains(&b)
            {
                baudr_candidates.push(b);
            }
        }

        // 1) 尝试 4 线（1-1-4 Quad Output Read 0x6B）
        if matches!(mode, BusWidthMode::Auto | BusWidthMode::Quad4Line) {
            if let Some(op4) = model.read_4line
                && quad_qe_ready
                && self.rx_depth >= 5
            {
                if let Some((baudr, best_rsd, win)) = self.scan_enhanced_window(
                    target,
                    0b10, // SPI_FRF = 4-line
                    op4.opcode,
                    op4.total_wait_cycles(),
                    ref_addr,
                    &sample,
                    &baudr_candidates,
                ) {
                    let (prog_cmd, prog_lines) = match model.prog_4line {
                        Some(p) => (p.opcode, 4),
                        None => (model.prog_1line.opcode, 1),
                    };
                    self.timing = ControllerTiming {
                        bus_lines: 4,
                        read_cmd: op4.opcode,
                        read_wait_cycles: op4.total_wait_cycles(),
                        prog_cmd,
                        prog_lines,
                        read_baudr: baudr,
                        read_clk_hz: self.apb_clk_hz / baudr,
                        write_baudr: baudr_write,
                        write_clk_hz,
                        rx_sample_delay: best_rsd,
                        rx_window: Some(win),
                    };
                    self.timing_calibrated = true;
                    return Ok(self.timing);
                }
            }
            if mode == BusWidthMode::Quad4Line {
                return Err(DownloadError::Hardware {
                    stage: "bus-width",
                    addr: Some(ref_addr),
                    message: format!(
                        "强制 --4line 校准失败: {} 未检测到有效 4 线采样窗口（请检查硬件 IO2/IO3 连线与 QE 位）",
                        model.name
                    ),
                });
            }
        }

        // 2) 尝试 2 线（1-1-2 Dual Output Read 0x3B）
        if matches!(mode, BusWidthMode::Auto | BusWidthMode::Dual2Line) {
            if let Some(op2) = model.read_2line
                && self.rx_depth >= 5
            {
                if let Some((baudr, best_rsd, win)) = self.scan_enhanced_window(
                    target,
                    0b01, // SPI_FRF = 2-line
                    op2.opcode,
                    op2.total_wait_cycles(),
                    ref_addr,
                    &sample,
                    &baudr_candidates,
                ) {
                    let (prog_cmd, prog_lines) = match model.prog_2line {
                        Some(p) => (p.opcode, 2),
                        None => (model.prog_1line.opcode, 1),
                    };
                    self.timing = ControllerTiming {
                        bus_lines: 2,
                        read_cmd: op2.opcode,
                        read_wait_cycles: op2.total_wait_cycles(),
                        prog_cmd,
                        prog_lines,
                        read_baudr: baudr,
                        read_clk_hz: self.apb_clk_hz / baudr,
                        write_baudr: baudr_write,
                        write_clk_hz,
                        rx_sample_delay: best_rsd,
                        rx_window: Some(win),
                    };
                    self.timing_calibrated = true;
                    return Ok(self.timing);
                }
            }
            if mode == BusWidthMode::Dual2Line {
                return Err(DownloadError::Hardware {
                    stage: "bus-width",
                    addr: Some(ref_addr),
                    message: format!(
                        "强制 --2line 校准失败: {} 未检测到有效 2 线 (0x3B) 采样窗口",
                        model.name
                    ),
                });
            }
        }

        // 3) Auto 最终兜底：1 线标准模式
        let baudr_read = calc_baudr(self.apb_clk_hz, FREQ_READ_HZ)?;
        self.timing = ControllerTiming {
            bus_lines: 1,
            read_cmd: model.read_1line.opcode,
            read_wait_cycles: 0,
            prog_cmd: model.prog_1line.opcode,
            prog_lines: 1,
            read_baudr: baudr_read,
            read_clk_hz: self.apb_clk_hz / baudr_read,
            write_baudr: baudr_write,
            write_clk_hz,
            rx_sample_delay: 0,
            rx_window: None,
        };
        self.timing_calibrated = true;
        Ok(self.timing)
    }

    /// 扫描指定增强型 SPI 读模式（4 线 `0x6B` 或 2 线 `0x3B`）在不同频率下的 `RX_SAMPLE_DLY` 通过窗口，
    /// 返回 `(baudr, best_rsd, (win_start, win_end))`。
    fn scan_enhanced_window(
        &mut self,
        target: &mut FlashTarget,
        spi_frf: u32,
        cmd: u8,
        wait_cycles: u8,
        ref_addr: u32,
        sample: &[u8; 16],
        baudr_candidates: &[u32],
    ) -> Option<(u32, u32, (u32, u32))> {
        for &baudr in baudr_candidates {
            let mut ok_taps = Vec::new();
            for rsd in 0..=self.rx_dly_max_tap {
                // 每个 tap 连续校验 2 次，过滤临界抖动点
                let pass1 = self
                    .read_enhanced_32bit(target, spi_frf, cmd, wait_cycles, ref_addr, 16, baudr, rsd)
                    .ok()
                    .is_some_and(|g| g.as_slice() == sample);
                if !pass1 {
                    continue;
                }
                let pass2 = self
                    .read_enhanced_32bit(target, spi_frf, cmd, wait_cycles, ref_addr, 16, baudr, rsd)
                    .ok()
                    .is_some_and(|g| g.as_slice() == sample);
                if pass2 {
                    ok_taps.push(rsd);
                }
            }
            if let Some((mid, lo, hi)) = pick_best_delay_window(&ok_taps) {
                return Some((baudr, mid, (lo, hi)));
            }
        }
        None
    }

    /// 高速连续读取任意长度 Flash 数据：
    /// - 4 线 (`0x6B`) 或 2 线 (`0x3B`) 模式下，4 字节对齐主体走 32-bit 帧 + DR 批量读
    ///   （每笔最多 `min(rx_depth - 1, 255) * 4` = 1020 字节），尾部 0..3 字节零头走 8-bit 补齐；
    /// - 1 线模式走单线 `0x03` 8-bit 帧 + DR 批量读。
    pub fn read_fast(
        &mut self,
        target: &mut FlashTarget,
        start_addr: u32,
        len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let t = self.timing;
        if (t.bus_lines == 4 || t.bus_lines == 2) && len >= 4 {
            let spi_frf = if t.bus_lines == 4 { 0b10 } else { 0b01 };
            let aligned_len = len & !3;
            let mut out = self.read_enhanced_32bit(
                target,
                spi_frf,
                t.read_cmd,
                t.read_wait_cycles,
                start_addr,
                aligned_len,
                t.read_baudr,
                t.rx_sample_delay,
            )?;
            let tail = len - aligned_len;
            if tail > 0 {
                let tail_addr = start_addr
                    .checked_add(aligned_len as u32)
                    .ok_or_else(|| DownloadError::InvalidArg("读地址溢出".into()))?;
                let part =
                    self.eeprom_read(target, FREQ_READ_HZ, CMD_READ_1LINE, Some(tail_addr), tail)?;
                out.extend_from_slice(&part);
            }
            Ok(out)
        } else {
            self.read_single_8bit_fast(target, start_addr, len)
        }
    }

    /// 增强型多线（4 线 `0x6B` / 2 线 `0x3B`，1-1-N）+ 32-bit 帧（`DFS_32=31`）+ `DR0..DR35` 批量连续读取。
    #[allow(clippy::too_many_arguments)]
    fn read_enhanced_32bit(
        &mut self,
        target: &mut FlashTarget,
        spi_frf: u32,
        cmd: u8,
        wait_cycles: u8,
        start_addr: u32,
        len: usize,
        baudr: u32,
        rx_sample_dly: u32,
    ) -> Result<Vec<u8>, DownloadError> {
        debug_assert!(len.is_multiple_of(4));
        let max_words_per_tx = (self.rx_depth.saturating_sub(1)).clamp(1, 255) as usize;
        let dr_addr = self.base.wrapping_add(DR_OFF);
        let mut out = Vec::with_capacity(len);

        self.wait_idle(target)?;
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(target, self.base, SER_OFF, 0, "SER")?;
        Self::w32(target, self.base, IMR_OFF, 0, "IMR")?;
        let _ = Self::r32(target, self.base, ICR_OFF, "ICR")?;
        Self::clear_rx_fifo(target, self.base, self.rx_depth)?;
        if baudr != self.current_baudr {
            Self::w32(target, self.base, BAUDR_OFF, baudr, "BAUDR")?;
            self.current_baudr = baudr;
        }
        Self::w32(target, self.base, RX_SAMPLE_DLY_OFF, rx_sample_dly, "RX_SAMPLE_DLY")?;
        // WAIT_CYCLES, INST_L=8bit(0b10), ADDR_L=24bit(0b0110), TRANS_TYPE=0b00 (1-1-N)
        let spi_ctrlr0 =
            ((wait_cycles as u32) << 11) | (0b10 << 8) | (SSI_ADDR_24_BITS << 2);
        Self::w32(target, self.base, SPI_CTRLR0_OFF, spi_ctrlr0, "SPI_CTRLR0")?;
        // SPI_FRF = 0b01(2-line) or 0b10(4-line), DFS_32=31(32-bit), TMOD=0b10(RX-Only)
        let ctrlr0 = (spi_frf << 21) | (31u32 << 16) | (0b10 << 8);
        Self::w32(target, self.base, CTRLR0_OFF, ctrlr0, "CTRLR0")?;
        Self::w32(target, self.base, RXFTLR_OFF, self.rx_depth - 1, "RXFTLR")?;
        Self::w32(target, self.base, TXFTLR_OFF, 0, "TXFTLR")?;

        let mut off = 0usize;
        let mut last_ctrlr1 = u32::MAX;
        let res = (|| -> Result<(), DownloadError> {
            while off < len {
                let words_cnt = ((len - off) / 4).min(max_words_per_tx);
                let cur_addr = start_addr
                    .checked_add(off as u32)
                    .ok_or_else(|| DownloadError::InvalidArg("读地址溢出".into()))?;
                let want_ctrlr1 = (words_cnt - 1) as u32;
                if want_ctrlr1 != last_ctrlr1 {
                    Self::w32(target, self.base, CTRLR1_OFF, want_ctrlr1, "CTRLR1")?;
                    last_ctrlr1 = want_ctrlr1;
                }
                Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
                // 多线 1-1-N 模式下 DR 第 1 帧为指令，第 2 帧为完整 24-bit 地址（1 条 RSP 报文）
                target
                    .write_words_burst(dr_addr, &[cmd as u32, cur_addr & 0x00FF_FFFF])
                    .map_err(|e| DownloadError::Hardware {
                        stage: "ssi-rx",
                        addr: Some(cur_addr),
                        message: format!("批量写入多线读命令 {cmd:#04x} 失败: {e:#}"),
                    })?;
                Self::w32(target, self.base, SER_OFF, 1, "SER")?;
                self.wait_idle(target)?;

                let mut rem = words_cnt;
                while rem > 0 {
                    let burst = rem.min(DR_READ_BURST_WORDS);
                    let words = target.read_words_burst(dr_addr, burst).map_err(|e| {
                        DownloadError::Hardware {
                            stage: "ssi-rx",
                            addr: Some(cur_addr),
                            message: format!("批量读 SSI_DR ({burst} words) 失败: {e:#}"),
                        }
                    })?;
                    for w in words {
                        out.extend_from_slice(&w.to_be_bytes());
                    }
                    rem -= burst;
                }

                Self::w32(target, self.base, SER_OFF, 0, "SER")?;
                Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
                off += words_cnt * 4;
            }
            Ok(())
        })();

        let _ = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let _ = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
        let _ = Self::w32(target, self.base, RX_SAMPLE_DLY_OFF, 0, "RX_SAMPLE_DLY");
        res?;
        Ok(out)
    }

    /// 执行带若干 dummy 字节的单线 1-1-1 EEPROM 读（专用于 `0x5A` SFDP 读取）。
    pub fn eeprom_read_with_dummy(
        &mut self,
        target: &mut FlashTarget,
        freq_hz: u32,
        cmd: u8,
        addr24: u32,
        dummy_bytes: usize,
        rx_len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        if rx_len == 0 || rx_len > self.rx_depth as usize {
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: Some(addr24),
                message: format!("单笔 RX 长度 {rx_len} 超出 rx_depth ({})", self.rx_depth),
            });
        }
        let tx_frames = 4 + dummy_bytes;
        if tx_frames > self.tx_depth as usize {
            return Err(DownloadError::Hardware {
                stage: "ssi-rx",
                addr: Some(addr24),
                message: format!("命令+dummy 帧数 {tx_frames} 超过 tx_depth ({})", self.tx_depth),
            });
        }

        self.wait_idle(target)?;
        self.prepare_common(target, freq_hz, true, 0b11, Some(rx_len))?;
        Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;

        let mut tx_words = Vec::with_capacity(tx_frames);
        tx_words.push(cmd as u32);
        tx_words.push((addr24 >> 16) & 0xFF);
        tx_words.push((addr24 >> 8) & 0xFF);
        tx_words.push(addr24 & 0xFF);
        tx_words.resize(tx_frames, 0x00);
        let dr_addr = self.base.wrapping_add(DR_OFF);
        if let Err(e) = target
            .write_words_burst(dr_addr, &tx_words)
            .map_err(|e| DownloadError::Hardware {
                stage: "ssi-rx",
                addr: Some(addr24),
                message: format!("写 SFDP 命令帧失败: {e:#}"),
            })
        {
            self.force_disable(target);
            return Err(e);
        }

        Self::w32(target, self.base, SER_OFF, 1, "SER")?;
        let read_res = (|| -> Result<Vec<u8>, DownloadError> {
            self.wait_rx_done(target, Some(addr24), rx_len)?;
            let mut out = Vec::with_capacity(rx_len);
            let mut rem = rx_len;
            while rem > 0 {
                let burst = rem.min(DR_READ_BURST_WORDS);
                let words = target.read_words_burst(dr_addr, burst).map_err(|e| {
                    DownloadError::Hardware {
                        stage: "ssi-rx",
                        addr: Some(addr24),
                        message: format!("批量读 SFDP 数据失败: {e:#}"),
                    }
                })?;
                for w in words {
                    out.push((w & 0xFF) as u8);
                }
                rem -= burst;
            }
            Ok(out)
        })();
        let cleanup_res = self.finish_transfer(target);
        let data = read_res?;
        cleanup_res?;
        Ok(data)
    }

    /// 单线 1-1-1 `0x03` 8-bit 帧 + `DR0..DR35` 批量连续读取（回退与 Mock 兼容通道）。
    fn read_single_8bit_fast(
        &mut self,
        target: &mut FlashTarget,
        start_addr: u32,
        len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        let max_chunk = (self.rx_depth.saturating_sub(1)).clamp(1, 65_536) as usize;
        let dr_addr = self.base.wrapping_add(DR_OFF);
        let mut out = Vec::with_capacity(len);

        self.wait_idle(target)?;
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(target, self.base, SER_OFF, 0, "SER")?;
        Self::w32(target, self.base, IMR_OFF, 0, "IMR")?;
        let _ = Self::r32(target, self.base, ICR_OFF, "ICR")?;
        Self::clear_rx_fifo(target, self.base, self.rx_depth)?;
        let baudr = calc_baudr(self.apb_clk_hz, FREQ_READ_HZ)?;
        if baudr != self.current_baudr {
            Self::w32(target, self.base, BAUDR_OFF, baudr, "BAUDR")?;
            self.current_baudr = baudr;
        }
        Self::w32(target, self.base, RX_SAMPLE_DLY_OFF, 0, "RX_SAMPLE_DLY")?;
        Self::w32(
            target,
            self.base,
            SPI_CTRLR0_OFF,
            (0b10 << 8) | (SSI_ADDR_24_BITS << 2),
            "SPI_CTRLR0",
        )?;
        Self::w32(
            target,
            self.base,
            CTRLR0_OFF,
            (0b111 << 16) | (0b11 << 8),
            "CTRLR0",
        )?;
        Self::w32(target, self.base, RXFTLR_OFF, self.rx_depth - 1, "RXFTLR")?;
        Self::w32(target, self.base, TXFTLR_OFF, 0, "TXFTLR")?;

        let mut off = 0usize;
        let mut last_ctrlr1 = u32::MAX;
        let res = (|| -> Result<(), DownloadError> {
            while off < len {
                let chunk_len = (len - off).min(max_chunk);
                let cur_addr = start_addr
                    .checked_add(off as u32)
                    .ok_or_else(|| DownloadError::InvalidArg("读地址溢出".into()))?;
                let want_ctrlr1 = (chunk_len - 1) as u32;
                if want_ctrlr1 != last_ctrlr1 {
                    Self::w32(target, self.base, CTRLR1_OFF, want_ctrlr1, "CTRLR1")?;
                    last_ctrlr1 = want_ctrlr1;
                }
                Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
                let cmd_words = [
                    0x03u32,
                    (cur_addr >> 16) & 0xFF,
                    (cur_addr >> 8) & 0xFF,
                    cur_addr & 0xFF,
                ];
                target
                    .write_words_burst(dr_addr, &cmd_words)
                    .map_err(|e| DownloadError::Hardware {
                        stage: "ssi-rx",
                        addr: Some(cur_addr),
                        message: format!("批量写入 0x03 读命令失败: {e:#}"),
                    })?;
                Self::w32(target, self.base, SER_OFF, 1, "SER")?;
                self.wait_rx_done(target, Some(cur_addr), chunk_len)?;

                let mut rem = chunk_len;
                while rem > 0 {
                    let burst = rem.min(DR_READ_BURST_WORDS);
                    let words = target.read_words_burst(dr_addr, burst).map_err(|e| {
                        DownloadError::Hardware {
                            stage: "ssi-rx",
                            addr: Some(cur_addr),
                            message: format!("批量读 SSI_DR ({burst} words) 失败: {e:#}"),
                        }
                    })?;
                    for w in words {
                        out.push((w & 0xFF) as u8);
                    }
                    rem -= burst;
                }

                Self::w32(target, self.base, SER_OFF, 0, "SER")?;
                Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
                off += chunk_len;
            }
            Ok(())
        })();

        let _ = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let _ = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
        res?;
        Ok(out)
    }

    /// 高速连续页编程（支持任意长度连续数据，不局限于 4 KiB）：
    /// - 自动跳过全 `0xFF` 页（擦除后已为 `0xFF`）；
    /// - 当页数据为 4 字节倍数且 `tx_depth >= 1 + len/4`（如完整 256B 页仅需 65 帧 <= 256）时，
    ///   使用 `DFS_32=31`（32-bit 帧）+ `DR0..DR30`（31 words/包）批量写入（整页仅 3 条二进制 RSP 报文）；
    /// - 否则自动使用 8-bit 帧 + DR 批量写入兼容小 FIFO 芯片。
    pub fn program_region_fast(
        &mut self,
        target: &mut FlashTarget,
        start_addr: u32,
        data: &[u8],
        page_timeout: Duration,
    ) -> Result<(), DownloadError> {
        if data.is_empty() {
            return Ok(());
        }
        let dr_addr = self.base.wrapping_add(DR_OFF);
        let max_tx_8bit = (self.tx_depth.saturating_sub(4)).max(1) as usize;

        // 一次性配置整个写阶段共享的常量寄存器（减少每页冗余往返）
        self.wait_idle(target)?;
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(target, self.base, SER_OFF, 0, "SER")?;
        Self::w32(target, self.base, IMR_OFF, 0, "IMR")?;
        let _ = Self::r32(target, self.base, ICR_OFF, "ICR")?;
        Self::clear_rx_fifo(target, self.base, self.rx_depth)?;
        let baudr = calc_baudr(self.apb_clk_hz, FREQ_WRITE_HZ)?;
        if baudr != self.current_baudr {
            Self::w32(target, self.base, BAUDR_OFF, baudr, "BAUDR")?;
            self.current_baudr = baudr;
        }
        Self::w32(target, self.base, RX_SAMPLE_DLY_OFF, 0, "RX_SAMPLE_DLY")?;
        Self::w32(
            target,
            self.base,
            SPI_CTRLR0_OFF,
            (0b10 << 8) | (SSI_ADDR_24_BITS << 2),
            "SPI_CTRLR0",
        )?;
        Self::w32(target, self.base, RXFTLR_OFF, self.rx_depth - 1, "RXFTLR")?;
        Self::w32(target, self.base, TXFTLR_OFF, 0, "TXFTLR")?;
        Self::w32(target, self.base, CTRLR1_OFF, 0, "CTRLR1")?;

        let mut off = 0usize;
        let res = (|| -> Result<(), DownloadError> {
            while off < data.len() {
                let cur_addr = start_addr + off as u32;
                let page_rem = 256usize - ((cur_addr as usize) & 0xFF);
                let page_len = (data.len() - off).min(page_rem);
                let page_slice = &data[off..off + page_len];

                // 擦除后全为 0xFF：全 0xFF 页直接跳过编程
                if page_slice.iter().all(|&b| b == 0xFF) {
                    off += page_len;
                    continue;
                }

                // 当页长为 4 字节倍数且 TX FIFO 能整页装下 32-bit 帧时，走 32-bit 极速路径
                // （支持 4 线 0x32 / 2 线 0xA2 增强型 1-1-N 写，或标准 1 线 0x02 写）
                let enhanced_prog = self.timing.prog_lines == 4 || self.timing.prog_lines == 2;
                let need_frames = if enhanced_prog {
                    2 + page_len / 4
                } else {
                    1 + page_len / 4
                };
                if page_len.is_multiple_of(4) && need_frames <= self.tx_depth as usize {
                    self.fast_wren(target)?;
                    Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
                    let spi_frf = match self.timing.prog_lines {
                        4 => 0b10u32,
                        2 => 0b01u32,
                        _ => 0b00u32,
                    };
                    Self::w32(
                        target,
                        self.base,
                        CTRLR0_OFF,
                        (spi_frf << 21) | (31u32 << 16) | (0b01 << 8),
                        "CTRLR0",
                    )?;
                    Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;

                    let mut words = Vec::with_capacity(need_frames);
                    if enhanced_prog {
                        words.push(self.timing.prog_cmd as u32);
                        words.push(cur_addr & 0x00FF_FFFF);
                    } else {
                        words.push(((self.timing.prog_cmd as u32) << 24) | (cur_addr & 0x00FF_FFFF));
                    }
                    for c in page_slice.chunks_exact(4) {
                        words.push(u32::from_be_bytes(c.try_into().unwrap()));
                    }
                    for burst in words.chunks(DR_WRITE_BURST_WORDS) {
                        target.write_words_burst(dr_addr, burst).map_err(|e| {
                            DownloadError::Hardware {
                                stage: "write",
                                addr: Some(cur_addr),
                                message: format!("批量写入 32-bit 页数据失败: {e:#}"),
                            }
                        })?;
                    }
                    Self::w32(target, self.base, SER_OFF, 1, "SER")?;
                    self.wait_idle(target)?;
                    Self::w32(target, self.base, SER_OFF, 0, "SER")?;
                    self.fast_wait_wip(target, page_timeout, cur_addr)?;
                } else {
                    // 小 FIFO 或非 4 字节倍数碎片：走 8-bit 帧 + DR 批量写入
                    let mut sub = 0usize;
                    while sub < page_len {
                        let sub_addr = cur_addr + sub as u32;
                        let sub_len = (page_len - sub).min(max_tx_8bit);
                        let sub_slice = &page_slice[sub..sub + sub_len];
                        self.fast_wren(target)?;
                        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
                        Self::w32(
                            target,
                            self.base,
                            CTRLR0_OFF,
                            (0b111 << 16) | (0b01 << 8),
                            "CTRLR0",
                        )?;
                        Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;

                        let mut words = Vec::with_capacity(4 + sub_len);
                        words.push(0x02u32);
                        words.push((sub_addr >> 16) & 0xFF);
                        words.push((sub_addr >> 8) & 0xFF);
                        words.push(sub_addr & 0xFF);
                        words.extend(sub_slice.iter().map(|&b| b as u32));
                        for burst in words.chunks(DR_WRITE_BURST_WORDS) {
                            target.write_words_burst(dr_addr, burst).map_err(|e| {
                                DownloadError::Hardware {
                                    stage: "write",
                                    addr: Some(sub_addr),
                                    message: format!("批量写入 8-bit 页数据失败: {e:#}"),
                                }
                            })?;
                        }
                        Self::w32(target, self.base, SER_OFF, 1, "SER")?;
                        self.wait_idle(target)?;
                        Self::w32(target, self.base, SER_OFF, 0, "SER")?;
                        self.fast_wait_wip(target, page_timeout, sub_addr)?;
                        sub += sub_len;
                    }
                }

                off += page_len;
            }
            Ok(())
        })();

        let _ = Self::w32(target, self.base, SER_OFF, 0, "SER");
        let _ = Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR");
        res
    }

    fn fast_wren(&self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(
            target,
            self.base,
            CTRLR0_OFF,
            (0b111 << 16) | (0b01 << 8),
            "CTRLR0",
        )?;
        Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
        Self::w32(target, self.base, DR_OFF, 0x06, "DR(WREN)")?;
        Self::w32(target, self.base, SER_OFF, 1, "SER")?;
        self.wait_idle(target)?;
        Self::w32(target, self.base, SER_OFF, 0, "SER")
    }

    fn fast_wait_wip(
        &self,
        target: &mut FlashTarget,
        timeout: Duration,
        addr: u32,
    ) -> Result<(), DownloadError> {
        Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
        Self::w32(
            target,
            self.base,
            CTRLR0_OFF,
            (0b111 << 16) | (0b11 << 8),
            "CTRLR0",
        )?;
        let deadline = Instant::now() + timeout;
        loop {
            Self::w32(target, self.base, SSIENR_OFF, 1, "SSIENR")?;
            Self::w32(target, self.base, DR_OFF, 0x05, "DR(RDSR)")?;
            Self::w32(target, self.base, SER_OFF, 1, "SER")?;
            self.wait_idle(target)?;
            let sr1 = (Self::r32(target, self.base, DR_OFF, "DR(SR1)")? & 0xFF) as u8;
            Self::w32(target, self.base, SER_OFF, 0, "SER")?;
            Self::w32(target, self.base, SSIENR_OFF, 0, "SSIENR")?;
            if (sr1 & 1) == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DownloadError::Hardware {
                    stage: "write",
                    addr: Some(addr),
                    message: format!("等待 Flash WIP 清零超时 (SR1={sr1:#04x})"),
                });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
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
            let dr_addr = self.base.wrapping_add(DR_OFF);
            let mut rem = rx_len;
            while rem > 0 {
                let burst = rem.min(DR_READ_BURST_WORDS);
                if burst == 1 {
                    let v = Self::r32(target, self.base, DR_OFF, "DR")?;
                    out.push((v & 0xFF) as u8);
                } else {
                    let words = target.read_words_burst(dr_addr, burst).map_err(|e| {
                        DownloadError::Hardware {
                            stage: "ssi-rx",
                            addr: addr24,
                            message: format!("批量读 SSI_DR ({burst} words) 失败: {e:#}"),
                        }
                    })?;
                    for w in words {
                        out.push((w & 0xFF) as u8);
                    }
                }
                rem -= burst;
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
        let mut words = Vec::with_capacity(1 + if addr24.is_some() { 3 } else { 0 } + payload.len());
        words.push(cmd as u32);
        if let Some(addr) = addr24 {
            words.push((addr >> 16) & 0xFF);
            words.push((addr >> 8) & 0xFF);
            words.push(addr & 0xFF);
        }
        words.extend(payload.iter().map(|&b| b as u32));

        let dr_addr = self.base.wrapping_add(DR_OFF);
        for burst in words.chunks(DR_WRITE_BURST_WORDS) {
            if burst.len() == 1 {
                Self::w32(target, self.base, DR_OFF, burst[0], "DR")?;
            } else {
                target.write_words_burst(dr_addr, burst).map_err(|e| {
                    DownloadError::Hardware {
                        stage: "ssi-tx",
                        addr: addr24,
                        message: format!("批量写 SSI_DR ({} words) 失败: {e:#}", burst.len()),
                    }
                })?;
            }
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

    /// 二分法动态探测 TX/RX FIFO 深度（在 `0..=256` 中寻找首个写入后读回不相等的值）。
    /// 相比逐一试写 0..=256，从最多 514 次 RSP 往返压到最多 20 次往返，结果完全等价。
    fn probe_fifo_depth(
        target: &mut FlashTarget,
        base: u32,
        reg_off: u32,
        name: &str,
    ) -> Result<u32, DownloadError> {
        let reg_addr = base.wrapping_add(reg_off);

        Self::w32(target, base, reg_off, 0, name)?;
        let got0 = Self::r32(target, base, reg_off, name)?;
        if got0 != 0 {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(reg_addr),
                message: format!(
                    "探测 {name} ({reg_addr:#010x}) 失败: 写入 0 读回 {got0:#x}，深度为 0"
                ),
            });
        }

        Self::w32(target, base, reg_off, 256, name)?;
        let got256 = Self::r32(target, base, reg_off, name)?;
        if got256 == 256 {
            return Err(DownloadError::Hardware {
                stage: "ssi-fifo-probe",
                addr: Some(reg_addr),
                message: format!(
                    "探测 {name} ({reg_addr:#010x}) 失败: 试写 256 仍匹配，无法确定 FIFO 深度"
                ),
            });
        }

        // 不变式：lo 满足读回 == lo，hi 满足读回 != hi，最终 hi 即为精确 FIFO 深度
        let mut lo = 0u32;
        let mut hi = 256u32;
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            Self::w32(target, base, reg_off, mid, name)?;
            let got = Self::r32(target, base, reg_off, name)?;
            if got == mid {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(hi)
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
        assert_eq!(calc_baudr(25_000_000, FREQ_WRITE_HZ).unwrap(), 2);
        assert_eq!(calc_baudr(50_000_000, FREQ_WRITE_HZ).unwrap(), 4);
        assert_eq!(calc_baudr(25_000_000, FREQ_READ_HZ).unwrap(), 2);
        assert_eq!(calc_baudr(50_000_000, 25_000_000).unwrap(), 2);
        assert!(calc_baudr(0, 5_000_000).is_err());
        assert!(calc_baudr(25_000_000, 0).is_err());
    }

    #[test]
    fn pick_best_delay_window_selects_longest_midpoint() {
        assert_eq!(pick_best_delay_window(&[]), None);
        assert_eq!(pick_best_delay_window(&[1]), Some((1, 1, 1)));
        assert_eq!(pick_best_delay_window(&[0, 1, 2]), Some((1, 0, 2)));
        // 两段窗口 [0..=1] 与 [3..=7] -> 选更长的 [3..=7] 中值 5
        assert_eq!(pick_best_delay_window(&[0, 1, 3, 4, 5, 6, 7]), Some((5, 3, 7)));
    }
}
