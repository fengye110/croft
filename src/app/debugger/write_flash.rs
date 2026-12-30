//! Croft `launch.json` `"type": "write-flash"` 一次性 SSI Flash 烧录任务管理。
//!
//! 直接复用 `ssi_flash_gdb_download` 库，在工作线程同步执行烧录并通过 channel 向
//! UI 线程推送进度、完成和错误事件，支持 Shift+F5 停止取消和目标占用互斥检查。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[cfg(feature = "cortex-m3-debug")]
use std::sync::mpsc;

use super::*;

#[cfg(feature = "cortex-m3-debug")]
pub(super) enum FlashMessage {
    Progress(ssi_flash_gdb_download::ProgressEvent),
    Finished(Result<ssi_flash_gdb_download::DownloadReport, ssi_flash_gdb_download::DownloadError>),
}

/// 正在后台执行的 `write-flash` 烧录任务状态。
pub(in crate::app) struct FlashJob {
    pub(super) name: String,
    #[cfg(feature = "cortex-m3-debug")]
    pub(super) target_server: String,
    pub(super) cancel: Arc<AtomicBool>,
    #[cfg(feature = "cortex-m3-debug")]
    pub(super) rx: mpsc::Receiver<FlashMessage>,
}

impl App {
    /// 是否存在正在进行的 `write-flash` 烧录任务。
    pub(in crate::app) fn has_active_flash_job(&self) -> bool {
        self.debug.flash_job.is_some()
    }

    /// 请求安全取消正在进行的 `write-flash` 烧录任务（在扇区边界生效）。
    pub(in crate::app) fn cancel_write_flash_job(&mut self) -> bool {
        let Some(job) = self.debug.flash_job.as_ref() else {
            return false;
        };
        job.cancel.store(true, Ordering::Relaxed);
        self.status = format!(
            "正在安全取消烧录 \"{}\"（等待当前扇区收尾）...",
            job.name
        );
        self.debug_console_push(format!(
            "[write-flash] 已请求停止 \"{}\"（将在当前扇区完成后安全退出）",
            job.name
        ));
        true
    }

