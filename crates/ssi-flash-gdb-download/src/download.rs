//! 逐扇区烧录主循环、eSRAM 暂存与核对、串口状态联动与收尾处理。

use std::{
    fs::{self, File},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use croft_cortex_m3_debug::{
    FlashTarget, LinkHealth, TargetPeer, TargetSpec, writes_enabled,
};

use crate::{
    DownloadError,
    chip::{self, ChipConfig},
    nor::{self, EraseChunk, FlashModel, SECTOR_SIZE},
    protect::{self, LockReport, RelockReport, SavedLockState, StatusRegIo, UnlockReport},
    ram_loader::{RamFlashLoader, ieee_crc32_update},
    request::{BusWidthMode, DownloadPlan, FlashController, TargetDownloadPlan, WritePlan},
    sfc::SfcController,
    sfdp::SfdpInfo,
    ssi::SsiController,
    uart::UartController,
};

/// 连续写入流式批大小（16 KiB，兼顾高速吞吐与每笔实时打印速率/取消响应）。
const WRITE_BATCH_SIZE: usize = 16 * 1024;
/// 统一读回校验流式批大小（64 KiB）。
const VERIFY_BATCH_SIZE: usize = 64 * 1024;

/// 统一的 Flash 控制器后端（SSI 或 SFC），共享逐扇区 eSRAM 缓冲与串口状态流程。
enum FlashBackend {
    Ssi(SsiController),
    Sfc(SfcController),
}

impl FlashBackend {
    fn probe(
        &mut self,
        target: &mut FlashTarget,
    ) -> Result<(FlashModel, Option<SfdpInfo>), DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::probe(target, ssi),
            Self::Sfc(sfc) => sfc.probe(target),
        }
    }

    fn read_data(
        &mut self,
        target: &mut FlashTarget,
        start_addr: u32,
        len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::read_data(target, ssi, start_addr, len),
            Self::Sfc(sfc) => sfc.read_data(target, start_addr, len),
        }
    }

    fn read_data_accel(
        &mut self,
        target: &mut FlashTarget,
        ram_loader: Option<&RamFlashLoader>,
        start_addr: u32,
        len: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, DownloadError> {
        if let (Self::Ssi(ssi), Some(loader)) = (&mut *self, ram_loader) {
            let res = loader.read_data(target, ssi, start_addr, len, cancel);
            ssi.invalidate_cached_baudr();
            return res;
        }
        self.read_data(target, start_addr, len)
    }

    fn program_region_accel(
        &mut self,
        target: &mut FlashTarget,
        ram_loader: Option<&RamFlashLoader>,
        model: &FlashModel,
        start_addr: u32,
        data: &[u8],
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        if let (Self::Ssi(ssi), Some(loader)) = (&mut *self, ram_loader) {
            let res = loader.program_region(target, ssi, start_addr, data, cancel);
            ssi.invalidate_cached_baudr();
            return res;
        }
        self.program_region(target, model, start_addr, data)
    }

    fn verify_crc32_accel(
        &mut self,
        target: &mut FlashTarget,
        ram_loader: Option<&RamFlashLoader>,
        start_addr: u32,
        len: usize,
        cancel: &AtomicBool,
    ) -> Result<Option<u32>, DownloadError> {
        if let (Self::Ssi(ssi), Some(loader)) = (&mut *self, ram_loader) {
            let res = loader.verify_crc32(target, ssi, start_addr, len, cancel);
            ssi.invalidate_cached_baudr();
            return res.map(Some);
        }
        Ok(None)
    }

    fn erase_block(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        chunk: EraseChunk,
    ) -> Result<(), DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::erase_block(target, ssi, model, chunk),
            Self::Sfc(sfc) => sfc.erase_block(target, model, chunk),
        }
    }

    fn program_region(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        start_addr: u32,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::program_region(target, ssi, model, start_addr, data),
            Self::Sfc(sfc) => sfc.program_region(target, model, start_addr, data),
        }
    }

    fn negotiate_bus(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        mode: BusWidthMode,
        allow_write_qe: bool,
        override_sample: Option<(u32, [u8; 16])>,
    ) -> Result<(), DownloadError> {
        let quad_qe_ready = if matches!(mode, BusWidthMode::Auto | BusWidthMode::Quad4Line)
            && model.read_4line.is_some()
        {
            let mut io = BackendStatusIo {
                target,
                backend: self,
            };
            nor::ensure_quad_enable(&mut io, model, allow_write_qe)?
        } else {
            false
        };

        match self {
            Self::Ssi(ssi) => {
                let sample = match override_sample {
                    Some(s) => Some(s),
                    None => ssi
                        .eeprom_read(target, crate::ssi::FREQ_INIT_HZ, nor::CMD_READ_1LINE, Some(0), 16)
                        .ok()
                        .and_then(|v| {
                            let arr: [u8; 16] = v.try_into().ok()?;
                            arr.iter().any(|&b| b != arr[0]).then_some((0u32, arr))
                        }),
                };
                let _ = ssi.negotiate_bus_and_timing(target, model, mode, quad_qe_ready, sample)?;
                Ok(())
            }
            Self::Sfc(sfc) => sfc.negotiate_bus_width(target, model, mode, quad_qe_ready),
        }
    }

    fn is_timing_calibrated(&self) -> bool {
        match self {
            Self::Ssi(ssi) => ssi.is_timing_calibrated(),
            Self::Sfc(_) => true,
        }
    }

    fn read_mode_desc(&self) -> String {
        match self {
            Self::Ssi(ssi) => ssi.timing().describe(),
            Self::Sfc(sfc) => sfc.mode_desc(),
        }
    }

    fn wait_idle_and_shutdown(&mut self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        match self {
            Self::Ssi(ssi) => {
                let _ = nor::wait_wip_clear(
                    target,
                    ssi,
                    crate::ssi::FREQ_WRITE_HZ,
                    Duration::from_millis(500),
                    "shutdown",
                    None,
                );
                ssi.shutdown(target)
            }
            Self::Sfc(sfc) => sfc.shutdown(target),
        }
    }

    fn fifo_depths(&self) -> (u32, u32) {
        match self {
            Self::Ssi(ssi) => (ssi.tx_depth(), ssi.rx_depth()),
            Self::Sfc(_) => (0, 0),
        }
    }
}

struct BackendStatusIo<'a> {
    target: &'a mut FlashTarget,
    backend: &'a mut FlashBackend,
}

impl StatusRegIo for BackendStatusIo<'_> {
    fn read_sr1(&mut self) -> Result<u8, DownloadError> {
        match self.backend {
            FlashBackend::Ssi(ssi) => {
                nor::read_status1(self.target, ssi, crate::ssi::FREQ_WRITE_HZ)
            }
            FlashBackend::Sfc(sfc) => sfc.read_status1(self.target),
        }
    }

    fn read_sr2(&mut self) -> Result<u8, DownloadError> {
        match self.backend {
            FlashBackend::Ssi(ssi) => {
                nor::read_status2(self.target, ssi, crate::ssi::FREQ_WRITE_HZ)
            }
            FlashBackend::Sfc(sfc) => sfc.read_status2(self.target),
        }
    }

    fn read_cr(&mut self) -> Result<u8, DownloadError> {
        match self.backend {
            FlashBackend::Ssi(ssi) => {
                nor::read_config_reg(self.target, ssi, crate::ssi::FREQ_WRITE_HZ)
            }
            FlashBackend::Sfc(sfc) => sfc.read_config_reg(self.target),
        }
    }

    fn write_sr_multi(&mut self, model: &FlashModel, bytes: &[u8]) -> Result<(), DownloadError> {
        match self.backend {
            FlashBackend::Ssi(ssi) => nor::write_status_regs(self.target, ssi, model, bytes),
            FlashBackend::Sfc(sfc) => sfc.write_status_regs(self.target, model, bytes),
        }
    }

    fn write_sr2(&mut self, model: &FlashModel, sr2: u8) -> Result<(), DownloadError> {
        match self.backend {
            FlashBackend::Ssi(ssi) => nor::write_status2_reg(self.target, ssi, model, sr2),
            FlashBackend::Sfc(sfc) => sfc.write_status2_reg(self.target, model, sr2),
        }
    }
}

/// 进度上报阶段标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressStage {
    Connecting,
    InitClock,
    InitUart,
    InitSsi,
    ProbeFlash,
    UnlockFlash,
    PreReadSector,
    StageEsram,
    VerifyEsram,
    EraseSector,
    CheckErase,
    WriteSector,
    VerifySector,
    DumpFlash,
    LockFlash,
    Finished,
}

/// 同步回调给调用方（CLI / Croft）的进度事件。
#[derive(Debug, Clone)]
pub struct ProgressEvent {
    pub stage: ProgressStage,
    pub sector_index: usize,
    pub total_sectors: usize,
    pub file_offset: u64,
    pub flash_addr: u64,
    pub verified_bytes: u64,
    pub total_bytes: u64,
    pub message: String,
}

