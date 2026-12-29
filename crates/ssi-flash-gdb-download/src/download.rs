//! 逐扇区烧录主循环、eSRAM 暂存与核对、串口状态联动与收尾处理。

use std::{
    fs::{self, File},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use croft_cortex_m3_debug::{FlashTarget, writes_enabled};

use crate::{
    DownloadError,
    chip::{self, ChipConfig},
    nor::{self, FlashModel, SECTOR_SIZE},
    protect::{self, LockReport, RelockReport, SavedLockState, StatusRegIo, UnlockReport},
    request::{DownloadPlan, FlashController},
    sfc::SfcController,
    ssi::SsiController,
    uart::UartController,
};

/// 统一的 Flash 控制器后端（SSI 或 SFC），共享逐扇区 eSRAM 缓冲与串口状态流程。
enum FlashBackend {
    Ssi(SsiController),
    Sfc(SfcController),
}

impl FlashBackend {
    fn probe(&mut self, target: &mut FlashTarget) -> Result<FlashModel, DownloadError> {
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

    fn erase_sector_4k(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        sector_base: u32,
    ) -> Result<(), DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::erase_sector_4k(target, ssi, model, sector_base),
            Self::Sfc(sfc) => sfc.erase_sector_4k(target, model, sector_base),
        }
    }

    fn program_sector_4k(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        sector_base: u32,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        match self {
            Self::Ssi(ssi) => nor::program_sector_4k(target, ssi, model, sector_base, data),
            Self::Sfc(sfc) => sfc.program_sector_4k(target, model, sector_base, data),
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

/// 烧录成功报告。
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
    pub flash_capacity: u64,
    pub flash_addr: u64,
    pub size: u64,
    pub sectors_processed: usize,
    pub dump_path: Option<PathBuf>,
    pub unlock_report: Option<UnlockReport>,
    pub lock_report: Option<LockReport>,
    pub relock_report: Option<RelockReport>,
    pub elapsed: Duration,
}

/// 只读探测并读取指定 Flash 区间（用于测试前备份与独立回读校验，不擦不写 Flash）。
pub fn read_flash_region(
    chip: &ChipConfig,
    gdb_server: &str,
    flash_addr: u32,
    len: usize,
) -> Result<(FlashModel, Vec<u8>), DownloadError> {
    let mut target = FlashTarget::connect(gdb_server).map_err(|e| DownloadError::Connect {
        addr: gdb_server.to_string(),
        message: format!("{e:#}"),
    })?;
    let apb_clk_hz = chip::init_clocks(&mut target, chip)?;
    let uart = UartController::init(&mut target, chip, apb_clk_hz)?;
    uart.log_start(&mut target, chip.name, chip.ssi_base)?;
    let mut ssi = SsiController::init(&mut target, chip, apb_clk_hz)?;
    let model = nor::probe(&mut target, &mut ssi)?;
    let end = (flash_addr as u64)
        .checked_add(len as u64)
        .ok_or_else(|| DownloadError::InvalidArg("读取地址溢出".into()))?;
    nor::validate_range(&model, flash_addr as u64, len as u64, end)?;

    uart.log_read_start(&mut target, "dump", flash_addr, len)?;
    let data = nor::read_data(&mut target, &mut ssi, flash_addr, len)?;
    uart.log_read_done(&mut target, "dump", flash_addr, len, Some("pass"))?;
    let _ = ssi.shutdown(&mut target);
    let _ = uart.flush(&mut target);
    Ok((model, data))
}

/// 同步执行一次完整的 SSI Flash 烧录任务。
pub fn download<F>(
    mut plan: DownloadPlan,
    mut on_progress: F,
    cancel: &AtomicBool,
) -> Result<DownloadReport, DownloadError>
where
    F: FnMut(ProgressEvent),
{
    let started_at = Instant::now();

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

    let configured_server = plan.gdb_server.as_socket_str();

    on_progress(ProgressEvent {
        stage: ProgressStage::Connecting,
        sector_index: 0,
        total_sectors,
        file_offset: initial_file_offset,
        flash_addr: initial_flash_addr,
        verified_bytes: 0,
        total_bytes,
        message: format!("连接 GDB Server {configured_server} ..."),
    });

    let mut target = FlashTarget::connect(&configured_server).map_err(|e| DownloadError::Connect {
        addr: configured_server.clone(),
        message: format!("{e:#}"),
    })?;
    let peer = target.peer();
    let cpuid = target.cpuid();

    // 初始化时钟（参考 main.c::SystemInit）
    on_progress(ProgressEvent {
        stage: ProgressStage::InitClock,
        sector_index: 0,
        total_sectors,
        file_offset: initial_file_offset,
        flash_addr: initial_flash_addr,
        verified_bytes: 0,
        total_bytes,
        message: format!(
            "已连接 {peer} (CPUID={cpuid:#010x})，初始化 {} 时钟 ...",
            plan.chip.name
        ),
    });
    let apb_clk_hz = chip::init_clocks(&mut target, &plan.chip)?;

    // 初始化板端串口并输出启动行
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
    let uart = UartController::init(&mut target, &plan.chip, apb_clk_hz)?;
    match plan.controller {
        FlashController::Ssi => uart.log_start(&mut target, plan.chip.name, plan.chip.ssi_base)?,
        FlashController::Sfc => uart.log_start_sfc(
            &mut target,
            plan.chip.name,
            plan.chip.sfc_reg_base.unwrap_or(0),
            plan.chip.sfc_mem_base.unwrap_or(0),
        )?,
    }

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
    let (model, resolved_dump_size) = match backend.probe(&mut target).and_then(|m| {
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
        Ok((m, dump_size))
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

    let esram_base = plan.chip.sector_buf_base();
    let mut verified_bytes = 0u64;
    let mut unlock_report: Option<UnlockReport> = None;
    let mut lock_report: Option<LockReport> = None;
    let mut relock_report: Option<RelockReport> = None;
    let dump_out_path = plan.dump.as_ref().map(|d| d.out_path.clone());

    // 顺序执行：
    // - 只读模式（--dump-flash）：分块流式读取 Flash 并写入本地文件；
    // - 烧录/写保护模式：1) 若 --relock 先记住当前锁快照 -> 2) 无条件 unlock（--unlock 或 --relock）
    //   -> 3) 逐扇区烧录校验（若有 --bin）-> 4) --lock-size 加新锁 或 --relock 恢复原锁
    let loop_result: Result<(), DownloadError> = (|| {
        if let Some(dump) = plan.dump.as_ref() {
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
            let file = File::create(&dump.out_path).map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("创建输出文件 \"{}\" 失败: {e}", dump.out_path.display()),
            })?;
            let mut writer = BufWriter::new(file);
            let start_addr = dump.flash_addr as u32;
            let total_len = resolved_dump_size as usize;

            uart.log_read_start(&mut target, "dump", start_addr, total_len)?;
            on_progress(ProgressEvent {
                stage: ProgressStage::DumpFlash,
                sector_index: 0,
                total_sectors,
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
                    total_sectors,
                    dump.out_path.display()
                ),
            });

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
                let chunk_len = (resolved_dump_size - done).min(SECTOR_SIZE) as usize;
                let data = backend.read_data(&mut target, cur_addr, chunk_len)?;
                writer.write_all(&data).map_err(|e| DownloadError::Hardware {
                    stage: "dump-file",
                    addr: Some(cur_addr),
                    message: format!("写入输出文件 \"{}\" 失败: {e}", dump.out_path.display()),
                })?;
                done += chunk_len as u64;
                verified_bytes = done;

                on_progress(ProgressEvent {
                    stage: ProgressStage::DumpFlash,
                    sector_index: chunk_idx,
                    total_sectors,
                    file_offset: done,
                    flash_addr: cur_addr as u64,
                    verified_bytes: done,
                    total_bytes: resolved_dump_size,
                    message: format!(
                        "已导出块 {chunk_idx}/{total_sectors} ({cur_addr:#010x}, +{chunk_len}B)"
                    ),
                });
            }

            writer.flush().map_err(|e| DownloadError::Hardware {
                stage: "dump-file",
                addr: None,
                message: format!("刷新输出文件 \"{}\" 失败: {e}", dump.out_path.display()),
            })?;
            uart.log_read_done(&mut target, "dump", start_addr, total_len, Some("pass"))?;
            return Ok(());
        }

        let saved_lock: Option<SavedLockState> = if plan.relock {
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
            Some(saved)
        } else {
            None
        };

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
            for op in &write.sectors {
                // 取消检查仅在扇区间生效，避免破坏已擦除尚未写回的扇区
                if cancel.load(Ordering::Relaxed) {
                    return Err(DownloadError::Cancelled {
                        verified_bytes,
                        total_bytes,
                    });
                }

                // 读取本轮 BIN 片段（精确读取，短读在擦除前报错）
                let bin_patch = read_exact_at(&mut write.file, op.file_pos, op.patch_len)?;

                // 步骤 1：准备 eSRAM 4 KiB 扇区镜像
                let mut expected_sector = vec![0u8; SECTOR_SIZE as usize];
                if op.is_full_sector() {
                    expected_sector.copy_from_slice(&bin_patch);
                    on_progress(ProgressEvent {
                        stage: ProgressStage::StageEsram,
                        sector_index: op.index,
                        total_sectors,
                        file_offset: op.file_pos,
                        flash_addr: op.sector_base as u64,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "扇区 {}/{total_sectors} ({:#010x}) 整扇区写入 eSRAM ({esram_base:#010x})",
                            op.index, op.sector_base
                        ),
                    });
                    target
                        .write_mem(esram_base, &expected_sector)
                        .map_err(|e| DownloadError::Hardware {
                            stage: "stage-esram",
                            addr: Some(esram_base),
                            message: format!("整扇区写入 eSRAM 失败: {e:#}"),
                        })?;
                } else {
                    // 部分扇区：先预读原 4 KiB 扇区到 eSRAM，再局部覆盖 BIN 字节
                    on_progress(ProgressEvent {
                        stage: ProgressStage::PreReadSector,
                        sector_index: op.index,
                        total_sectors,
                        file_offset: op.file_pos,
                        flash_addr: op.sector_base as u64,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "扇区 {}/{total_sectors} ({:#010x}) 部分覆盖 ({}B @ +{}), 预读原扇区 ...",
                            op.index, op.sector_base, op.patch_len, op.sector_offset
                        ),
                    });
                    uart.log_read_start(
                        &mut target,
                        "pre-read",
                        op.sector_base,
                        SECTOR_SIZE as usize,
                    )?;
                    let orig =
                        backend.read_data(&mut target, op.sector_base, SECTOR_SIZE as usize)?;
                    uart.log_read_done(
                        &mut target,
                        "pre-read",
                        op.sector_base,
                        SECTOR_SIZE as usize,
                        None,
                    )?;

                    expected_sector.copy_from_slice(&orig);
                    expected_sector[op.sector_offset..op.sector_offset + op.patch_len]
                        .copy_from_slice(&bin_patch);

                    on_progress(ProgressEvent {
                        stage: ProgressStage::StageEsram,
                        sector_index: op.index,
                        total_sectors,
                        file_offset: op.file_pos,
                        flash_addr: op.sector_base as u64,
                        verified_bytes,
                        total_bytes,
                        message: format!(
                            "扇区 {}/{total_sectors} 写入原扇区到 eSRAM 并覆盖 {:#010x}..{:#010x}",
                            op.index,
                            op.esram_patch_addr,
                            op.esram_patch_addr + op.patch_len as u32
                        ),
                    });
                    target
                        .write_mem(esram_base, &orig)
                        .map_err(|e| DownloadError::Hardware {
                            stage: "stage-esram",
                            addr: Some(esram_base),
                            message: format!("原扇区写入 eSRAM 失败: {e:#}"),
                        })?;
                    target
                        .write_mem(op.esram_patch_addr, &bin_patch)
                        .map_err(|e| DownloadError::Hardware {
                            stage: "stage-esram",
                            addr: Some(op.esram_patch_addr),
                            message: format!("局部覆盖 eSRAM 失败: {e:#}"),
                        })?;
                }

                // 步骤 2：擦除前从 eSRAM 完整回读并逐字节核对
                on_progress(ProgressEvent {
                    stage: ProgressStage::VerifyEsram,
                    sector_index: op.index,
                    total_sectors,
                    file_offset: op.file_pos,
                    flash_addr: op.sector_base as u64,
                    verified_bytes,
                    total_bytes,
                    message: format!("扇区 {}/{total_sectors} 擦除前核对 eSRAM 4 KiB ...", op.index),
                });
                let staged = target
                    .read_mem(esram_base, SECTOR_SIZE as usize)
                    .map_err(|e| DownloadError::Hardware {
                        stage: "verify-esram",
                        addr: Some(esram_base),
                        message: format!("回读 eSRAM 失败: {e:#}"),
                    })?;
                if let Some((diff_off, exp, got)) = first_diff(&expected_sector, &staged) {
                    return Err(DownloadError::VerifyMismatch {
                        stage: "verify-esram",
                        addr: esram_base + diff_off as u32,
                        expected: exp,
                        actual: got,
                    });
                }

                // 步骤 3：擦除 4 KiB 扇区并确认擦后全为 0xFF
                on_progress(ProgressEvent {
                    stage: ProgressStage::EraseSector,
                    sector_index: op.index,
                    total_sectors,
                    file_offset: op.file_pos,
                    flash_addr: op.sector_base as u64,
                    verified_bytes,
                    total_bytes,
                    message: format!(
                        "扇区 {}/{total_sectors} 擦除 {:#010x} (4096B) ...",
                        op.index, op.sector_base
                    ),
                });
                uart.log_erase_start(
                    &mut target,
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    op.index,
                    total_sectors,
                )?;
                backend.erase_sector_4k(&mut target, &model, op.sector_base)?;
                uart.log_erase_done(
                    &mut target,
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    op.index,
                    total_sectors,
                )?;

                on_progress(ProgressEvent {
                    stage: ProgressStage::CheckErase,
                    sector_index: op.index,
                    total_sectors,
                    file_offset: op.file_pos,
                    flash_addr: op.sector_base as u64,
                    verified_bytes,
                    total_bytes,
                    message: format!(
                        "扇区 {}/{total_sectors} 检查擦后全 0xFF ({:#010x}) ...",
                        op.index, op.sector_base
                    ),
                });
                uart.log_read_start(
                    &mut target,
                    "erase-check",
                    op.sector_base,
                    SECTOR_SIZE as usize,
                )?;
                let erased =
                    backend.read_data(&mut target, op.sector_base, SECTOR_SIZE as usize)?;
                if let Some((diff_off, &actual)) =
                    erased.iter().enumerate().find(|(_, b)| **b != 0xFF)
                {
                    let fail_addr = op.sector_base + diff_off as u32;
                    let _ = uart.log_read_done(
                        &mut target,
                        "erase-check",
                        op.sector_base,
                        SECTOR_SIZE as usize,
                        Some(&format!("fail@{fail_addr:#010x}=0x{actual:02x}")),
                    );
                    return Err(DownloadError::VerifyMismatch {
                        stage: "erase-check",
                        addr: fail_addr,
                        expected: 0xFF,
                        actual,
                    });
                }
                uart.log_read_done(
                    &mut target,
                    "erase-check",
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    Some("pass"),
                )?;

                // 步骤 4：以从 eSRAM 读回的 4096 字节写回整个扇区
                on_progress(ProgressEvent {
                    stage: ProgressStage::WriteSector,
                    sector_index: op.index,
                    total_sectors,
                    file_offset: op.file_pos,
                    flash_addr: op.sector_base as u64,
                    verified_bytes,
                    total_bytes,
                    message: format!(
                        "扇区 {}/{total_sectors} 写回 {:#010x} (4096B) ...",
                        op.index, op.sector_base
                    ),
                });
                uart.log_write_start(
                    &mut target,
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    op.index,
                    total_sectors,
                )?;
                backend.program_sector_4k(&mut target, &model, op.sector_base, &staged)?;
                uart.log_write_done(
                    &mut target,
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    op.index,
                    total_sectors,
                )?;

                // 步骤 5：重新读取整个 Flash 扇区并与 eSRAM 内容逐字节校验
                on_progress(ProgressEvent {
                    stage: ProgressStage::VerifySector,
                    sector_index: op.index,
                    total_sectors,
                    file_offset: op.file_pos,
                    flash_addr: op.sector_base as u64,
                    verified_bytes,
                    total_bytes,
                    message: format!(
                        "扇区 {}/{total_sectors} 回读校验 {:#010x} (4096B) ...",
                        op.index, op.sector_base
                    ),
                });
                uart.log_read_start(
                    &mut target,
                    "verify",
                    op.sector_base,
                    SECTOR_SIZE as usize,
                )?;
                let readback =
                    backend.read_data(&mut target, op.sector_base, SECTOR_SIZE as usize)?;
                if let Some((diff_off, exp, got)) = first_diff(&staged, &readback) {
                    let fail_addr = op.sector_base + diff_off as u32;
                    let _ = uart.log_read_done(
                        &mut target,
                        "verify",
                        op.sector_base,
                        SECTOR_SIZE as usize,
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
                uart.log_read_done(
                    &mut target,
                    "verify",
                    op.sector_base,
                    SECTOR_SIZE as usize,
                    Some("pass"),
                )?;

                verified_bytes += op.patch_len as u64;
            }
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

        if let Some(saved) = saved_lock {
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
                protect::restore_lock_state(&mut io, &model, &saved)?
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

    loop_result?;

    let elapsed = started_at.elapsed();
    let action_summary = match &dump_out_path {
        Some(p) => format!("导出 {total_bytes}B ({total_sectors} 块) -> {}", p.display()),
        None => format!("写入 {total_bytes}B ({total_sectors} 扇区)"),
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

    Ok(DownloadReport {
        chip_name: plan.chip.name.to_string(),
        controller: plan.controller,
        configured_server,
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
        flash_capacity: model.capacity_bytes,
        flash_addr: initial_flash_addr,
        size: total_bytes,
        sectors_processed: total_sectors,
        dump_path: dump_out_path,
        unlock_report,
        lock_report,
        relock_report,
        elapsed,
    })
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