    /// 启动一次 `write-flash` 配置烧录任务（在应用断点之前由 `launch_resolved_in` 分派）。
    pub(in crate::app) fn launch_write_flash(&mut self, rc: crate::dap::configs::ResolvedConfig) {
        #[cfg(not(feature = "cortex-m3-debug"))]
        {
            let _ = rc;
            self.debug_error(
                "Rebuild Croft with --features cortex-m3-debug to use write-flash".to_string(),
            );
            return;
        }

        #[cfg(feature = "cortex-m3-debug")]
        {
            use ssi_flash_gdb_download::{
                BusWidthMode, DEFAULT_CHIP, DEFAULT_GDB_SERVER, DownloadRequest, FlashController,
                LockRequest, parse_aligned_base, parse_size_or_addr,
            };

            if let Some(active) = &self.debug.flash_job {
                self.debug_error(format!(
                    "目标 {} 正在执行烧录任务 \"{}\"，请等待完成或按 Shift+F5 停止后再试",
                    active.target_server, active.name
                ));
                return;
            }
            if !self.debug.sessions.is_empty() {
                self.debug_error(
                    "已有活跃调试会话占用目标，请先停止调试再执行 write-flash".to_string(),
                );
                return;
            }

            let name = rc.name.clone();
            let bin_path = match rc.extra.get("bin") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(s)) if !s.trim().is_empty() => {
                    Some(crate::dap::configs::absolute_in(s.trim(), &rc.workspace_folder))
                }
                Some(_) => {
                    self.debug_error(format!("config \"{name}\": 字段 \"bin\" 必须为非空字符串"));
                    return;
                }
            };
            let dump_path = match rc.extra.get("dump-flash") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(s)) if !s.trim().is_empty() => {
                    Some(crate::dap::configs::absolute_in(s.trim(), &rc.workspace_folder))
                }
                Some(_) => {
                    self.debug_error(format!(
                        "config \"{name}\": 字段 \"dump-flash\" 必须为非空字符串"
                    ));
                    return;
                }
            };

            let parse_u64_field = |key: &str| -> Result<Option<u64>, String> {
                match rc.extra.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(serde_json::Value::Number(n)) => n
                        .as_u64()
                        .map(Some)
                        .ok_or_else(|| format!("字段 \"{key}\" 必须为非负整数")),
                    Some(serde_json::Value::String(s)) => parse_size_or_addr(s)
                        .map(Some)
                        .map_err(|e| format!("字段 \"{key}\" 解析失败: {e}")),
                    Some(_) => Err(format!("字段 \"{key}\" 必须为非负整数或字符串")),
                }
            };

            let flash_addr = match parse_u64_field("flash-addr") {
                Ok(v) => v.unwrap_or(0),
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let bin_offset = match parse_u64_field("bin-offset") {
                Ok(v) => v.unwrap_or(0),
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let size = match parse_u64_field("size") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let chip = match rc.extra.get("chip") {
                None | Some(serde_json::Value::Null) => DEFAULT_CHIP.to_string(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(_) => {
                    self.debug_error(format!("config \"{name}\": 字段 \"chip\" 必须为字符串"));
                    return;
                }
            };
            let parse_bool_field = |key: &str| -> Result<bool, String> {
                match rc.extra.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(false),
                    Some(serde_json::Value::Bool(b)) => Ok(*b),
                    Some(_) => Err(format!("字段 \"{key}\" 必须为布尔值")),
                }
            };
            let sfc = match parse_bool_field("sfc") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let line4 = match parse_bool_field("4line") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let line2 = match parse_bool_field("2line") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let line1 = match parse_bool_field("1line") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            if u8::from(line4) + u8::from(line2) + u8::from(line1) > 1 {
                self.debug_error(format!(
                    "config \"{name}\": \"4line\" / \"2line\" / \"1line\" 互斥，最多只能开启一个"
                ));
                return;
            }
            let bus_width = if line4 {
                BusWidthMode::Quad4Line
            } else if line2 {
                BusWidthMode::Dual2Line
            } else if line1 {
                BusWidthMode::Single1Line
            } else {
                BusWidthMode::Auto
            };
            let fixed_apb_25mhz = match parse_bool_field("25mhz") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let enable_uart = match parse_bool_field("uart") {
                Ok(b) => b,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let parse_base_field = |key: &str| -> Result<Option<u32>, String> {
                match rc.extra.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(serde_json::Value::Number(n)) => {
                        let v = n
                            .as_u64()
                            .and_then(|v| u32::try_from(v).ok())
                            .ok_or_else(|| format!("字段 \"{key}\" 超出 u32 范围"))?;
                        ssi_flash_gdb_download::request::validate_aligned_base(key, v)
                            .map_err(|e| format!("{e}"))?;
                        Ok(Some(v))
                    }
                    Some(serde_json::Value::String(s)) => {
                        parse_aligned_base(key, s).map(Some).map_err(|e| format!("{e}"))
                    }
                    Some(_) => Err(format!("字段 \"{key}\" 必须为整数或字符串")),
                }
            };
            let ssi_base = match parse_base_field("ssi-base") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let sfc_reg_base = match parse_base_field("sfc-reg-base") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let sfc_mem_base = match parse_base_field("sfc-mem-base") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let unlock = match rc.extra.get("unlock") {
                None | Some(serde_json::Value::Null) => false,
                Some(serde_json::Value::Bool(b)) => *b,
                Some(_) => {
                    self.debug_error(format!("config \"{name}\": 字段 \"unlock\" 必须为布尔值"));
                    return;
                }
            };
            let lock_size = match parse_u64_field("lock-size") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let lock_offset = match parse_u64_field("lock-offset") {
                Ok(v) => v,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };
            let lock = match (lock_size, lock_offset) {
                (Some(size), off) => Some(LockRequest {
                    offset: off.unwrap_or(0),
                    size,
                }),
                (None, Some(_)) => {
                    self.debug_error(format!(
                        "config \"{name}\": 字段 \"lock-offset\" 必须与 \"lock-size\" 一起使用"
                    ));
                    return;
                }
                (None, None) => None,
            };
            let relock = match rc.extra.get("relock") {
                None | Some(serde_json::Value::Null) => false,
                Some(serde_json::Value::Bool(b)) => *b,
                Some(_) => {
                    self.debug_error(format!("config \"{name}\": 字段 \"relock\" 必须为布尔值"));
                    return;
                }
            };
            let gdb_server = match rc.extra.get("gdb-server") {
                None | Some(serde_json::Value::Null) => DEFAULT_GDB_SERVER.to_string(),
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(_) => {
                    self.debug_error(format!("config \"{name}\": 字段 \"gdb-server\" 必须为字符串"));
                    return;
                }
            };

            let req = DownloadRequest {
                bin_path,
                dump_path,
                flash_addr,
                bin_offset,
                size,
                chip,
                controller: if sfc {
                    FlashController::Sfc
                } else {
                    FlashController::Ssi
                },
                bus_width,
                fixed_apb_25mhz,
                enable_uart,
                ssi_base,
                sfc_reg_base,
                sfc_mem_base,
                unlock,
                lock,
                relock,
                gdb_server,
            };
            let plan = match req.prepare() {
                Ok(plan) => plan,
                Err(e) => {
                    self.debug_error(format!("config \"{name}\": {e}"));
                    return;
                }
            };

            let target_server = plan.gdb_server.as_socket_str();
            let write_part = match (&plan.write, &plan.dump) {
                (Some(w), _) => format!(
                    "bin={} offset={} size={}B -> flash={:#010x} ({} 扇区)",
                    w.bin_path.display(),
                    w.bin_offset,
                    w.size,
                    w.flash_addr,
                    w.sectors.len()
                ),
                (_, Some(d)) => format!(
                    "dump={} <- flash={:#010x} size={}",
                    d.out_path.display(),
                    d.flash_addr,
                    match d.requested_size {
                        Some(s) => format!("{s}B"),
                        None => String::from("auto(整片末尾)"),
                    }
                ),
                (None, None) => String::from("仅写保护操作"),
            };
            let summary = match plan.controller {
                FlashController::Ssi => format!(
                    "[write-flash] 启动 \"{name}\" (ssi): {write_part} chip={} ssi={:#010x} server={target_server}",
                    plan.chip.name,
                    plan.chip.ssi_base,
                ),
                FlashController::Sfc => format!(
                    "[write-flash] 启动 \"{name}\" (sfc): {write_part} chip={} sfc_reg={:#010x} sfc_mem={:#010x} server={target_server}",
                    plan.chip.name,
                    plan.chip.sfc_reg_base.unwrap_or(0),
                    plan.chip.sfc_mem_base.unwrap_or(0),
                ),
            };
            self.reveal_debug_view();
            self.debug_console_push(summary);
            self.run_debug.feedback = Some(format!("Flashing {name}"));
            self.run_debug.feedback_is_error = false;
            self.status = format!("Flashing {name} ({target_server}) — Shift+F5 停止");

            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_worker = Arc::clone(&cancel);
            let (tx, rx) = mpsc::channel();

            std::thread::Builder::new()
                .name("croft-write-flash".into())
                .spawn(move || {
                    let tx_progress = tx.clone();
                    let res = ssi_flash_gdb_download::download(
                        plan,
                        |ev| {
                            let _ = tx_progress.send(FlashMessage::Progress(ev));
                        },
                        &cancel_worker,
                    );
                    let _ = tx.send(FlashMessage::Finished(res));
                })
                .expect("spawn croft-write-flash thread");

            self.debug.flash_job = Some(FlashJob {
                name,
                target_server,
                cancel,
                rx,
            });
        }
    }

    /// 每帧轮询 `write-flash` 后台烧录任务消息，刷新调试控制台与状态栏。
    pub(in crate::app) fn poll_write_flash(&mut self) -> bool {
        #[cfg(not(feature = "cortex-m3-debug"))]
        {
            return false;
        }

        #[cfg(feature = "cortex-m3-debug")]
        {
            use ssi_flash_gdb_download::ProgressStage;

            let Some(job) = self.debug.flash_job.as_ref() else {
                return false;
            };
            let name = job.name.clone();
            let mut events = Vec::new();
            let mut disconnected = false;
            loop {
                match job.rx.try_recv() {
                    Ok(msg) => events.push(msg),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if events.is_empty() && !disconnected {
                return false;
            }

            let mut done = false;
            for msg in events {
                match msg {
                    FlashMessage::Progress(ev) => {
                        match ev.stage {
                            ProgressStage::Connecting
                            | ProgressStage::InitClock
                            | ProgressStage::InitUart
                            | ProgressStage::InitSsi
                            | ProgressStage::ProbeFlash
                            | ProgressStage::UnlockFlash
                            | ProgressStage::EraseSector
                            | ProgressStage::WriteSector
                            | ProgressStage::VerifySector
                            | ProgressStage::DumpFlash
                            | ProgressStage::LockFlash
                            | ProgressStage::Finished => {
                                let should_log = ev.stage != ProgressStage::DumpFlash
                                    || ev.sector_index == 0
                                    || ev.total_sectors <= 256
                                    || ev.sector_index == ev.total_sectors
                                    || ev.sector_index.is_multiple_of(16);
                                if should_log {
                                    self.debug_console_push(format!(
                                        "[write-flash] [{}/{}B] {}",
                                        ev.verified_bytes, ev.total_bytes, ev.message
                                    ));
                                }
                                self.status = format!(
                                    "Flashing {name}: [{}/{}B] {}",
                                    ev.verified_bytes, ev.total_bytes, ev.message
                                );
                            }
                            _ => {}
                        }
                    }
                    FlashMessage::Finished(Ok(report)) => {
                        done = true;
                        let line = match report.controller {
                            ssi_flash_gdb_download::FlashController::Ssi => format!(
                                "[write-flash] 成功 (ssi): {} ({:#08x}) range={:#010x}+{}B ({} 扇区) peer={} ssi={:#010x} fifo={}/{} 耗时 {:.2}s",
                                report.flash_model,
                                report.jedec_id,
                                report.flash_addr,
                                report.size,
                                report.sectors_processed,
                                report.peer,
                                report.ssi_base,
                                report.tx_fifo_depth,
                                report.rx_fifo_depth,
                                report.elapsed.as_secs_f64()
                            ),
                            ssi_flash_gdb_download::FlashController::Sfc => format!(
                                "[write-flash] 成功 (sfc): {} ({:#08x}) range={:#010x}+{}B ({} 扇区) peer={} sfc_reg={:#010x} sfc_mem={:#010x} 耗时 {:.2}s",
                                report.flash_model,
                                report.jedec_id,
                                report.flash_addr,
                                report.size,
                                report.sectors_processed,
                                report.peer,
                                report.sfc_reg_base.unwrap_or(0),
                                report.sfc_mem_base.unwrap_or(0),
                                report.elapsed.as_secs_f64()
                            ),
                        };
                        self.debug_console_push(line);
                        if let Some(summary) = report.transfer_rate_summary() {
                            self.debug_console_push(format!("[write-flash] {summary}"));
                        }
                        let rate_kbs = if report.size > 0 {
                            (report.size as f64 / 1024.0) / report.elapsed.as_secs_f64().max(1e-6)
                        } else {
                            0.0
                        };
                        if let Some(dump_path) = &report.dump_path {
                            self.run_debug.feedback = Some(format!("Dumped {name}"));
                            self.run_debug.feedback_is_error = false;
                            self.status = format!(
                                "Dumped {name} -> {}: {:.2} KB，用时 {:.2} 秒，速率 {:.2} KB/s",
                                dump_path.display(),
                                report.size as f64 / 1024.0,
                                report.elapsed.as_secs_f64(),
                                rate_kbs
                            );
                        } else if report.size > 0 {
                            self.run_debug.feedback = Some(format!("Flashed {name}"));
                            self.run_debug.feedback_is_error = false;
                            self.status = format!(
                                "Flashed {name}: {:.2} KB，用时 {:.2} 秒，速率 {:.2} KB/s",
                                report.size as f64 / 1024.0,
                                report.elapsed.as_secs_f64(),
                                rate_kbs
                            );
                        } else {
                            self.run_debug.feedback = Some(format!("Flashed {name}"));
                            self.run_debug.feedback_is_error = false;
                            self.status = format!(
                                "Flashed {name}: 写保护操作完成 ({:.2}s)",
                                report.elapsed.as_secs_f64()
                            );
                        }
                    }
                    FlashMessage::Finished(Err(err)) => {
                        done = true;
                        let msg = format!("[write-flash] 失败: {err}");
                        self.debug_console_push(msg.clone());
                        self.run_debug.feedback = Some(format!("Flash failed: {err}"));
                        self.run_debug.feedback_is_error = true;
                        self.status = msg;
                    }
                }
            }
            if disconnected && !done {
                done = true;
                self.debug_console_push(format!(
                    "[write-flash] 烧录任务 \"{name}\" 工作线程异常退出"
                ));
                self.run_debug.feedback = Some(format!("Flash aborted: {name}"));
                self.run_debug.feedback_is_error = true;
                self.status = format!("Flash aborted: {name}");
            }
            if done {
                self.debug.flash_job = None;
                self.refresh_debug_panel();
            }
            true
        }
    }
}