/// 通用双后端烧录/导出成功报告（支持 TCP 与 J-Link USB，不伪造 SocketAddr）。
#[derive(Debug, Clone)]
pub struct TargetDownloadReport {
    pub chip_name: String,
    pub controller: FlashController,
    pub configured_target: String,
    pub peer: TargetPeer,
    pub cpuid: u32,
    pub apb_clk_hz: u32,
    pub ssi_base: u32,
    pub sfc_reg_base: Option<u32>,
    pub sfc_mem_base: Option<u32>,
    pub uart_base: u32,
    pub tx_fifo_depth: u32,
    pub rx_fifo_depth: u32,
    pub jedec_id: u32,
    pub flash_model: String,
    pub from_sfdp: bool,
    pub bus_desc: String,
    pub flash_capacity: u64,
    pub flash_addr: u64,
    pub size: u64,
    pub sectors_processed: usize,
    pub dump_path: Option<PathBuf>,
    /// 从擦除开始到全部写入完成的吞吐率（KB/s，仅烧录模式存在）。
    pub write_speed_kbs: Option<f64>,
    pub unlock_report: Option<UnlockReport>,
    pub lock_report: Option<LockReport>,
    pub relock_report: Option<RelockReport>,
    pub elapsed: Duration,
}

impl TargetDownloadReport {
    /// 生成烧录或导出完成后的总字节/用时/速率统计行；纯写保护（无数据传输）返回 `None`。
    pub fn transfer_rate_summary(&self) -> Option<String> {
        format_transfer_rate_summary(self.size, self.dump_path.is_some(), self.elapsed)
    }

    /// 转换为旧 TCP 报告（仅当实际对端为 TCP 时成功）。
    pub fn try_into_tcp_report(self) -> Result<DownloadReport, DownloadError> {
        let tcp_peer = self.peer.tcp_addr().ok_or_else(|| {
            DownloadError::Hardware {
                stage: "report",
                addr: None,
                message: "USB 目标报告不能转换为旧 TCP DownloadReport".into(),
            }
        })?;
        Ok(DownloadReport {
            chip_name: self.chip_name,
            controller: self.controller,
            configured_server: self.configured_target,
            peer: tcp_peer,
            cpuid: self.cpuid,
            apb_clk_hz: self.apb_clk_hz,
            ssi_base: self.ssi_base,
            sfc_reg_base: self.sfc_reg_base,
            sfc_mem_base: self.sfc_mem_base,
            uart_base: self.uart_base,
            tx_fifo_depth: self.tx_fifo_depth,
            rx_fifo_depth: self.rx_fifo_depth,
            jedec_id: self.jedec_id,
            flash_model: self.flash_model,
            from_sfdp: self.from_sfdp,
            bus_desc: self.bus_desc,
            flash_capacity: self.flash_capacity,
            flash_addr: self.flash_addr,
            size: self.size,
            sectors_processed: self.sectors_processed,
            dump_path: self.dump_path,
            write_speed_kbs: self.write_speed_kbs,
            unlock_report: self.unlock_report,
            lock_report: self.lock_report,
            relock_report: self.relock_report,
            elapsed: self.elapsed,
        })
    }
}

/// 烧录成功报告（旧 TCP 专用结构，保留以兼容现有调用方）。
#[derive(Debug, Clone)]
pub struct DownloadReport {
    pub chip_name: String,
    pub controller: FlashController,
    pub configured_server: String,
    pub peer: SocketAddr,
    pub cpuid: u32,
    pub apb_clk_hz: u32,
    pub ssi_base: u32,
    pub sfc_reg_base: Option<u32>,
    pub sfc_mem_base: Option<u32>,
    pub uart_base: u32,
    pub tx_fifo_depth: u32,
    pub rx_fifo_depth: u32,
    pub jedec_id: u32,
    pub flash_model: String,
    pub from_sfdp: bool,
    pub bus_desc: String,
    pub flash_capacity: u64,
    pub flash_addr: u64,
    pub size: u64,
    pub sectors_processed: usize,
    pub dump_path: Option<PathBuf>,
    /// 从擦除开始到全部写入完成的吞吐率（KB/s，仅烧录模式存在）。
    pub write_speed_kbs: Option<f64>,
    pub unlock_report: Option<UnlockReport>,
    pub lock_report: Option<LockReport>,
    pub relock_report: Option<RelockReport>,
    pub elapsed: Duration,
}

impl DownloadReport {
    /// 生成烧录或导出完成后的总字节/用时/速率统计行；纯写保护（无数据传输）返回 `None`。
    pub fn transfer_rate_summary(&self) -> Option<String> {
        format_transfer_rate_summary(self.size, self.dump_path.is_some(), self.elapsed)
    }
}

fn format_transfer_rate_summary(size: u64, is_dump: bool, elapsed: Duration) -> Option<String> {
    if size == 0 {
        return None;
    }
    let total_kb = size as f64 / 1024.0;
    let secs = elapsed.as_secs_f64();
    let rate_kbs = total_kb / secs.max(1e-6);
    let label = if is_dump { "导出速率" } else { "烧录速率" };
    Some(format!(
        "{label}: 总字节 {total_kb:.2} KB，用时 {secs:.2} 秒，速率 {rate_kbs:.2} KB/s"
    ))
}

/// 构造 `--dump-flash` 同目录临时文件路径（写入完成并 sync 后原子 rename 替换目标）。
fn make_dump_partial_path(out_path: &Path) -> PathBuf {
    let pid = std::process::id();
    let fname = out_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("flash_dump");
    let partial_name = format!(".{fname}.{pid}.partial");
    match out_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(partial_name),
        _ => PathBuf::from(partial_name),
    }
}

/// 只读探测并读取指定 Flash 区间（兼容旧 TCP 入口，使用 SSI 控制器，不擦不写 Flash）。
pub fn read_flash_region(
    chip: &ChipConfig,
    gdb_server: &str,
    flash_addr: u32,
    len: usize,
) -> Result<(FlashModel, Vec<u8>), DownloadError> {
    let spec = TargetSpec::GdbServer {
        addr: gdb_server.to_string(),
    };
    read_flash_region_with_target(chip, &spec, flash_addr, len)
}

/// 只读探测并读取指定 Flash 区间（通用 TCP / J-Link USB 入口，使用 SSI 控制器，不擦不写 Flash）。
pub fn read_flash_region_with_target(
    chip: &ChipConfig,
    spec: &TargetSpec,
    flash_addr: u32,
    len: usize,
) -> Result<(FlashModel, Vec<u8>), DownloadError> {
    let mut target = FlashTarget::connect_spec(
        spec,
        FlashTarget::DEFAULT_CONNECT_TIMEOUT_MS,
        FlashTarget::DEFAULT_REQUEST_TIMEOUT_MS,
    )
    .map_err(|e| DownloadError::Connect {
        addr: spec.describe(),
        message: format!("{e:#}"),
    })?;
    let apb_clk_hz = chip::init_clocks(&mut target, chip)?;
    let mut ssi = SsiController::init(&mut target, chip, apb_clk_hz)?;
    let (model, _) = nor::probe(&mut target, &mut ssi)?;
    let end = (flash_addr as u64)
        .checked_add(len as u64)
        .ok_or_else(|| DownloadError::InvalidArg("读取地址溢出".into()))?;
    nor::validate_range(&model, flash_addr as u64, len as u64, end)?;

    let data = nor::read_data(&mut target, &mut ssi, flash_addr, len)?;
    let _ = ssi.shutdown(&mut target);
    Ok((model, data))
}

/// 同步执行一次完整的 SSI / SFC Flash 烧录任务（旧 TCP 兼容入口，内部转发至 `download_target`）。
pub fn download<F>(
    plan: DownloadPlan,
    on_progress: F,
    cancel: &AtomicBool,
) -> Result<DownloadReport, DownloadError>
where
    F: FnMut(ProgressEvent),
{
    let report = download_target(plan.into_target_plan(), on_progress, cancel)?;
    report.try_into_tcp_report()
}

