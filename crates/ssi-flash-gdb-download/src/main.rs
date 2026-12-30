//! `ssi-flash-gdb-download` 独立命令行工具入口（支持 GDB RSP / TCP 与 J-Link USB SWD）。

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};

use clap::Parser;
use ssi_flash_gdb_download::{
    BusWidthMode, ConnectionInput, DEFAULT_CHIP, DownloadError, DownloadOptions, FlashController,
    LockRequest, ProgressStage, TargetDownloadRequest, download_target, enumerate_jlink_probes,
    parse_aligned_base, parse_size_or_addr, parse_ssi_base,
};

static CANCELLED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigint(_sig: libc::c_int) {
    CANCELLED.store(true, Ordering::Relaxed);
}

#[derive(Debug, Parser)]
#[command(
    name = "ssi-flash-gdb-download",
    version,
    about = "直控目标芯片 SSI/SFC 控制器烧录、导出与管理 SPI NOR Flash（支持 J-Link USB SWD 与 GDB RSP）"
)]
struct Cli {
    /// 仅枚举本机 SEGGER J-Link USB 探针（不初始化目标、不停止 CPU、不要求 --bin）
    #[arg(long = "list-jlink", default_value_t = false)]
    list_jlink: bool,

    /// 与 --list-jlink 配合以纯 JSON 格式输出到 stdout
    #[arg(long = "json", default_value_t = false)]
    json: bool,

    /// 原始二进制镜像文件路径（若仅执行 --dump-flash / --unlock / --lock-size 可省略）
    #[arg(long = "bin")]
    bin: Option<PathBuf>,

    /// 读取 Flash 内容保存到指定输出文件（与 --bin/--unlock/--lock-size/--relock 互斥；--size=0 或省略时读取至整片 Flash 末尾）
    #[arg(long = "dump-flash")]
    dump_flash: Option<PathBuf>,

    /// 目标 Flash 起始字节地址（支持十进制、0x 十六进制及 B/byte/K/KB/M/MB 单位），默认 0
    #[arg(long = "flash-addr")]
    flash_addr: Option<String>,

    /// BIN 文件起始字节偏移，默认 0
    #[arg(long = "bin-offset")]
    bin_offset: Option<String>,

    /// 读写字节数（烧录模式省略时写至文件末尾；--dump-flash 模式省略或为 0 时读至整片 Flash 末尾）
    #[arg(long = "size")]
    size: Option<String>,

    /// 目标芯片型号（决定 eSRAM/SYSCTL/SSI/SFC 基址及复位配置），默认 n20
    #[arg(long = "chip")]
    chip: Option<String>,

    /// 烧录或操作 SFC 控制器控制的 Flash（默认走 SSI 控制器）
    #[arg(long = "sfc", default_value_t = false)]
    sfc: bool,

    /// 强制使用 4 线模式（Quad SPI，覆盖自动 4->2->1 线探测；互斥于 --2line / --1line）
    #[arg(long = "4line", default_value_t = false)]
    line4: bool,

    /// 强制使用 2 线模式（Dual SPI，覆盖自动 4->2->1 线探测；互斥于 --4line / --1line）
    #[arg(long = "2line", default_value_t = false)]
    line2: bool,

    /// 强制使用 1 线模式（Standard SPI，覆盖自动 4->2->1 线探测；互斥于 --4line / --2line）
    #[arg(long = "1line", default_value_t = false)]
    line1: bool,

    /// 无 SYSCTL 模块模式：不读写任何 SYSCTL 时钟/门控/复位寄存器，固定 APB 为 25 MHz
    #[arg(long = "25mhz", default_value_t = false)]
    fixed_25mhz: bool,

    /// 启用板端串口初始化与状态输出（默认关闭，仅追加 --uart 时初始化 UART 并打印状态）
    #[arg(long = "uart", default_value_t = false)]
    uart: bool,

