//! `ssi-flash-gdb-download` 独立命令行工具入口。

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
};

use clap::Parser;
use ssi_flash_gdb_download::{
    BusWidthMode, DEFAULT_CHIP, DEFAULT_GDB_SERVER, DownloadError, DownloadRequest,
    FlashController, LockRequest, ProgressStage, download, parse_aligned_base, parse_size_or_addr,
    parse_ssi_base,
};

static CANCELLED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigint(_sig: libc::c_int) {
    CANCELLED.store(true, Ordering::Relaxed);
}

#[derive(Debug, Parser)]
#[command(
    name = "ssi-flash-gdb-download",
    version,
    about = "通过 GDB RSP 直控目标芯片 SSI/SFC 控制器烧录与管理 SPI NOR Flash 写保护（首版支持 N20）"
)]
struct Cli {
    /// 原始二进制镜像文件路径（若仅执行 --dump-flash / --unlock / --lock-size 可省略）
    #[arg(long = "bin")]
    bin: Option<PathBuf>,

    /// 读取 Flash 内容保存到指定输出文件（与 --bin/--unlock/--lock-size/--relock 互斥；--size=0 或省略时读取至整片 Flash 末尾）
    #[arg(long = "dump-flash")]
    dump_flash: Option<PathBuf>,

    /// 目标 Flash 起始字节地址（支持十进制、0x 十六进制及 B/byte/K/KB/M/MB 单位），默认 0
    #[arg(long = "flash-addr", default_value = "0")]
    flash_addr: String,

    /// BIN 文件起始字节偏移，默认 0
    #[arg(long = "bin-offset", default_value = "0")]
    bin_offset: String,

    /// 读写字节数（烧录模式省略时写至文件末尾；--dump-flash 模式省略或为 0 时读至整片 Flash 末尾）
    #[arg(long = "size")]
    size: Option<String>,

    /// 目标芯片型号（决定 eSRAM/SYSCTL/SSI/SFC 基址及复位配置），默认 n20
    #[arg(long = "chip", default_value = DEFAULT_CHIP)]
    chip: String,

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

    /// GDB Server TCP 地址（IPv4 或主机名:端口），默认 127.0.0.1:2331
    #[arg(long = "gdb-server", default_value = DEFAULT_GDB_SERVER)]
    gdb_server: String,
}

fn run(cli: Cli) -> Result<(), DownloadError> {
    let flash_addr = parse_size_or_addr(&cli.flash_addr)?;
    let bin_offset = parse_size_or_addr(&cli.bin_offset)?;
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

    let req = DownloadRequest {
        bin_path: cli.bin,
        dump_path: cli.dump_flash,
        flash_addr,
        bin_offset,
        size,
        chip: cli.chip,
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
        gdb_server: cli.gdb_server,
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
    match plan.controller {
        FlashController::Ssi => println!(
            "准备执行: mode=ssi {write_desc}{prot_desc}, chip={} ssi={:#010x}{uart_desc} server={}",
            plan.chip.name,
            plan.chip.ssi_base,
            plan.gdb_server.as_socket_str()
        ),
        FlashController::Sfc => println!(
            "准备执行: mode=sfc {write_desc}{prot_desc}, chip={} sfc_reg={:#010x} sfc_mem={:#010x}{uart_desc} server={}",
            plan.chip.name,
            plan.chip.sfc_reg_base.unwrap_or(0),
            plan.chip.sfc_mem_base.unwrap_or(0),
            plan.gdb_server.as_socket_str()
        ),
    }

    let report = download(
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
                // 64 KiB 大块（<=256 块，涵盖整片 16 MiB）每块实时打印速率；超 256 块时每 16 块节流避免刷屏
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