/// 同步执行一次完整的双后端（TCP / J-Link USB）SSI / SFC Flash 烧录、导出或写保护任务。
pub fn download_target<F>(
    mut plan: TargetDownloadPlan,
    mut on_progress: F,
    cancel: &AtomicBool,
) -> Result<TargetDownloadReport, DownloadError>
where
    F: FnMut(ProgressEvent),
{
    let started_at = Instant::now();

    // 库入口复验：防止调用方手工构造相互矛盾的只读导出与写入计划
    if plan.dump.is_some()
        && (plan.write.is_some() || plan.unlock || plan.lock.is_some() || plan.relock)
    {
        return Err(DownloadError::InvalidArg(
            "--dump-flash 为只读导出模式，不能与写入或写保护修改同时执行".into(),
        ));
    }

    // 仅只读导出（--dump-flash）免受禁写策略阻断；写入与写保护修改均需遵守 writes_enabled()
    if plan.dump.is_none() && !writes_enabled() {
        return Err(DownloadError::WriteDisabled);
    }

    let mut total_sectors = plan.write.as_ref().map_or(0, |w| w.sectors.len());
    let mut total_bytes = plan
        .write
        .as_ref()
        .map(|w| w.size)
        .or_else(|| plan.dump.as_ref().and_then(|d| d.requested_size))
        .unwrap_or(0);
    let initial_file_offset = plan.write.as_ref().map_or(0, |w| w.bin_offset);
    let initial_flash_addr = plan
        .write
        .as_ref()
        .map(|w| w.flash_addr)
        .or_else(|| plan.dump.as_ref().map(|d| d.flash_addr))
        .or_else(|| plan.lock.map(|l| l.offset))
        .unwrap_or(0);

    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled {
            verified_bytes: 0,
            total_bytes,
        });
    }

    let configured_target = plan.connection.describe();
    let target_spec = plan.connection.to_target_spec();

    on_progress(ProgressEvent {
        stage: ProgressStage::Connecting,
        sector_index: 0,
        total_sectors,
        file_offset: initial_file_offset,
        flash_addr: initial_flash_addr,
        verified_bytes: 0,
        total_bytes,
        message: if plan.connection.is_usb() {
            format!("连接 J-Link USB 目标 {configured_target} ...")
        } else {
            format!("连接 GDB Server {configured_target} ...")
        },
    });

    let mut target = FlashTarget::connect_spec(
        &target_spec,
        FlashTarget::DEFAULT_CONNECT_TIMEOUT_MS,
        FlashTarget::DEFAULT_REQUEST_TIMEOUT_MS,
    )
    .map_err(|e| DownloadError::Connect {
        addr: configured_target.clone(),
        message: format!("{e:#}"),
    })?;
    let peer = target.peer_info().clone();
    let cpuid = target.cpuid();

    // 初始化时钟（--25mhz 模式跳过全部 SYSCTL 寄存器访问，APB 固定为 25 MHz）
    on_progress(ProgressEvent {
        stage: ProgressStage::InitClock,
        sector_index: 0,
        total_sectors,
        file_offset: initial_file_offset,
        flash_addr: initial_flash_addr,
        verified_bytes: 0,
        total_bytes,
        message: if plan.fixed_apb_25mhz {
            format!(
                "已连接 {peer} (CPUID={cpuid:#010x})，启用 --25mhz 无 SYSCTL 模式（APB 固定 25MHz）"
            )
        } else {
            format!(
                "已连接 {peer} (CPUID={cpuid:#010x})，初始化 {} 时钟 ...",
                plan.chip.name
            )
        },
    });
    let apb_clk_hz = chip::init_clocks(&mut target, &plan.chip)?;

    // 仅在显式开启 `--uart` 时初始化板端串口并输出启动行，默认跳过以节省耗时且不碰 UART 寄存器
    let uart = if plan.enable_uart {
        on_progress(ProgressEvent {
            stage: ProgressStage::InitUart,
            sector_index: 0,
            total_sectors,
            file_offset: initial_file_offset,
            flash_addr: initial_flash_addr,
            verified_bytes: 0,
            total_bytes,
            message: format!(
                "初始化板端串口 UART={:#010x} ({} 8N1, APB={}MHz) ...",
                plan.chip.uart_base,
                plan.chip.uart_baud,
                apb_clk_hz / 1_000_000
            ),
        });
        let u = UartController::init(&mut target, &plan.chip, apb_clk_hz)?;
        match plan.controller {
            FlashController::Ssi => u.log_start(&mut target, plan.chip.name, plan.chip.ssi_base)?,
            FlashController::Sfc => u.log_start_sfc(
                &mut target,
                plan.chip.name,
                plan.chip.sfc_reg_base.unwrap_or(0),
                plan.chip.sfc_mem_base.unwrap_or(0),
            )?,
        }
        u
    } else {
        UartController::disabled(&plan.chip, apb_clk_hz)
    };

    // 初始化目标控制器（SSI 或 SFC）
    let mut backend = match plan.controller {
        FlashController::Ssi => {
            on_progress(ProgressEvent {
                stage: ProgressStage::InitSsi,
                sector_index: 0,
                total_sectors,
                file_offset: initial_file_offset,
                flash_addr: initial_flash_addr,
                verified_bytes: 0,
                total_bytes,
                message: format!(
                    "初始化 SSI ({:#010x}) 并探测 TX/RX FIFO 深度 ...",
                    plan.chip.ssi_base
                ),
            });
            match SsiController::init(&mut target, &plan.chip, apb_clk_hz) {
                Ok(s) => FlashBackend::Ssi(s),
                Err(e) => {
                    report_error_on_uart(&uart, &mut target, &e);
                    return Err(e);
                }
            }
        }
        FlashController::Sfc => {
            on_progress(ProgressEvent {
                stage: ProgressStage::InitSsi,
                sector_index: 0,
                total_sectors,
                file_offset: initial_file_offset,
                flash_addr: initial_flash_addr,
                verified_bytes: 0,
                total_bytes,
                message: format!(
                    "初始化 SFC (reg={:#010x}, mem={:#010x}) ...",
                    plan.chip.sfc_reg_base.unwrap_or(0),
                    plan.chip.sfc_mem_base.unwrap_or(0)
                ),
            });
            match SfcController::init(&mut target, &plan.chip) {
                Ok(s) => FlashBackend::Sfc(s),
                Err(e) => {
                    report_error_on_uart(&uart, &mut target, &e);
                    return Err(e);
                }
            }
        }
    };

    // 探测 Flash JEDEC ID 并前置校验烧录/加锁范围
    on_progress(ProgressEvent {
        stage: ProgressStage::ProbeFlash,
        sector_index: 0,
        total_sectors,
        file_offset: initial_file_offset,
        flash_addr: initial_flash_addr,
        verified_bytes: 0,
        total_bytes,
        message: match &backend {
            FlashBackend::Ssi(ssi) => format!(
                "SSI 就绪 (FIFO TX={} / RX={})，探测 SPI NOR Flash ...",
                ssi.tx_depth(),
                ssi.rx_depth()
            ),
            FlashBackend::Sfc(sfc) => format!(
                "SFC 就绪 (reg={:#010x}, mem={:#010x})，探测 SFC Flash ...",
                sfc.reg_base(),
                sfc.mem_base()
            ),
        },
    });
    let (model, sfdp_info, resolved_dump_size) = match backend.probe(&mut target).and_then(|(m, sfdp)| {
        if let Some(w) = &plan.write {
            nor::validate_range(&m, w.flash_addr, w.size, w.last_sector_end)?;
        }
        let mut dump_size = 0u64;
        if let Some(d) = &plan.dump {
            let mut effective_cap = m.capacity_bytes.min(nor::MAX_3BYTE_END_ADDR);
            if plan.controller == FlashController::Sfc
                && let Some(mem_base) = plan.chip.sfc_mem_base
            {
                effective_cap = effective_cap.min((1u64 << 32) - mem_base as u64);
            }
            if d.flash_addr >= effective_cap {
                return Err(DownloadError::Hardware {
                    stage: "range",
                    addr: u32::try_from(d.flash_addr).ok(),
                    message: format!(
                        "读取起始地址 {:#x} 超出型号 {} 有效容量上限 {effective_cap:#x}",
                        d.flash_addr, m.name
                    ),
                });
            }
            dump_size = match d.requested_size {
                Some(s) if s > 0 => s,
                _ => effective_cap - d.flash_addr,
            };
            let end = d
                .flash_addr
                .checked_add(dump_size)
                .ok_or_else(|| DownloadError::InvalidArg("flash-addr + size 溢出".into()))?;
            nor::validate_range(&m, d.flash_addr, dump_size, end)?;
        }
        if let Some(lock) = plan.lock {
            let _ = protect::plan_lock(&m, lock.offset, lock.size)?;
        }
        Ok((m, sfdp, dump_size))
    }) {
        Ok(res) => res,
        Err(e) => {
            let _ = backend.wait_idle_and_shutdown(&mut target);
            report_error_on_uart(&uart, &mut target, &e);
            return Err(e);
        }
    };

    if plan.dump.is_some() {
        total_bytes = resolved_dump_size;
        total_sectors = resolved_dump_size.div_ceil(SECTOR_SIZE) as usize;
    }

    let (tx_fifo_depth, rx_fifo_depth) = backend.fifo_depths();
    let probe_log_res = match plan.controller {
        FlashController::Ssi => uart.log_probe(
            &mut target,
            model.jedec_id,
            tx_fifo_depth,
            rx_fifo_depth,
            initial_flash_addr,
            total_bytes,
            total_sectors,
        ),
        FlashController::Sfc => uart.log_probe_sfc(
            &mut target,
            model.jedec_id,
            initial_flash_addr,
            total_bytes,
            total_sectors,
        ),
    };
    if let Err(e) = probe_log_res {
        let _ = backend.wait_idle_and_shutdown(&mut target);
        return Err(e);
    }

    let mut verified_bytes = 0u64;
    let mut unlock_report: Option<UnlockReport> = None;
    let mut lock_report: Option<LockReport> = None;
    let mut relock_report: Option<RelockReport> = None;
    let mut write_speed_kbs: Option<f64> = None;
    let mut saved_lock: Option<SavedLockState> = None;
    let mut unlocked_for_relock = false;
    let dump_out_path = plan.dump.as_ref().map(|d| d.out_path.clone());
    let allow_write_qe = plan.dump.is_none() && writes_enabled();
    let bus_width = plan.bus_width;
    let sfdp_tag = match &sfdp_info {
        Some(s) => format!("SFDP v{}.{}", s.major_rev, s.minor_rev),
        None => String::from("ID表"),
    };

    // SSI 模式下自动探测是否可在 eSRAM 部署高速 RAM Flashloader（仅写允许时启用；明确不支持时回退纯 MMIO）
    let (ram_loader, accel_tag): (Option<RamFlashLoader>, String) =
        if plan.controller == FlashController::Ssi
            && writes_enabled()
            && (plan.write.is_some() || plan.dump.is_some())
        {
            match RamFlashLoader::try_init_classified(&mut target, &plan.chip, cancel)? {
                crate::ram_loader::LoaderInitOutcome::Ready(loader) => {
                    (Some(loader), String::from(", RAM加速=开启"))
                }
                crate::ram_loader::LoaderInitOutcome::FallbackMmio(reason) => {
                    (None, format!(", RAM加速=未启用({reason})"))
                }
            }
        } else {
            (None, String::new())
        };

    // 顺序执行：
    // - 只读模式（--dump-flash）：分块流式读取 Flash 并写入同目录临时文件，全部校验完整后原子发布；
    // - 烧录/写保护模式：1) 若 --relock 先记住当前锁快照 -> 2) 无条件 unlock（--unlock 或 --relock）
    //   -> 3) 逐扇区烧录校验（若有 --bin）-> 4) --lock-size 加新锁 或 --relock 恢复原锁
    let loop_result: Result<(), DownloadError> = (|| {
        if let Some(dump) = plan.dump.as_ref() {
            backend.negotiate_bus(&mut target, &model, bus_width, false, None)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::ProbeFlash,
                sector_index: 0,
                total_sectors,
                file_offset: 0,
                flash_addr: dump.flash_addr,
                verified_bytes: 0,
                total_bytes: resolved_dump_size,
                message: format!(
                    "探测到 {} ({:#08x}, {} MiB, {sfdp_tag}, tCLQV<={}ns), 总线({})={}{accel_tag}",
                    model.name,
                    model.jedec_id,
                    model.capacity_bytes / (1024 * 1024),
                    model.tclqv_max_ns,
                    bus_width,
                    backend.read_mode_desc()
                ),
            });
            if let Some(parent) = dump.out_path.parent()
                && !parent.as_os_str().is_empty()
                && !parent.exists()
            {
                fs::create_dir_all(parent).map_err(|e| DownloadError::Hardware {
                    stage: "dump-file",
                    addr: None,
                    message: format!("创建输出目录 \"{}\" 失败: {e}", parent.display()),
                })?;
            }
            let partial_path = make_dump_partial_path(&dump.out_path);
            let file = File::create(&partial_path).map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("创建临时导出文件 \"{}\" 失败: {e}", partial_path.display()),
            })?;
            let mut writer = BufWriter::new(file);
            let start_addr = dump.flash_addr as u32;
            let total_len = resolved_dump_size as usize;

            let dump_chunk_size: u64 = if let Some(loader) = &ram_loader {
                loader.buf_size() as u64
            } else if plan.controller == FlashController::Sfc {
                64 * 1024
            } else {
                SECTOR_SIZE
            };
            let total_chunks = resolved_dump_size.div_ceil(dump_chunk_size) as usize;

            uart.log_read_start(&mut target, "dump", start_addr, total_len)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::DumpFlash,
                sector_index: 0,
                total_sectors: total_chunks,
                file_offset: 0,
                flash_addr: dump.flash_addr,
                verified_bytes: 0,
                total_bytes: resolved_dump_size,
                message: format!(
                    "开始导出 Flash ({}, {:#08x}): [{:#010x}..{:#010x}) ({}B, {} 块) -> {}",
                    model.name,
                    model.jedec_id,
                    dump.flash_addr,
                    dump.flash_addr + resolved_dump_size,
                    resolved_dump_size,
                    total_chunks,
                    dump.out_path.display()
                ),
            });

            let dump_started_at = Instant::now();
            let total_kb = resolved_dump_size as f64 / 1024.0;
            let mut done = 0u64;
            let mut chunk_idx = 0usize;
            while done < resolved_dump_size {
                if cancel.load(Ordering::Relaxed) {
                    let _ = writer.flush();
                    return Err(DownloadError::Cancelled {
                        verified_bytes: done,
                        total_bytes: resolved_dump_size,
                    });
                }
                chunk_idx += 1;
                let cur_addr = (dump.flash_addr + done) as u32;
                let chunk_len = (resolved_dump_size - done).min(dump_chunk_size) as usize;
                let data = match backend.read_data_accel(
                    &mut target,
                    ram_loader.as_ref(),
                    cur_addr,
                    chunk_len,
                    cancel,
                ) {
                    Ok(d) => d,
                    Err(e) => {
                        let _ = writer.flush();
                        return Err(match e {
                            DownloadError::Cancelled { .. } => DownloadError::Cancelled {
                                verified_bytes: done,
                                total_bytes: resolved_dump_size,
                            },
                            DownloadError::Hardware {
                                stage,
                                addr,
                                message,
                            } => DownloadError::Hardware {
                                stage,
                                addr,
                                message: format!(
                                    "{message}（未完整导出，已保留部分文件 \"{}\"，已完成 {done}/{resolved_dump_size}B）",
                                    partial_path.display()
                                ),
                            },
                            other => other,
                        });
                    }
                };
                writer.write_all(&data).map_err(|e| DownloadError::Hardware {
                    stage: "dump-file",
                    addr: Some(cur_addr),
                    message: format!(
                        "写入临时导出文件 \"{}\" 失败（已完成 {done}/{resolved_dump_size}B）: {e}",
                        partial_path.display()
                    ),
                })?;
                done += chunk_len as u64;
                verified_bytes = done;

                let elapsed_secs = dump_started_at.elapsed().as_secs_f64().max(1e-6);
                let done_kb = done as f64 / 1024.0;
                let speed_kbs = done_kb / elapsed_secs;
                let pct = (done as f64 * 100.0) / (resolved_dump_size as f64);

                on_progress(ProgressEvent {
                    stage: ProgressStage::DumpFlash,
                    sector_index: chunk_idx,
                    total_sectors: total_chunks,
                    file_offset: done,
                    flash_addr: cur_addr as u64,
                    verified_bytes: done,
                    total_bytes: resolved_dump_size,
                    message: format!(
                        "已导出块 {chunk_idx}/{total_chunks} ({cur_addr:#010x}, +{chunk_len}B, 累计 {done_kb:.2}/{total_kb:.2} KB, {pct:.1}%, 速率 {speed_kbs:.1} KB/s [用时 {elapsed_secs:.2}s])"
                    ),
                });
            }

            if done != resolved_dump_size {
                let _ = writer.flush();
                return Err(DownloadError::Hardware {
                    stage: "dump-file",
                    addr: None,
                    message: format!(
                        "导出字节数校验不符: 期望 {resolved_dump_size}B，实际 {done}B（保留部分文件 \"{}\"）",
                        partial_path.display()
                    ),
                });
            }

            writer.flush().map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("刷新临时导出文件 \"{}\" 失败: {e}", partial_path.display()),
            })?;
            let inner_file = writer.into_inner().map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("完成临时导出文件缓冲失败: {}", e.error()),
            })?;
            inner_file.sync_all().map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("同步临时导出文件 \"{}\" 落盘失败: {e}", partial_path.display()),
            })?;
            drop(inner_file);
            fs::rename(&partial_path, &dump.out_path).map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!(
                    "原子发布导出文件 \"{}\" -> \"{}\" 失败: {e}",
                    partial_path.display(),
                    dump.out_path.display()
                ),
            })?;
            uart.log_read_done(&mut target, "dump", start_addr, total_len, Some("pass"))?;
            return Ok(());
        }

        if plan.relock {
            let saved = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                protect::snapshot_lock_state(&mut io, &model)?
            };
            uart.log_relock_save(&mut target, saved.sr1, saved.sr2)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::UnlockFlash,
                sector_index: 0,
                total_sectors,
                file_offset: initial_file_offset,
                flash_addr: initial_flash_addr,
                verified_bytes,
                total_bytes,
                message: format!(
                    "已记住当前写保护配置: SR1={:#04x}{}（{}），准备解锁烧录 ...",
                    saved.sr1,
                    saved
                        .sr2
                        .map(|s2| format!(", SR2/CR={s2:#04x}"))
                        .unwrap_or_default(),
                    if saved.has_protection() {
                        "已开启保护"
                    } else {
                        "当前无保护"
                    }
                ),
            });
            saved_lock = Some(saved);
        }

        if plan.unlock || plan.relock {
            on_progress(ProgressEvent {
                stage: ProgressStage::UnlockFlash,
                sector_index: 0,
                total_sectors,
                file_offset: initial_file_offset,
                flash_addr: initial_flash_addr,
                verified_bytes,
                total_bytes,
                message: format!(
                    "无条件移除写保护 ({} {:#08x}) ...",
                    model.name, model.jedec_id
                ),
            });
            let pre_sr1 = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                io.read_sr1()?
            };
            let pre_sr2 = match model.protect_scheme {
                protect::ProtectScheme::WinbondSecTbBp3Cmp
                | protect::ProtectScheme::GigaDeviceBp4To0Cmp => {
                    let mut io = BackendStatusIo {
                        target: &mut target,
                        backend: &mut backend,
                    };
                    Some(io.read_sr2()?)
                }
                protect::ProtectScheme::MacronixBp3Tb => {
                    let mut io = BackendStatusIo {
                        target: &mut target,
                        backend: &mut backend,
                    };
                    Some(io.read_cr()?)
                }
                protect::ProtectScheme::MicronBp3Tb => None,
            };
            uart.log_unlock_start(&mut target, pre_sr1, pre_sr2)?;

            let rep = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                protect::unlock_flash(&mut io, &model)?
            };
            if plan.relock {
                unlocked_for_relock = true;
            }
            uart.log_unlock_done(&mut target, rep.after_sr1, rep.after_sr2)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::UnlockFlash,
                sector_index: 0,
                total_sectors,
                file_offset: initial_file_offset,
                flash_addr: initial_flash_addr,
                verified_bytes,
                total_bytes,
                message: format!(
                    "写保护已无条件移除: SR1 {:#04x}->{:#04x}{}",
                    rep.before_sr1,
                    rep.after_sr1,
                    match (rep.before_sr2, rep.after_sr2) {
                        (Some(b), Some(a)) => format!(", SR2/CR {b:#04x}->{a:#04x}"),
                        _ => String::new(),
                    }
                ),
            });
            unlock_report = Some(rep);
        }

        if let Some(write) = plan.write.as_mut() {
            // 协商 4 线 -> 2 线 -> 1 线总线宽度与 RX_SAMPLE_DLY 最佳窗口中值（在 unlock 之后执行，确保 QE 可写）
            backend.negotiate_bus(&mut target, &model, bus_width, allow_write_qe, None)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::ProbeFlash,
                sector_index: 0,
                total_sectors,
                file_offset: write.bin_offset,
                flash_addr: write.flash_addr,
                verified_bytes: 0,
                total_bytes,
                message: format!(
                    "探测到 {} ({:#08x}, {} MiB, {sfdp_tag}, tCLQV<={}ns), 总线({})={}{accel_tag}",
                    model.name,
                    model.jedec_id,
                    model.capacity_bytes / (1024 * 1024),
                    model.tclqv_max_ns,
                    bus_width,
                    backend.read_mode_desc()
                ),
            });

            let erase_start = write.sectors[0].sector_base;
            let erase_end = write.last_sector_end as u32;
            let erase_len = (erase_end - erase_start) as usize;
            let last_sector_base = erase_end - SECTOR_SIZE as u32;

            // 1. 仅当首/尾扇区非整扇区覆盖时预读原扇区内容以保留相邻字节；整对齐时零预读
            let first_needs_preread = !write.sectors[0].is_full_sector();
            let last_needs_preread =
                last_sector_base != erase_start && !write.sectors.last().unwrap().is_full_sector();

            let first_orig = if first_needs_preread {
                on_progress(ProgressEvent {
                    stage: ProgressStage::PreReadSector,
                    sector_index: 1,
                    total_sectors,
                    file_offset: write.bin_offset,
                    flash_addr: erase_start as u64,
                    verified_bytes: 0,
                    total_bytes,
                    message: format!("预读首部未对齐扇区 {erase_start:#010x} (4096B) ..."),
                });
                uart.log_read_start(&mut target, "pre-read", erase_start, SECTOR_SIZE as usize)?;
                let data = backend.read_data_accel(
                    &mut target,
                    ram_loader.as_ref(),
                    erase_start,
                    SECTOR_SIZE as usize,
                    cancel,
                )?;
                uart.log_read_done(
                    &mut target,
                    "pre-read",
                    erase_start,
                    SECTOR_SIZE as usize,
                    None,
                )?;
                Some(data)
            } else {
                None
            };

            let last_orig = if last_needs_preread {
                on_progress(ProgressEvent {
                    stage: ProgressStage::PreReadSector,
                    sector_index: total_sectors,
                    total_sectors,
                    file_offset: write.bin_offset + write.size,
                    flash_addr: last_sector_base as u64,
                    verified_bytes: 0,
                    total_bytes,
                    message: format!("预读尾部未对齐扇区 {last_sector_base:#010x} (4096B) ..."),
                });
                uart.log_read_start(
                    &mut target,
                    "pre-read",
                    last_sector_base,
                    SECTOR_SIZE as usize,
                )?;
                let data = backend.read_data_accel(
                    &mut target,
                    ram_loader.as_ref(),
                    last_sector_base,
                    SECTOR_SIZE as usize,
                    cancel,
                )?;
                uart.log_read_done(
                    &mut target,
                    "pre-read",
                    last_sector_base,
                    SECTOR_SIZE as usize,
                    None,
                )?;
                Some(data)
            } else {
                None
            };

            // 2. 贪心块擦除整个覆盖区间（按型号/SFDP 能力优先 64 KiB -> 32 KiB -> 4 KiB），擦后不做回读检查；
            //    USB + RAM 加速模式下，趁每个块发出擦除指令后 Flash 芯片物理擦除的空闲窗口，
            //    分片将第 1 批镜像预装载到目标 eSRAM 缓冲区（不触碰 Flash/SSI），隐藏首块 SWD 传输耗时。
            let write_batch_size = if let Some(loader) = &ram_loader {
                loader.buf_size()
            } else if plan.controller == FlashController::Sfc {
                64 * 1024
            } else {
                WRITE_BATCH_SIZE
            };
            let preload_buf_addr = if matches!(backend, FlashBackend::Ssi(_))
                && target.is_usb()
                && ram_loader.is_some()
            {
                ram_loader.as_ref().map(|l| l.buf_addrs().0)
            } else {
                None
            };
            let mut preloaded_first_data: Option<Vec<u8>> = if preload_buf_addr.is_some()
                && erase_len > 0
            {
                let first_len = erase_len.min(write_batch_size);
                let data = compose_write_region(
                    write,
                    erase_start,
                    last_sector_base,
                    first_orig.as_deref(),
                    last_orig.as_deref(),
                    erase_start,
                    first_len,
                )?;
                if data.iter().all(|&b| b == 0xFF) {
                    None
                } else {
                    Some(data)
                }
            } else {
                None
            };
            let mut preload_off = 0usize;

            let erase_started_at = Instant::now();
            let erase_chunks = nor::plan_erase_chunks_for_model(&model, erase_start, erase_end)?;
            let total_erase_blocks = erase_chunks.len();
            uart.log_erase_region_start(&mut target, erase_start, erase_len, total_erase_blocks)?;
            for (idx, chunk) in erase_chunks.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Cancelled {
                        verified_bytes,
                        total_bytes,
                    });
                }
                on_progress(ProgressEvent {
                    stage: ProgressStage::EraseSector,
                    sector_index: idx + 1,
                    total_sectors: total_erase_blocks,
                    file_offset: write.bin_offset,
                    flash_addr: chunk.addr as u64,
                    verified_bytes: 0,
                    total_bytes,
                    message: format!(
                        "块擦除 {}/{total_erase_blocks}: {:#010x} ({} KiB, cmd={:#04x}) ...",
                        idx + 1,
                        chunk.addr,
                        chunk.size / 1024,
                        chunk.cmd
                    ),
                });
                if let (
                    FlashBackend::Ssi(ssi),
                    Some(buf_addr),
                    Some(first_data),
                ) = (&mut backend, preload_buf_addr, preloaded_first_data.as_deref())
                    && preload_off < first_data.len()
                {
                    let slice_budget = if chunk.size >= nor::BLOCK_SIZE_64K {
                        16 * 1024
                    } else if chunk.size >= nor::BLOCK_SIZE_32K {
                        12 * 1024
                    } else {
                        4 * 1024
                    };
                    let slice_len = (first_data.len() - preload_off).min(slice_budget);
                    let dst_addr = buf_addr.wrapping_add(preload_off as u32);
                    let slice = &first_data[preload_off..preload_off + slice_len];
                    nor::erase_block_with_idle_work(&mut target, ssi, &model, *chunk, |t| {
                        t.write_mem_classed(
                            dst_addr,
                            slice,
                            croft_cortex_m3_debug::AccessClass::Ram,
                        )
                        .map_err(|e| DownloadError::Hardware {
                            stage: "ram-preload",
                            addr: Some(dst_addr),
                            message: format!("擦除间隙预装载 eSRAM ({slice_len}B) 失败: {e:#}"),
                        })
                    })?;
                    preload_off += slice_len;
                } else {
                    backend.erase_block(&mut target, &model, *chunk)?;
                }
            }
            uart.log_erase_region_done(&mut target, erase_start, erase_len, total_erase_blocks)?;

            // 若第 1 批尚未在擦除间隙全部写完，补写剩余尾部字节
            let mut first_batch_already_in_ram = false;
            if let (Some(buf_addr), Some(first_data)) =
                (preload_buf_addr, preloaded_first_data.as_deref())
                && preload_off > 0
            {
                if preload_off < first_data.len() {
                    let dst_addr = buf_addr.wrapping_add(preload_off as u32);
                    let rem = &first_data[preload_off..];
                    target
                        .write_mem_classed(
                            dst_addr,
                            rem,
                            croft_cortex_m3_debug::AccessClass::Ram,
                        )
                        .map_err(|e| DownloadError::Hardware {
                            stage: "ram-preload",
                            addr: Some(dst_addr),
                            message: format!("补写首块 eSRAM ({}B) 失败: {e:#}", rem.len()),
                        })?;
                }
                first_batch_already_in_ram = true;
            }

            // 3. 大块流式连续烧录（启用 RAM 加速或 SFC 时每批 64 KiB，纯 MMIO 时每批 16 KiB；
            //    每写一笔实时打印从擦除开始到该笔写完的速率 xx.x KB/s，同时累加整段期望 CRC32）
            uart.log_write_region_start(&mut target, erase_start, erase_len)?;
            let total_write_batches = erase_len.div_ceil(write_batch_size);
            let mut written_payload_bytes = 0u64;
            let mut written_erase_bytes = 0u64;
            let mut expected_crc_acc = 0xFFFF_FFFFu32;
            let mut calibration_sample: Option<(u32, [u8; 16])> = None;

            let use_usb_ping_pong = matches!(backend, FlashBackend::Ssi(_))
                && target.is_usb()
                && ram_loader.is_some_and(|l| l.supports_double_buffer())
                && (total_write_batches > 1 || first_batch_already_in_ram);

            if use_usb_ping_pong {
                // USB RAM 乒乓双缓冲流水线：目标 CPU 烧写当前缓冲至 Flash 的同时，
                // 主机通过 AHB-AP 后台并发将下一批数据预写至另一块独立 eSRAM 缓冲。
                let loader = ram_loader.as_ref().unwrap();
                let (mut cur_buf, opt_buf2) = loader.buf_addrs();
                let mut other_buf = opt_buf2.unwrap();
                let FlashBackend::Ssi(ssi) = &mut backend else {
                    unreachable!();
                };

                struct PreparedBatch {
                    idx: usize,
                    addr: u32,
                    len: usize,
                    data: Vec<u8>,
                    all_ff: bool,
                }

                let write_bin_offset = write.bin_offset;
                let write_flash_addr = write.flash_addr;
                let write_size = write.size;

                let mut next_off = 0usize;
                let mut next_idx = 0usize;
                let mut prepare_next = |expected_crc_acc: &mut u32,
                                        calibration_sample: &mut Option<(u32, [u8; 16])>|
                 -> Result<Option<PreparedBatch>, DownloadError> {
                    if next_off >= erase_len {
                        return Ok(None);
                    }
                    next_idx += 1;
                    let batch_addr = erase_start + next_off as u32;
                    let batch_len = (erase_len - next_off).min(write_batch_size);
                    let batch_data = if next_idx == 1
                        && let Some(pre) = preloaded_first_data.take()
                    {
                        pre
                    } else {
                        compose_write_region(
                            write,
                            erase_start,
                            last_sector_base,
                            first_orig.as_deref(),
                            last_orig.as_deref(),
                            batch_addr,
                            batch_len,
                        )?
                    };
                    *expected_crc_acc = ieee_crc32_update(*expected_crc_acc, &batch_data);
                    if calibration_sample.is_none() {
                        *calibration_sample = find_non_trivial_sample(batch_addr, &batch_data);
                    }
                    let all_ff = batch_data.iter().all(|&b| b == 0xFF);
                    next_off += batch_len;
                    Ok(Some(PreparedBatch {
                        idx: next_idx,
                        addr: batch_addr,
                        len: batch_len,
                        data: batch_data,
                        all_ff,
                    }))
                };

                let mut report_batch = |batch_idx: usize, batch_addr: u32, batch_len: usize| {
                    written_erase_bytes += batch_len as u64;
                    let batch_end = batch_addr as u64 + batch_len as u64;
                    let bin_end = write_flash_addr + write_size;
                    let ov_start = (batch_addr as u64).max(write_flash_addr);
                    let ov_end = batch_end.min(bin_end);
                    if ov_end > ov_start {
                        written_payload_bytes += ov_end - ov_start;
                    }
                    let elapsed_since_erase = erase_started_at.elapsed().as_secs_f64().max(1e-6);
                    let speed_kbs = (written_erase_bytes as f64 / 1024.0) / elapsed_since_erase;
                    write_speed_kbs = Some(speed_kbs);
                    on_progress(ProgressEvent {
                        stage: ProgressStage::WriteSector,
                        sector_index: batch_idx,
                        total_sectors: total_write_batches,
                        file_offset: write_bin_offset + written_payload_bytes,
                        flash_addr: batch_addr as u64,
                        verified_bytes: written_payload_bytes,
                        total_bytes,
                        message: format!(
                            "写入批次 {batch_idx}/{total_write_batches} 完成: {batch_addr:#010x} (+{batch_len}B, 累计 {written_erase_bytes}/{erase_len}B, 速率 {speed_kbs:.1} KB/s [自擦除起 {elapsed_since_erase:.2}s])"
                        ),
                    });
                };

                // 寻找首个非全 0xFF 批次并确认已装载到 cur_buf（若擦除间隙已完成预装载则零额外写）
                let mut cur_opt: Option<PreparedBatch> = None;
                while let Some(b) = prepare_next(&mut expected_crc_acc, &mut calibration_sample)? {
                    if b.all_ff {
                        report_batch(b.idx, b.addr, b.len);
                    } else {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(DownloadError::Cancelled {
                                verified_bytes,
                                total_bytes,
                            });
                        }
                        if !(b.idx == 1 && first_batch_already_in_ram) {
                            loader.write_buf(&mut target, cur_buf, &b.data)?;
                        }
                        cur_opt = Some(b);
                        break;
                    }
                }

                while let Some(cur) = cur_opt {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(DownloadError::Cancelled {
                            verified_bytes,
                            total_bytes,
                        });
                    }
                    // 提前收集紧邻全 0xFF 批次以及下一个需要写入的非空批次
                    let mut skipped_after: Vec<(usize, u32, usize)> = Vec::new();
                    let mut next_opt: Option<PreparedBatch> = None;
                    while let Some(b) =
                        prepare_next(&mut expected_crc_acc, &mut calibration_sample)?
                    {
                        if b.all_ff {
                            skipped_after.push((b.idx, b.addr, b.len));
                        } else {
                            next_opt = Some(b);
                            break;
                        }
                    }

                    // 启动目标 CPU 烧写 cur_buf，同时并发将 next 写入 other_buf
                    let prog_res = loader.program_buf_with_overlap(
                        &mut target,
                        ssi,
                        cur_buf,
                        cur.addr,
                        cur.len,
                        next_opt.as_ref().map(|n| (other_buf, n.data.as_slice())),
                        cancel,
                    );
                    ssi.invalidate_cached_baudr();
                    prog_res?;

                    report_batch(cur.idx, cur.addr, cur.len);
                    for (s_idx, s_addr, s_len) in skipped_after {
                        report_batch(s_idx, s_addr, s_len);
                    }

                    if next_opt.is_some() {
                        std::mem::swap(&mut cur_buf, &mut other_buf);
                    }
                    cur_opt = next_opt;
                }
            } else {
                let mut off = 0usize;
                let mut batch_idx = 0usize;
                while off < erase_len {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(DownloadError::Cancelled {
                            verified_bytes,
                            total_bytes,
                        });
                    }
                    batch_idx += 1;
                    let batch_addr = erase_start + off as u32;
                    let batch_len = (erase_len - off).min(write_batch_size);
                    let batch_data = compose_write_region(
                        write,
                        erase_start,
                        last_sector_base,
                        first_orig.as_deref(),
                        last_orig.as_deref(),
                        batch_addr,
                        batch_len,
                    )?;
                    expected_crc_acc = ieee_crc32_update(expected_crc_acc, &batch_data);

                    if calibration_sample.is_none() {
                        calibration_sample = find_non_trivial_sample(batch_addr, &batch_data);
                    }

                    backend.program_region_accel(
                        &mut target,
                        ram_loader.as_ref(),
                        &model,
                        batch_addr,
                        &batch_data,
                        cancel,
                    )?;

                    written_erase_bytes += batch_len as u64;
                    let batch_end = batch_addr as u64 + batch_len as u64;
                    let bin_end = write.flash_addr + write.size;
                    let ov_start = (batch_addr as u64).max(write.flash_addr);
                    let ov_end = batch_end.min(bin_end);
                    if ov_end > ov_start {
                        written_payload_bytes += ov_end - ov_start;
                    }

                    let elapsed_since_erase = erase_started_at.elapsed().as_secs_f64().max(1e-6);
                    let speed_kbs = (written_erase_bytes as f64 / 1024.0) / elapsed_since_erase;
                    write_speed_kbs = Some(speed_kbs);

                    on_progress(ProgressEvent {
                        stage: ProgressStage::WriteSector,
                        sector_index: batch_idx,
                        total_sectors: total_write_batches,
                        file_offset: write.bin_offset + written_payload_bytes,
                        flash_addr: batch_addr as u64,
                        verified_bytes: written_payload_bytes,
                        total_bytes,
                        message: format!(
                            "写入批次 {batch_idx}/{total_write_batches} 完成: {batch_addr:#010x} (+{batch_len}B, 累计 {written_erase_bytes}/{erase_len}B, 速率 {speed_kbs:.1} KB/s [自擦除起 {elapsed_since_erase:.2}s])"
                        ),
                    });
                    off += batch_len;
                }
            }
            uart.log_write_region_done(&mut target, erase_start, erase_len)?;

            // 若启动时 Flash 为全 FF 空片尚未完成总线与延迟校准，现在用刚写入的非平凡样本补校准
            if !backend.is_timing_calibrated()
                && let Some(sample) = calibration_sample
            {
                backend.negotiate_bus(&mut target, &model, bus_width, allow_write_qe, Some(sample))?;
            }

            // 4. 全部烧录完成后，一次性统一读回校验：
            //    - RAM 加速模式：目标 CPU 本地全速读回并计算整段 IEEE 802.3 CRC32，仅当 CRC 不符时再逐块定位差异字节；
            //    - SFC / 纯 MMIO 模式：分块连续读回逐字节比对。
            uart.log_read_start(&mut target, "verify", erase_start, erase_len)?;
            let expected_crc = !expected_crc_acc;
            let mut crc_verified = false;
            if let Some(actual_crc) = backend.verify_crc32_accel(
                &mut target,
                ram_loader.as_ref(),
                erase_start,
                erase_len,
                cancel,
            )? {
                if actual_crc == expected_crc {
                    verified_bytes = write.size;
                    crc_verified = true;
                    on_progress(ProgressEvent {
                        stage: ProgressStage::VerifySector,
                        sector_index: 1,
                        total_sectors: 1,
                        file_offset: write.bin_offset + verified_bytes,
                        flash_addr: erase_start as u64,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "统一读回校验通过: {erase_start:#010x} ({erase_len}B, {}, CRC32={actual_crc:#010x})",
                            backend.read_mode_desc()
                        ),
                    });
                }
            }

            if !crc_verified {
                let total_verify_batches = erase_len.div_ceil(VERIFY_BATCH_SIZE);
                let mut v_off = 0usize;
                let mut v_batch = 0usize;
                while v_off < erase_len {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(DownloadError::Cancelled {
                            verified_bytes,
                            total_bytes,
                        });
                    }
                    v_batch += 1;
                    let batch_addr = erase_start + v_off as u32;
                    let batch_len = (erase_len - v_off).min(VERIFY_BATCH_SIZE);
                    on_progress(ProgressEvent {
                        stage: ProgressStage::VerifySector,
                        sector_index: v_batch,
                        total_sectors: total_verify_batches,
                        file_offset: write.bin_offset + verified_bytes,
                        flash_addr: batch_addr as u64,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "统一读回校验 {v_batch}/{total_verify_batches}: {batch_addr:#010x} ({batch_len}B, {}) ...",
                            backend.read_mode_desc()
                        ),
                    });
                    let expected = compose_write_region(
                        write,
                        erase_start,
                        last_sector_base,
                        first_orig.as_deref(),
                        last_orig.as_deref(),
                        batch_addr,
                        batch_len,
                    )?;
                    let readback = backend.read_data_accel(
                        &mut target,
                        ram_loader.as_ref(),
                        batch_addr,
                        batch_len,
                        cancel,
                    )?;
                    if let Some((diff_off, exp, got)) = first_diff(&expected, &readback) {
                        let fail_addr = batch_addr + diff_off as u32;
                        let _ = uart.log_read_done(
                            &mut target,
                            "verify",
                            erase_start,
                            erase_len,
                            Some(&format!(
                                "fail@{fail_addr:#010x} exp={exp:#04x} got={got:#04x}"
                            )),
                        );
                        return Err(DownloadError::VerifyMismatch {
                            stage: "verify-flash",
                            addr: fail_addr,
                            expected: exp,
                            actual: got,
                        });
                    }

                    let batch_end = batch_addr as u64 + batch_len as u64;
                    let bin_end = write.flash_addr + write.size;
                    let ov_start = (batch_addr as u64).max(write.flash_addr);
                    let ov_end = batch_end.min(bin_end);
                    if ov_end > ov_start {
                        verified_bytes += ov_end - ov_start;
                    }
                    v_off += batch_len;
                }
            }
            uart.log_read_done(&mut target, "verify", erase_start, erase_len, Some("pass"))?;
        } else {
            // 仅写保护操作（--unlock / --lock-size）：仍汇报探测到的型号信息
            on_progress(ProgressEvent {
                stage: ProgressStage::ProbeFlash,
                sector_index: 0,
                total_sectors: 0,
                file_offset: 0,
                flash_addr: initial_flash_addr,
                verified_bytes: 0,
                total_bytes: 0,
                message: format!(
                    "探测到 {} ({:#08x}, {} MiB, {sfdp_tag})",
                    model.name,
                    model.jedec_id,
                    model.capacity_bytes / (1024 * 1024)
                ),
            });
        }

        if let Some(lock) = plan.lock {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled {
                    verified_bytes,
                    total_bytes,
                });
            }
            let sel = protect::plan_lock(&model, lock.offset, lock.size)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::LockFlash,
                sector_index: total_sectors,
                total_sectors,
                file_offset: initial_file_offset + verified_bytes,
                flash_addr: sel.actual_start,
                verified_bytes,
                total_bytes,
                message: format!(
                    "设置写保护: 请求 [{:#010x}..{:#010x}) ({}B) -> 自动锁定 [{:#010x}..{:#010x}) ({}B, {}) ...",
                    lock.offset,
                    lock.offset + lock.size,
                    lock.size,
                    sel.actual_start,
                    sel.actual_end,
                    sel.actual_size(),
                    sel.desc
                ),
            });
            uart.log_lock_start(
                &mut target,
                lock.offset,
                lock.size,
                sel.actual_start,
                sel.actual_size(),
            )?;
            let rep = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                protect::lock_flash(&mut io, &model, lock.offset, lock.size)?
            };
            uart.log_lock_done(
                &mut target,
                rep.selection.actual_start,
                rep.selection.actual_size(),
                rep.after_sr1,
                rep.after_sr2,
            )?;
            on_progress(ProgressEvent {
                stage: ProgressStage::LockFlash,
                sector_index: total_sectors,
                total_sectors,
                file_offset: initial_file_offset + verified_bytes,
                flash_addr: rep.selection.actual_start,
                verified_bytes,
                total_bytes,
                message: format!(
                    "写保护已生效: [{:#010x}..{:#010x}) ({}B, {}), SR1 {:#04x}->{:#04x}{}",
                    rep.selection.actual_start,
                    rep.selection.actual_end,
                    rep.selection.actual_size(),
                    rep.selection.desc,
                    rep.before_sr1,
                    rep.after_sr1,
                    match (rep.before_sr2, rep.after_sr2) {
                        (Some(b), Some(a)) => format!(", SR2/CR {b:#04x}->{a:#04x}"),
                        _ => String::new(),
                    }
                ),
            });
            lock_report = Some(rep);
        }

        if let Some(saved) = saved_lock.as_ref() {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled {
                    verified_bytes,
                    total_bytes,
                });
            }
            on_progress(ProgressEvent {
                stage: ProgressStage::LockFlash,
                sector_index: total_sectors,
                total_sectors,
                file_offset: initial_file_offset + verified_bytes,
                flash_addr: initial_flash_addr,
                verified_bytes,
                total_bytes,
                message: format!(
                    "按原写保护配置重新加锁: 目标 SR1={:#04x}{} ...",
                    saved.sr1,
                    saved
                        .sr2
                        .map(|s2| format!(", SR2/CR={s2:#04x}"))
                        .unwrap_or_default()
                ),
            });
            uart.log_relock_start(&mut target, saved.sr1, saved.sr2)?;
            let rep = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                protect::restore_lock_state(&mut io, &model, saved)?
            };
            uart.log_relock_done(&mut target, rep.after_sr1, rep.after_sr2)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::LockFlash,
                sector_index: total_sectors,
                total_sectors,
                file_offset: initial_file_offset + verified_bytes,
                flash_addr: initial_flash_addr,
                verified_bytes,
                total_bytes,
                message: format!(
                    "已恢复原写保护配置: SR1 {:#04x}->{:#04x}{}",
                    rep.before_restore_sr1,
                    rep.after_sr1,
                    match (rep.before_restore_sr2, rep.after_sr2) {
                        (Some(b), Some(a)) => format!(", SR2/CR {b:#04x}->{a:#04x}"),
                        _ => String::new(),
                    }
                ),
            });
            relock_report = Some(rep);
        }

        Ok(())
    })();

    // 异常/取消退出时的 --relock 写保护统一恢复：
    // 仅在链路健康且核已停机时尝试恢复原保护位；若链路已失联或恢复失败，记录 ProtectionUnknown 且绝不覆盖主错误。
    let mut relock_cleanup_warning: Option<String> = None;
    if loop_result.is_err()
        && unlocked_for_relock
        && relock_report.is_none()
        && let Some(saved) = saved_lock.as_ref()
        && saved.has_protection()
    {
        if target.link_health() == LinkHealth::Healthy && target.is_stopped().unwrap_or(false) {
            let restore_res = {
                let mut io = BackendStatusIo {
                    target: &mut target,
                    backend: &mut backend,
                };
                protect::restore_lock_state(&mut io, &model, saved)
            };
            match restore_res {
                Ok(rep) => {
                    on_progress(ProgressEvent {
                        stage: ProgressStage::LockFlash,
                        sector_index: total_sectors,
                        total_sectors,
                        file_offset: initial_file_offset + verified_bytes,
                        flash_addr: initial_flash_addr,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "异常收尾已恢复原写保护配置: SR1={:#04x}{}",
                            rep.after_sr1,
                            rep.after_sr2
                                .map(|s2| format!(", SR2/CR={s2:#04x}"))
                                .unwrap_or_default()
                        ),
                    });
                }
                Err(re) => {
                    relock_cleanup_warning = Some(format!(
                        "[ProtectionUnknown] 异常收尾恢复原写保护失败 (目标 SR1={:#04x}, SR2={:?}): {re}",
                        saved.sr1, saved.sr2
                    ));
                }
            }
        } else {
            relock_cleanup_warning = Some(format!(
                "[ProtectionUnknown] 链路状态 {:?} 或目标未确认停机，无法自动恢复原写保护 (原 SR1={:#04x}, SR2={:?})，请人工核验 Flash 保护位",
                target.link_health(),
                saved.sr1,
                saved.sr2
            ));
        }
    }

    // 收尾：无论成功、取消还是失败，只要连接未断，都确认空闲、释放控制器、刷空串口并核实停机
    if !target.is_lost() {
        let backend_close = backend.wait_idle_and_shutdown(&mut target);

        match &loop_result {
            Ok(()) => {
                backend_close?;
                uart.log_finish_ok(&mut target, initial_flash_addr, total_bytes, total_sectors)?;
                let stopped = target.is_stopped().map_err(|e| DownloadError::Hardware {
                    stage: "shutdown",
                    addr: None,
                    message: format!("结束前确认 CPU 停机状态失败: {e:#}"),
                })?;
                if !stopped {
                    return Err(DownloadError::Hardware {
                        stage: "shutdown",
                        addr: None,
                        message: "烧录收尾检测到目标 CPU 未处于停机状态".into(),
                    });
                }
            }
            Err(DownloadError::Cancelled {
                verified_bytes,
                total_bytes,
            }) => {
                let _ = uart.log_cancelled(&mut target, *verified_bytes, *total_bytes);
            }
            Err(e) => {
                report_error_on_uart(&uart, &mut target, e);
            }
        }
    }

    if let Err(err) = loop_result {
        if let Some(warn) = relock_cleanup_warning {
            eprintln!("警告: {warn}");
            return Err(match err {
                DownloadError::Hardware {
                    stage,
                    addr,
                    message,
                } => DownloadError::Hardware {
                    stage,
                    addr,
                    message: format!("{message}; {warn}"),
                },
                other => other,
            });
        }
        return Err(err);
    }

    let elapsed = started_at.elapsed();
    let bus_desc = backend.read_mode_desc();
    let action_summary = match &dump_out_path {
        Some(p) => format!("导出 {total_bytes}B ({total_sectors} 块) -> {}", p.display()),
        None => match write_speed_kbs {
            Some(spd) => format!("写入 {total_bytes}B ({total_sectors} 扇区, 擦写速率 {spd:.1} KB/s)"),
            None => format!("写入 {total_bytes}B ({total_sectors} 扇区)"),
        },
    };
    on_progress(ProgressEvent {
        stage: ProgressStage::Finished,
        sector_index: total_sectors,
        total_sectors,
        file_offset: initial_file_offset + total_bytes,
        flash_addr: initial_flash_addr + total_bytes,
        verified_bytes,
        total_bytes,
        message: format!(
            "完成 ({}): {} ({:#08x}), {action_summary}{}{}{}, 耗时 {:.2}s",
            plan.controller,
            model.name,
            model.jedec_id,
            if unlock_report.is_some() { ", 已解锁" } else { "" },
            lock_report
                .as_ref()
                .map(|r| format!(
                    ", 已锁定 [{:#x}..{:#x}) ({}B)",
                    r.selection.actual_start,
                    r.selection.actual_end,
                    r.selection.actual_size()
                ))
                .unwrap_or_default(),
            relock_report
                .as_ref()
                .map(|r| format!(
                    ", 已恢复原锁(SR1={:#04x}{})",
                    r.after_sr1,
                    r.after_sr2
                        .map(|s2| format!(",SR2={s2:#04x}"))
                        .unwrap_or_default()
                ))
                .unwrap_or_default(),
            elapsed.as_secs_f64()
        ),
    });

    Ok(TargetDownloadReport {
        chip_name: plan.chip.name.to_string(),
        controller: plan.controller,
        configured_target,
        peer,
        cpuid,
        apb_clk_hz,
        ssi_base: plan.chip.ssi_base,
        sfc_reg_base: plan.chip.sfc_reg_base,
        sfc_mem_base: plan.chip.sfc_mem_base,
        uart_base: plan.chip.uart_base,
        tx_fifo_depth,
        rx_fifo_depth,
        jedec_id: model.jedec_id,
        flash_model: model.name.to_string(),
        from_sfdp: model.from_sfdp,
        bus_desc,
        flash_capacity: model.capacity_bytes,
        flash_addr: initial_flash_addr,
        size: total_bytes,
        sectors_processed: total_sectors,
        dump_path: dump_out_path,
        write_speed_kbs,
        unlock_report,
        lock_report,
        relock_report,
        elapsed,
    })
}