    /// 无条件移除目标 Flash 写保护（可独立使用；与 --bin 同用时在擦写前执行）
    #[arg(long = "unlock", default_value_t = false)]
    unlock: bool,

    /// 设置 Flash 写保护大小（自动按 Flash 型号选择覆盖目标区间的最小合法保护块；与 --bin 同用时在烧录后执行）
    #[arg(long = "lock-size")]
    lock_size: Option<String>,

    /// 写保护起始偏移，默认 0（仅与 --lock-size 配合使用）
    #[arg(long = "lock-offset")]
    lock_offset: Option<String>,

    /// 先记住当前 Flash 写保护配置 -> 自动 unlock -> 写数据校验 -> 按原配置重新加锁（与 --lock-size 互斥）
    #[arg(long = "relock", default_value_t = false)]
    relock: bool,

    /// 可选覆盖芯片默认 SSI 基址（仅 SSI 模式有效，十六进制或十进制，4 字节对齐且非零）
    #[arg(long = "ssi-base")]
    ssi_base: Option<String>,

    /// 可选覆盖芯片默认 SFC 寄存器基址（仅 --sfc 模式有效，4 字节对齐且非零）
    #[arg(long = "sfc-reg-base")]
    sfc_reg_base: Option<String>,

    /// 可选覆盖芯片默认 SFC 内存映射基址（仅 --sfc 模式有效，4 字节对齐且非零）
    #[arg(long = "sfc-mem-base")]
    sfc_mem_base: Option<String>,

    /// GDB Server TCP 地址（IPv4 或主机名:端口；未指定任何连接参数时默认 127.0.0.1:2331）
    #[arg(long = "gdb-server")]
    gdb_server: Option<String>,

    /// 通过本机 J-Link USB SWD 直连（自动探测：仅在唯一探针时连接，多台报错不盲选）
    #[arg(long = "jlink", default_value_t = false)]
    jlink: bool,

    /// 按本次枚举的 0-based 序号选择 J-Link USB 探针（例如第 2 台传 1）
    #[arg(long = "jlink-index")]
    jlink_index: Option<usize>,

    /// 按原始序列号字符串精确选择 J-Link USB 探针（保留前导零）
    #[arg(long = "jlink-serial")]
    jlink_serial: Option<String>,

    /// 按 Linux USB 物理端口路径精确选择 J-Link USB 探针（例如 1-2.4）
    #[arg(long = "jlink-port")]
    jlink_port: Option<String>,

    /// J-Link USB SWD 时钟频率（kHz，范围 100..=50000，默认 1000）
    #[arg(long = "swd-speed", alias = "swd-speed-khz")]
    swd_speed: Option<u32>,

    /// 可选显式指定 SWD AHB-AP 编号（省略时自动扫描 AP 0..=7 查找唯一 Cortex-M3）
    #[arg(long = "swd-ap")]
    swd_ap: Option<u8>,

    /// 选中 J-Link 后的一致性断言：核验序列号必须严格匹配（不参与选择）
    #[arg(long = "expect-jlink-serial")]
    expect_jlink_serial: Option<String>,

    /// 选中 J-Link 后的一致性断言：核验本次快照 ID 必须严格匹配（不参与选择）
    #[arg(long = "expect-snapshot")]
    expect_snapshot: Option<String>,
}

fn has_non_list_options(cli: &Cli) -> bool {
    cli.bin.is_some()
        || cli.dump_flash.is_some()
        || cli.flash_addr.is_some()
        || cli.bin_offset.is_some()
        || cli.size.is_some()
        || cli.chip.is_some()
        || cli.sfc
        || cli.line4
        || cli.line2
        || cli.line1
        || cli.fixed_25mhz
        || cli.uart
        || cli.unlock
        || cli.lock_size.is_some()
        || cli.lock_offset.is_some()
        || cli.relock
        || cli.ssi_base.is_some()
        || cli.sfc_reg_base.is_some()
        || cli.sfc_mem_base.is_some()
        || cli.gdb_server.is_some()
        || cli.jlink
        || cli.jlink_index.is_some()
        || cli.jlink_serial.is_some()
        || cli.jlink_port.is_some()
        || cli.swd_speed.is_some()
        || cli.swd_ap.is_some()
        || cli.expect_jlink_serial.is_some()
        || cli.expect_snapshot.is_some()
}