/// 拼装 `[batch_addr, batch_addr + batch_len)` 区间期望写入 Flash 的完整字节序列：
/// - 首/尾非整对齐扇区保留原预读字节；
/// - 与 `[write.flash_addr, write.flash_addr + write.size)` 重叠部分精确从 BIN 文件读取覆盖。
fn compose_write_region(
    write: &mut WritePlan,
    erase_start: u32,
    last_sector_base: u32,
    first_orig: Option<&[u8]>,
    last_orig: Option<&[u8]>,
    batch_addr: u32,
    batch_len: usize,
) -> Result<Vec<u8>, DownloadError> {
    let mut buf = vec![0xFFu8; batch_len];
    let batch_start_u64 = batch_addr as u64;
    let batch_end_u64 = batch_start_u64 + batch_len as u64;

    if let Some(orig) = first_orig {
        let s0 = erase_start as u64;
        let e0 = s0 + SECTOR_SIZE;
        let ov_s = batch_start_u64.max(s0);
        let ov_e = batch_end_u64.min(e0);
        if ov_e > ov_s {
            let dst_off = (ov_s - batch_start_u64) as usize;
            let src_off = (ov_s - s0) as usize;
            let len = (ov_e - ov_s) as usize;
            buf[dst_off..dst_off + len].copy_from_slice(&orig[src_off..src_off + len]);
        }
    }
    if let Some(orig) = last_orig {
        let s1 = last_sector_base as u64;
        let e1 = s1 + SECTOR_SIZE;
        let ov_s = batch_start_u64.max(s1);
        let ov_e = batch_end_u64.min(e1);
        if ov_e > ov_s {
            let dst_off = (ov_s - batch_start_u64) as usize;
            let src_off = (ov_s - s1) as usize;
            let len = (ov_e - ov_s) as usize;
            buf[dst_off..dst_off + len].copy_from_slice(&orig[src_off..src_off + len]);
        }
    }

    let bin_flash_start = write.flash_addr;
    let bin_flash_end = write.flash_addr + write.size;
    let ov_s = batch_start_u64.max(bin_flash_start);
    let ov_e = batch_end_u64.min(bin_flash_end);
    if ov_e > ov_s {
        let file_pos = write.bin_offset + (ov_s - bin_flash_start);
        let len = (ov_e - ov_s) as usize;
        let dst_off = (ov_s - batch_start_u64) as usize;
        let patch = read_exact_at(&mut write.file, file_pos, len)?;
        buf[dst_off..dst_off + len].copy_from_slice(&patch);
    }

    Ok(buf)
}

/// 在刚写入的缓冲区中查找首个 4 字节对齐且具有字节变化的 16 字节样本，用于补做两线高速读校准。
fn find_non_trivial_sample(base_addr: u32, data: &[u8]) -> Option<(u32, [u8; 16])> {
    let mut off = 0usize;
    while off + 16 <= data.len() {
        let slice = &data[off..off + 16];
        if slice.iter().any(|&b| b != slice[0]) {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(slice);
            return Some((base_addr + off as u32, arr));
        }
        off += 16;
    }
    None
}

fn read_exact_at(file: &mut File, pos: u64, len: usize) -> Result<Vec<u8>, DownloadError> {
    file.seek(SeekFrom::Start(pos)).map_err(|e| {
        DownloadError::InvalidArg(format!("定位 BIN 文件偏移 {pos:#x} 失败: {e}"))
    })?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).map_err(|e| {
        DownloadError::InvalidArg(format!(
            "读取 BIN 文件 [{pos:#x}..{:#x}) 短读或失败（未擦除当前扇区）: {e}",
            pos + len as u64
        ))
    })?;
    Ok(buf)
}

fn first_diff(expected: &[u8], actual: &[u8]) -> Option<(usize, u8, u8)> {
    expected
        .iter()
        .zip(actual.iter())
        .enumerate()
        .find_map(|(i, (&e, &a))| (e != a).then_some((i, e, a)))
}