fn run_list_jlink(as_json: bool) -> Result<(), DownloadError> {
    let snapshot = enumerate_jlink_probes().map_err(|e| DownloadError::Hardware {
        stage: "list-jlink",
        addr: None,
        message: e.to_string(),
    })?;

    if as_json {
        let json_str = serde_json::to_string_pretty(&snapshot.to_json_value()).map_err(|e| {
            DownloadError::Hardware {
                stage: "list-jlink",
                addr: None,
                message: format!("序列化 J-Link 列表 JSON 失败: {e}"),
            }
        })?;
        println!("{json_str}");
        return Ok(());
    }

    if snapshot.devices.is_empty() {
        println!(
            "未发现 SEGGER J-Link USB 探针 (snapshotId={})",
            snapshot.snapshot_id
        );
        return Ok(());
    }

    println!(
        "发现 {} 台 SEGGER J-Link USB 探针 (snapshotId={}):",
        snapshot.devices.len(),
        snapshot.snapshot_id
    );
    for dev in &snapshot.devices {
        println!("  {}", dev.display_line());
    }
    Ok(())
}

fn run(cli: Cli) -> Result<(), DownloadError> {
    if cli.list_jlink {
        if has_non_list_options(&cli) {
            return Err(DownloadError::InvalidArg(
                "--list-jlink 仅用于枚举本机 J-Link 探针（可配合 --json），不能与烧录、导出、写保护、控制器或连接参数混用"
                    .into(),
            ));
        }
        return run_list_jlink(cli.json);
    }

    if cli.json {
        return Err(DownloadError::InvalidArg(
            "--json 当前仅支持与 --list-jlink 配合使用".into(),
        ));
    }

    // 先校验连接参数互斥与规范化，再处理业务参数（不触碰任何硬件）
    let connection = ConnectionInput {
        gdb_server: cli.gdb_server,
        jlink: cli.jlink,
        jlink_index: cli.jlink_index,
        jlink_serial: cli.jlink_serial,
        jlink_port: cli.jlink_port,
        swd_speed_khz: cli.swd_speed,
        swd_ap: cli.swd_ap,
        expect_jlink_serial: cli.expect_jlink_serial,
        expect_snapshot: cli.expect_snapshot,
    }
    .normalize()?;

    let flash_addr = match cli.flash_addr.as_deref() {
        Some(s) => parse_size_or_addr(s)?,
        None => 0,
    };
    let bin_offset = match cli.bin_offset.as_deref() {
        Some(s) => parse_size_or_addr(s)?,
        None => 0,
    };
    let size = cli
        .size
        .as_deref()
        .map(parse_size_or_addr)
        .transpose()?;
    let lock = match (&cli.lock_size, &cli.lock_offset) {
        (Some(sz_str), off_str) => {
            let lock_size = parse_size_or_addr(sz_str)?;
            let lock_offset = match off_str {
                Some(s) => parse_size_or_addr(s)?,
                None => 0,
            };
            Some(LockRequest {
                offset: lock_offset,
                size: lock_size,
            })
        }
        (None, Some(_)) => {
            return Err(DownloadError::InvalidArg(
                "--lock-offset 必须与 --lock-size 一起使用".into(),
            ));
        }
        (None, None) => None,
    };
    let ssi_base = cli
        .ssi_base
        .as_deref()
        .map(parse_ssi_base)
        .transpose()?;
    let sfc_reg_base = cli
        .sfc_reg_base
        .as_deref()
        .map(|s| parse_aligned_base("sfc-reg-base", s))
        .transpose()?;
    let sfc_mem_base = cli
        .sfc_mem_base
        .as_deref()
        .map(|s| parse_aligned_base("sfc-mem-base", s))
        .transpose()?;
    let controller = if cli.sfc {
        FlashController::Sfc
    } else {
        FlashController::Ssi
    };

    let line_flags = u8::from(cli.line4) + u8::from(cli.line2) + u8::from(cli.line1);
    if line_flags > 1 {
        return Err(DownloadError::InvalidArg(
            "--4line / --2line / --1line 互斥，最多只能指定其中一个".into(),
        ));
    }
    let bus_width = if cli.line4 {
        BusWidthMode::Quad4Line
    } else if cli.line2 {
        BusWidthMode::Dual2Line
    } else if cli.line1 {
        BusWidthMode::Single1Line
    } else {
        BusWidthMode::Auto
    };

    let req = TargetDownloadRequest {
        connection,
        options: DownloadOptions {
            bin_path: cli.bin,
            dump_path: cli.dump_flash,
            flash_addr,
            bin_offset,
            size,
            chip: cli.chip.unwrap_or_else(|| DEFAULT_CHIP.to_string()),
            controller,
            bus_width,
            fixed_apb_25mhz: cli.fixed_25mhz,
            enable_uart: cli.uart,
            ssi_base,
            sfc_reg_base,
            sfc_mem_base,
            unlock: cli.unlock,
            lock,
            relock: cli.relock,
        },
    };

    let plan = req.prepare()?;
    let write_desc = match (&plan.write, &plan.dump) {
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
                None => String::from("auto(至整片末尾)"),
            }
        ),
        (None, None) => String::from("仅写保护操作"),
    };
    let prot_desc = format!(
        "{}{}{}",
        if plan.relock { " relock=true" } else { "" },
        if plan.unlock { " unlock=true" } else { "" },
        plan.lock
            .map(|l| format!(" lock={:#x}+{}B", l.offset, l.size))
            .unwrap_or_default()
    );
    let uart_desc = if plan.enable_uart {
        format!(" uart={:#010x}", plan.chip.uart_base)
    } else {
        String::new()
    };
    let target_desc = plan.connection.describe();
    let target_label = if plan.connection.is_usb() {
        "target"
    } else {
        "server"
    };
    match plan.controller {
        FlashController::Ssi => println!(
            "准备执行: mode=ssi {write_desc}{prot_desc}, chip={} ssi={:#010x}{uart_desc} {target_label}={target_desc}",
            plan.chip.name, plan.chip.ssi_base
        ),
        FlashController::Sfc => println!(
            "准备执行: mode=sfc {write_desc}{prot_desc}, chip={} sfc_reg={:#010x} sfc_mem={:#010x}{uart_desc} {target_label}={target_desc}",
            plan.chip.name,
            plan.chip.sfc_reg_base.unwrap_or(0),
            plan.chip.sfc_mem_base.unwrap_or(0)
        ),
    }

    let report = download_target(
        plan,
        |ev| match ev.stage {
            ProgressStage::Connecting
            | ProgressStage::InitClock
            | ProgressStage::InitUart
            | ProgressStage::InitSsi
            | ProgressStage::ProbeFlash
            | ProgressStage::UnlockFlash
            | ProgressStage::EraseSector
            | ProgressStage::WriteSector
            | ProgressStage::VerifySector
            | ProgressStage::LockFlash
            | ProgressStage::Finished => {
                println!("[{}/{}B] {}", ev.verified_bytes, ev.total_bytes, ev.message);
            }
            ProgressStage::DumpFlash => {
                let should_print = ev.sector_index == 0
                    || ev.total_sectors <= 256
                    || ev.sector_index == ev.total_sectors
                    || ev.sector_index.is_multiple_of(16);
                if should_print {
                    println!("[{}/{}B] {}", ev.verified_bytes, ev.total_bytes, ev.message);
                }
            }
            _ => {}
        },
        &CANCELLED,
    )?;

    let unlock_tail = report
        .unlock_report
        .map(|u| {
            format!(
                " unlock(sr1={:#04x}->{:#04x}{})",
                u.before_sr1,
                u.after_sr1,
                match (u.before_sr2, u.after_sr2) {
                    (Some(b), Some(a)) => format!(",sr2={b:#04x}->{a:#04x}"),
                    _ => String::new(),
                }
            )
        })
        .unwrap_or_default();
    let lock_tail = report
        .lock_report
        .as_ref()
        .map(|l| {
            format!(
                " lock(req={:#x}+{}B -> actual={:#x}+{}B {} sr1={:#04x}{})",
                l.selection.req_offset,
                l.selection.req_size,
                l.selection.actual_start,
                l.selection.actual_size(),
                l.selection.desc,
                l.after_sr1,
                l.after_sr2
                    .map(|s2| format!(",sr2={s2:#04x}"))
                    .unwrap_or_default()
            )
        })
        .unwrap_or_default();

    let relock_tail = report
        .relock_report
        .map(|r| {
            format!(
                " relock(saved_sr1={:#04x}{} -> restored_sr1={:#04x}{})",
                r.saved.sr1,
                r.saved
                    .sr2
                    .map(|s2| format!(",sr2={s2:#04x}"))
                    .unwrap_or_default(),
                r.after_sr1,
                r.after_sr2
                    .map(|s2| format!(",sr2={s2:#04x}"))
                    .unwrap_or_default()
            )
        })
        .unwrap_or_default();

    let dump_tail = report
        .dump_path
        .as_ref()
        .map(|p| format!(" dump={}", p.display()))
        .unwrap_or_default();
    let speed_tail = report
        .write_speed_kbs
        .map(|s| format!(" write_speed={s:.1}KB/s"))
        .unwrap_or_default();

    match report.controller {
        FlashController::Ssi => println!(
            "成功: mode=ssi chip={} peer={} cpuid={:#010x} apb={}MHz bus={} ssi={:#010x} fifo={}/{} flash={}({:#08x}, {}B) range={:#010x}+{}B sectors={}{speed_tail}{dump_tail}{unlock_tail}{lock_tail}{relock_tail} elapsed={:.2}s",
            report.chip_name,
            report.peer,
            report.cpuid,
            report.apb_clk_hz / 1_000_000,
            report.bus_desc,
            report.ssi_base,
            report.tx_fifo_depth,
            report.rx_fifo_depth,
            report.flash_model,
            report.jedec_id,
            report.flash_capacity,
            report.flash_addr,
            report.size,
            report.sectors_processed,
            report.elapsed.as_secs_f64()
        ),
        FlashController::Sfc => println!(
            "成功: mode=sfc chip={} peer={} cpuid={:#010x} apb={}MHz bus={} sfc_reg={:#010x} sfc_mem={:#010x} flash={}({:#08x}, {}B) range={:#010x}+{}B sectors={}{speed_tail}{dump_tail}{unlock_tail}{lock_tail}{relock_tail} elapsed={:.2}s",
            report.chip_name,
            report.peer,
            report.cpuid,
            report.apb_clk_hz / 1_000_000,
            report.bus_desc,
            report.sfc_reg_base.unwrap_or(0),
            report.sfc_mem_base.unwrap_or(0),
            report.flash_model,
            report.jedec_id,
            report.flash_capacity,
            report.flash_addr,
            report.size,
            report.sectors_processed,
            report.elapsed.as_secs_f64()
        ),
    }
    if let Some(summary) = report.transfer_rate_summary() {
        println!("{summary}");
    }
    Ok(())
}

fn main() -> ExitCode {
    unsafe {
        libc::signal(libc::SIGINT, handle_sigint as *const () as libc::sighandler_t);
    }

    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let is_help_or_version = matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            let _ = e.print();
            return if is_help_or_version {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            };
        }
    };

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("错误: {e}");
            ExitCode::from(e.exit_code() as u8)
        }
    }
}