fn report_error_on_uart(uart: &UartController, target: &mut FlashTarget, err: &DownloadError) {
    if target.is_lost() {
        return;
    }
    let (stage, addr) = match err {
        DownloadError::Hardware { stage, addr, .. } => (*stage, *addr),
        DownloadError::VerifyMismatch { stage, addr, .. } => (*stage, Some(*addr)),
        DownloadError::InvalidArg(_) => ("arg", None),
        DownloadError::Connect { .. } => ("connect", None),
        DownloadError::WriteDisabled => ("policy", None),
        DownloadError::Cancelled { .. } => ("cancelled", None),
    };
    let _ = uart.log_error(target, stage, addr, &err.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    fn make_report(size: u64, dump_path: Option<PathBuf>, elapsed_ms: u64) -> DownloadReport {
        DownloadReport {
            chip_name: "n20".into(),
            controller: FlashController::Ssi,
            configured_server: "127.0.0.1:2331".into(),
            peer: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 2331),
            cpuid: 0x412F_C230,
            apb_clk_hz: 50_000_000,
            ssi_base: 0x3000_6000,
            sfc_reg_base: None,
            sfc_mem_base: None,
            uart_base: 0x3000_2000,
            tx_fifo_depth: 256,
            rx_fifo_depth: 256,
            jedec_id: 0xEF4018,
            flash_model: "Winbond W25Q128JV".into(),
            from_sfdp: false,
            bus_desc: "2-line".into(),
            flash_capacity: 16 * 1024 * 1024,
            flash_addr: 0,
            size,
            sectors_processed: (size / 4096) as usize,
            dump_path,
            write_speed_kbs: None,
            unlock_report: None,
            lock_report: None,
            relock_report: None,
            elapsed: Duration::from_millis(elapsed_ms),
        }
    }

    #[test]
    fn transfer_rate_summary_covers_write_dump_and_protect_only() {
        let w = make_report(64 * 1024, None, 2000);
        assert_eq!(
            w.transfer_rate_summary().as_deref(),
            Some("烧录速率: 总字节 64.00 KB，用时 2.00 秒，速率 32.00 KB/s")
        );

        let d = make_report(100 * 1024, Some(PathBuf::from("out.bin")), 4000);
        assert_eq!(
            d.transfer_rate_summary().as_deref(),
            Some("导出速率: 总字节 100.00 KB，用时 4.00 秒，速率 25.00 KB/s")
        );

        let p = make_report(0, None, 500);
        assert_eq!(p.transfer_rate_summary(), None);
    }
}
