//! 烧录请求参数解析、校验与 4 KiB 扇区切片。

use std::{
    fs::File,
    net::Ipv4Addr,
    path::PathBuf,
};

use croft_cortex_m3_debug::{JlinkSelector, TargetSpec};

use crate::{
    DownloadError,
    chip::{ChipConfig, lookup_chip},
    nor::{MAX_3BYTE_END_ADDR, SECTOR_SIZE},
};

pub const DEFAULT_CHIP: &str = "n20";
pub const DEFAULT_GDB_SERVER: &str = "127.0.0.1:2331";
/// 烧录器 USB 模式未显式指定 `--swd-speed` 时的默认目标 SWD 速率（kHz）。
/// 首连始终按 1000 kHz 完成 DPIDR/CPUID 识别，随后按探针 `GET_SPEEDS` 上限自动安全裁剪提速并二次校验。
pub const DEFAULT_FLASH_SWD_SPEED_KHZ: u16 = 4_000;

/// 合法的 GDB Server TCP 地址（仅 IPv4 或主机名，禁止 IPv6）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdbServerAddr {
    pub host: String,
    pub port: u16,
}

impl GdbServerAddr {
    pub fn as_socket_str(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// 原始连接参数输入（尚未注入默认 TCP 地址，先做互斥与合法性规范化）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionInput {
    pub gdb_server: Option<String>,
    pub jlink: bool,
    pub jlink_index: Option<usize>,
    pub jlink_serial: Option<String>,
    pub jlink_port: Option<String>,
    pub swd_speed_khz: Option<u32>,
    pub swd_ap: Option<u8>,
    pub expect_jlink_serial: Option<String>,
    pub expect_snapshot: Option<String>,
}

impl ConnectionInput {
    /// 校验连接参数互斥关系并规范化为 `TargetConnection`（不触碰任何硬件）。
    pub fn normalize(self) -> Result<TargetConnection, DownloadError> {
        let has_explicit_tcp = self.gdb_server.is_some();
        let has_usb_selector = self.jlink
            || self.jlink_index.is_some()
            || self.jlink_serial.is_some()
            || self.jlink_port.is_some();
        let has_usb_aux = self.swd_speed_khz.is_some()
            || self.swd_ap.is_some()
            || self.expect_jlink_serial.is_some()
            || self.expect_snapshot.is_some();

        if has_explicit_tcp && (has_usb_selector || has_usb_aux) {
            return Err(DownloadError::InvalidArg(
                "--gdb-server 与 J-Link USB 参数（--jlink / --jlink-index / --jlink-serial / --jlink-port / --swd-speed / --swd-ap / --expect-*）互斥"
                    .into(),
            ));
        }

        if !has_usb_selector && has_usb_aux {
            return Err(DownloadError::InvalidArg(
                "--swd-speed / --swd-ap / --expect-jlink-serial / --expect-snapshot 必须与 --jlink / --jlink-index / --jlink-serial / --jlink-port 一起使用"
                    .into(),
            ));
        }

        if has_usb_selector {
            let specific_count = u8::from(self.jlink_index.is_some())
                + u8::from(self.jlink_serial.is_some())
                + u8::from(self.jlink_port.is_some());
            if specific_count > 1 {
                return Err(DownloadError::InvalidArg(
                    "--jlink-index / --jlink-serial / --jlink-port 互斥，最多只能指定其中一个"
                        .into(),
                ));
            }

            let selector = if let Some(idx) = self.jlink_index {
                JlinkSelector::Index(idx)
            } else if let Some(sn) = self.jlink_serial {
                if sn.trim().is_empty() {
                    return Err(DownloadError::InvalidArg(
                        "--jlink-serial 不能为空字符串".into(),
                    ));
                }
                JlinkSelector::Serial(sn)
            } else if let Some(port) = self.jlink_port {
                let port = port.trim().to_string();
                if port.is_empty() {
                    return Err(DownloadError::InvalidArg(
                        "--jlink-port 不能为空字符串".into(),
                    ));
                }
                JlinkSelector::PortPath(port)
            } else {
                JlinkSelector::Auto
            };

            let speed_khz = match self.swd_speed_khz {
                Some(raw) => TargetSpec::validate_swd_speed_khz(raw)
                    .map_err(|e| DownloadError::InvalidArg(e.message))?,
                None => DEFAULT_FLASH_SWD_SPEED_KHZ,
            };

            let expect_serial = match self.expect_jlink_serial {
                Some(s) => {
                    if s.trim().is_empty() {
                        return Err(DownloadError::InvalidArg(
                            "--expect-jlink-serial 不能为空字符串".into(),
                        ));
                    }
                    Some(s)
                }
                None => None,
            };
            let expect_snapshot = match self.expect_snapshot {
                Some(s) => {
                    let s = s.trim().to_string();
                    if s.is_empty() {
                        return Err(DownloadError::InvalidArg(
                            "--expect-snapshot 不能为空字符串".into(),
                        ));
                    }
                    Some(s)
                }
                None => None,
            };

            return Ok(TargetConnection::JlinkUsb {
                selector,
                speed_khz,
                ap_sel: self.swd_ap,
                expect_serial,
                expect_snapshot,
            });
        }

        // 未传任何连接参数时延迟注入旧默认 127.0.0.1:2331，避免旧脚本误触本地 USB 板
        let server_str = self.gdb_server.as_deref().unwrap_or(DEFAULT_GDB_SERVER);
        let addr = parse_gdb_server(server_str)?;
        Ok(TargetConnection::GdbServer(addr))
    }
}

/// 规范化后的目标连接方式（TCP GDB Server 或 J-Link USB SWD）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetConnection {
    GdbServer(GdbServerAddr),
    JlinkUsb {
        selector: JlinkSelector,
        speed_khz: u16,
        ap_sel: Option<u8>,
        expect_serial: Option<String>,
        expect_snapshot: Option<String>,
    },
}

impl TargetConnection {
    pub fn to_target_spec(&self) -> TargetSpec {
        match self {
            Self::GdbServer(addr) => TargetSpec::GdbServer {
                addr: addr.as_socket_str(),
            },
            Self::JlinkUsb {
                selector,
                speed_khz,
                ap_sel,
                expect_serial,
                expect_snapshot,
            } => TargetSpec::JlinkUsb {
                selector: selector.clone(),
                speed_khz: *speed_khz,
                ap_sel: *ap_sel,
                expect_serial: expect_serial.clone(),
                expect_snapshot: expect_snapshot.clone(),
            },
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::GdbServer(addr) => addr.as_socket_str(),
            Self::JlinkUsb {
                selector,
                speed_khz,
                ap_sel,
                ..
            } => match ap_sel {
                Some(ap) => format!("jlink-usb({selector}, {speed_khz}kHz, ap={ap})"),
                None => format!("jlink-usb({selector}, {speed_khz}kHz)"),
            },
        }
    }

    pub fn is_usb(&self) -> bool {
        matches!(self, Self::JlinkUsb { .. })
    }
}

/// 与传输方式解耦的纯业务操作参数。
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub bin_path: Option<PathBuf>,
    pub dump_path: Option<PathBuf>,
    pub flash_addr: u64,
    pub bin_offset: u64,
    pub size: Option<u64>,
    pub chip: String,
    pub controller: FlashController,
    pub bus_width: BusWidthMode,
    pub fixed_apb_25mhz: bool,
    pub enable_uart: bool,
    pub ssi_base: Option<u32>,
    pub sfc_reg_base: Option<u32>,
    pub sfc_mem_base: Option<u32>,
    pub unlock: bool,
    pub lock: Option<LockRequest>,
    pub relock: bool,
}

/// 支持 TCP 与 J-Link USB 双后端的通用烧录/导出请求。
#[derive(Debug, Clone)]
pub struct TargetDownloadRequest {
    pub connection: TargetConnection,
    pub options: DownloadOptions,
}

impl TargetDownloadRequest {
    pub fn prepare(self) -> Result<TargetDownloadPlan, DownloadError> {
        let prepared = prepare_options(self.options)?;
        Ok(TargetDownloadPlan {
            write: prepared.write,
            dump: prepared.dump,
            chip: prepared.chip,
            controller: prepared.controller,
            bus_width: prepared.bus_width,
            fixed_apb_25mhz: prepared.fixed_apb_25mhz,
            enable_uart: prepared.enable_uart,
            unlock: prepared.unlock,
            lock: prepared.lock,
            relock: prepared.relock,
            connection: self.connection,
        })
    }
}

/// 目标 Flash 控制器类型（默认 SSI；指定 `--sfc` 时走 SFC 控制器）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlashController {
    #[default]
    Ssi,
    Sfc,
}

impl std::fmt::Display for FlashController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ssi => f.write_str("ssi"),
            Self::Sfc => f.write_str("sfc"),
        }
    }
}

/// SPI 总线线宽选择策略（默认 `Auto`：自动按 4 线 -> 2 线 -> 1 线探测降级；也可强制指定）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BusWidthMode {
    #[default]
    Auto,
    Quad4Line,
    Dual2Line,
    Single1Line,
}

impl std::fmt::Display for BusWidthMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Quad4Line => f.write_str("4line"),
            Self::Dual2Line => f.write_str("2line"),
            Self::Single1Line => f.write_str("1line"),
        }
    }
}

/// 写保护加锁区间请求（`--lock-offset` 默认 `0`，`--lock-size` 必须大于 `0`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockRequest {
    pub offset: u64,
    pub size: u64,
}

/// CLI 与 Croft 共用的烧录、导出与写保护请求参数。
#[derive(Debug, Clone)]
pub struct DownloadRequest {
    /// 可选原始二进制镜像文件；若仅执行 `--dump-flash`、`--unlock` 或 `--lock-size` 可省略。
    pub bin_path: Option<PathBuf>,
    /// `--dump-flash`：只读读取目标 Flash 内容并保存到指定文件路径（与 `--bin`/`--unlock`/`--lock-size`/`--relock` 互斥）。
    pub dump_path: Option<PathBuf>,
    pub flash_addr: u64,
    pub bin_offset: u64,
    pub size: Option<u64>,
    pub chip: String,
    /// 目标 Flash 控制器类型（默认 SSI，传 `--sfc` 时为 SFC）。
    pub controller: FlashController,
    /// 总线线宽模式（默认 Auto：4线 -> 2线 -> 1线；可强制 `--4line` / `--2line` / `--1line`）。
    pub bus_width: BusWidthMode,
    /// `--25mhz`：目标无 SYSCTL 模块、无法修改时钟，固定 APB 为 25 MHz 并跳过全部 SYSCTL 寄存器访问。
    pub fixed_apb_25mhz: bool,
    /// `--uart`：显式启用板端串口初始化与状态输出（默认关闭，不访问 UART 寄存器）。
    pub enable_uart: bool,
    /// 可选显式覆盖芯片默认的 SSI 基址（仅 SSI 模式有效，须非零且 4 字节对齐）。
    pub ssi_base: Option<u32>,
    /// 可选显式覆盖芯片默认的 SFC 寄存器基址（仅 SFC 模式有效，须非零且 4 字节对齐）。
    pub sfc_reg_base: Option<u32>,
    /// 可选显式覆盖芯片默认的 SFC 映射内存基址（仅 SFC 模式有效，须非零且 4 字节对齐）。
    pub sfc_mem_base: Option<u32>,
    /// `--unlock`：无条件移除目标 Flash 写保护（烧录前执行，也可独立执行）。
    pub unlock: bool,
    /// `--lock-size` / `--lock-offset`：按型号求最小覆盖区并加锁（烧录后执行，也可独立执行）。
    pub lock: Option<LockRequest>,
    /// `--relock`：先记住当前写保护配置 -> unlock -> 写数据校验 -> 按原配置恢复加锁。
    pub relock: bool,
    pub gdb_server: String,
}

impl DownloadRequest {
    /// 打开并校验输入/输出文件、地址区间、写保护参数、芯片配置、外设基址与 GDB Server 地址，
    /// 生成就绪可执行的 `DownloadPlan`（保留旧 TCP API 兼容）。
    pub fn prepare(self) -> Result<DownloadPlan, DownloadError> {
        let gdb_server = parse_gdb_server(&self.gdb_server)?;
        let options = DownloadOptions {
            bin_path: self.bin_path,
            dump_path: self.dump_path,
            flash_addr: self.flash_addr,
            bin_offset: self.bin_offset,
            size: self.size,
            chip: self.chip,
            controller: self.controller,
            bus_width: self.bus_width,
            fixed_apb_25mhz: self.fixed_apb_25mhz,
            enable_uart: self.enable_uart,
            ssi_base: self.ssi_base,
            sfc_reg_base: self.sfc_reg_base,
            sfc_mem_base: self.sfc_mem_base,
            unlock: self.unlock,
            lock: self.lock,
            relock: self.relock,
        };
        let prepared = prepare_options(options)?;
        Ok(DownloadPlan {
            write: prepared.write,
            dump: prepared.dump,
            chip: prepared.chip,
            controller: prepared.controller,
            bus_width: prepared.bus_width,
            fixed_apb_25mhz: prepared.fixed_apb_25mhz,
            enable_uart: prepared.enable_uart,
            unlock: prepared.unlock,
            lock: prepared.lock,
            relock: prepared.relock,
            gdb_server,
        })
    }
}

struct PreparedOptions {
    write: Option<WritePlan>,
    dump: Option<DumpPlan>,
    chip: ChipConfig,
    controller: FlashController,
    bus_width: BusWidthMode,
    fixed_apb_25mhz: bool,
    enable_uart: bool,
    unlock: bool,
    lock: Option<LockRequest>,
    relock: bool,
}

fn prepare_options(opts: DownloadOptions) -> Result<PreparedOptions, DownloadError> {
    if opts.dump_path.is_some() {
        if opts.bin_path.is_some() || opts.unlock || opts.lock.is_some() || opts.relock {
            return Err(DownloadError::InvalidArg(
                "--dump-flash 为只读导出模式，不能与 --bin / --unlock / --lock-size / --relock 同时指定"
                    .into(),
            ));
        }
        if opts.bin_offset != 0 {
            return Err(DownloadError::InvalidArg(
                "--dump-flash 模式不支持 --bin-offset".into(),
            ));
        }
    }
    if opts.relock {
        if opts.bin_path.is_none() {
            return Err(DownloadError::InvalidArg(
                "--relock 必须与 --bin 一起使用（记住原锁 -> 解锁 -> 烧录 -> 恢复原锁）"
                    .into(),
            ));
        }
        if opts.lock.is_some() {
            return Err(DownloadError::InvalidArg(
                "--relock 与 --lock-size / --lock-offset 不能同时指定".into(),
            ));
        }
    }
    if opts.bin_path.is_none() && opts.dump_path.is_none() && !opts.unlock && opts.lock.is_none() {
        return Err(DownloadError::InvalidArg(
            "至少需要指定 --bin、--dump-flash、--unlock 或 --lock-size 之一".into(),
        ));
    }
    if opts.bin_path.is_none()
        && opts.dump_path.is_none()
        && (opts.bin_offset != 0 || opts.size.is_some() || opts.flash_addr != 0)
    {
        return Err(DownloadError::InvalidArg(
            "未指定 --bin 或 --dump-flash 时不能传递 --flash-addr / --bin-offset / --size".into(),
        ));
    }

    if let Some(lock) = opts.lock {
        if lock.size == 0 {
            return Err(DownloadError::InvalidArg("--lock-size 不能为 0".into()));
        }
        let lock_end = lock
            .offset
            .checked_add(lock.size)
            .ok_or_else(|| DownloadError::InvalidArg("lock-offset + lock-size 溢出".into()))?;
        if lock_end > MAX_3BYTE_END_ADDR {
            return Err(DownloadError::InvalidArg(format!(
                "写保护区间 [{:#x}..{lock_end:#x}) 超出三字节地址上限 {MAX_3BYTE_END_ADDR:#x}",
                lock.offset
            )));
        }
    }

    let mut chip = lookup_chip(&opts.chip)?;
    if opts.fixed_apb_25mhz {
        chip = chip.with_fixed_25mhz_no_sysctl();
    }
    match opts.controller {
        FlashController::Ssi => {
            if opts.sfc_reg_base.is_some() || opts.sfc_mem_base.is_some() {
                return Err(DownloadError::InvalidArg(
                    "--sfc-reg-base / --sfc-mem-base 仅在指定 --sfc 时有效".into(),
                ));
            }
            if let Some(override_base) = opts.ssi_base {
                validate_aligned_base("ssi-base", override_base)?;
                chip = chip.with_ssi_base(override_base);
            }
        }
        FlashController::Sfc => {
            if opts.ssi_base.is_some() {
                return Err(DownloadError::InvalidArg(
                    "--ssi-base 与 --sfc 不能同时指定".into(),
                ));
            }
            if let Some(reg_base) = opts.sfc_reg_base {
                validate_aligned_base("sfc-reg-base", reg_base)?;
            }
            if let Some(mem_base) = opts.sfc_mem_base {
                validate_aligned_base("sfc-mem-base", mem_base)?;
            }
            chip = chip.with_sfc_bases(opts.sfc_reg_base, opts.sfc_mem_base);
            if chip.sfc_reg_base.is_none() || chip.sfc_mem_base.is_none() {
                return Err(DownloadError::InvalidArg(format!(
                    "芯片 {} 未配置 SFC 控制器基址，请显式传入 --sfc-reg-base 与 --sfc-mem-base",
                    chip.name
                )));
            }
        }
    }

    let write = if let Some(bin_path) = opts.bin_path {
        let file = File::open(&bin_path).map_err(|e| {
            DownloadError::InvalidArg(format!(
                "无法打开 BIN 文件 \"{}\": {e}",
                bin_path.display()
            ))
        })?;
        let metadata = file.metadata().map_err(|e| {
            DownloadError::InvalidArg(format!(
                "无法读取 BIN 文件元信息 \"{}\": {e}",
                bin_path.display()
            ))
        })?;
        if !metadata.is_file() {
            return Err(DownloadError::InvalidArg(format!(
                "\"{}\" 不是普通文件",
                bin_path.display()
            )));
        }
        let file_len = metadata.len();

        if opts.bin_offset > file_len {
            return Err(DownloadError::InvalidArg(format!(
                "bin-offset ({}) 超出文件长度 ({file_len})",
                opts.bin_offset
            )));
        }

        let size = match opts.size {
            Some(s) => s,
            None => file_len - opts.bin_offset,
        };
        if size == 0 {
            return Err(DownloadError::InvalidArg("写入字节数不能为 0（空区间）".into()));
        }

        let file_end = opts
            .bin_offset
            .checked_add(size)
            .ok_or_else(|| DownloadError::InvalidArg("bin-offset + size 溢出".into()))?;
        if file_end > file_len {
            return Err(DownloadError::InvalidArg(format!(
                "源区间 [{}..{file_end}) 超出文件长度 ({file_len})",
                opts.bin_offset
            )));
        }

        let flash_end = opts
            .flash_addr
            .checked_add(size)
            .ok_or_else(|| DownloadError::InvalidArg("flash-addr + size 溢出".into()))?;
        if flash_end > MAX_3BYTE_END_ADDR {
            return Err(DownloadError::InvalidArg(format!(
                "目标 Flash 区间 [{:#x}..{flash_end:#x}) 超出三字节地址上限 {MAX_3BYTE_END_ADDR:#x}",
                opts.flash_addr
            )));
        }

        if (chip.esram_size as u64) < SECTOR_SIZE {
            return Err(DownloadError::InvalidArg(format!(
                "芯片 {} eSRAM 容量 ({}) 小于单个 4 KiB 扇区",
                chip.name, chip.esram_size
            )));
        }

        let sectors =
            build_sector_ops(opts.bin_offset, opts.flash_addr, size, chip.sector_buf_base())?;
        let last_sector_end = sectors
            .last()
            .map(|s| s.sector_base as u64 + SECTOR_SIZE)
            .unwrap_or(0);
        if last_sector_end > MAX_3BYTE_END_ADDR {
            return Err(DownloadError::InvalidArg(format!(
                "目标覆盖扇区末尾 {last_sector_end:#x} 超出三字节地址上限 {MAX_3BYTE_END_ADDR:#x}"
            )));
        }
        if opts.controller == FlashController::Sfc {
            let mem_base = chip.sfc_mem_base.expect("validated above") as u64;
            if mem_base
                .checked_add(last_sector_end)
                .is_none_or(|end| end > (1u64 << 32))
            {
                return Err(DownloadError::InvalidArg(format!(
                    "SFC 映射区间 [{mem_base:#x} + {last_sector_end:#x}) 超出 32 位地址空间"
                )));
            }
        }

        Some(WritePlan {
            bin_path,
            file,
            bin_offset: opts.bin_offset,
            flash_addr: opts.flash_addr,
            size,
            sectors,
            last_sector_end,
        })
    } else {
        None
    };

    let dump = if let Some(out_path) = opts.dump_path {
        if out_path.as_os_str().is_empty() {
            return Err(DownloadError::InvalidArg("--dump-flash 输出路径不能为空".into()));
        }
        if out_path.is_dir() {
            return Err(DownloadError::InvalidArg(format!(
                "--dump-flash 目标路径 \"{}\" 是目录而不是文件",
                out_path.display()
            )));
        }
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
            && parent.exists()
            && !parent.is_dir()
        {
            return Err(DownloadError::InvalidArg(format!(
                "--dump-flash 父路径 \"{}\" 不是目录",
                parent.display()
            )));
        }
        if opts.flash_addr >= MAX_3BYTE_END_ADDR {
            return Err(DownloadError::InvalidArg(format!(
                "读取起始地址 {:#x} 超出三字节地址上限 {MAX_3BYTE_END_ADDR:#x}",
                opts.flash_addr
            )));
        }
        let requested_size = match opts.size {
            None | Some(0) => None,
            Some(s) => {
                let flash_end = opts
                    .flash_addr
                    .checked_add(s)
                    .ok_or_else(|| DownloadError::InvalidArg("flash-addr + size 溢出".into()))?;
                if flash_end > MAX_3BYTE_END_ADDR {
                    return Err(DownloadError::InvalidArg(format!(
                        "目标 Flash 区间 [{:#x}..{flash_end:#x}) 超出三字节地址上限 {MAX_3BYTE_END_ADDR:#x}",
                        opts.flash_addr
                    )));
                }
                if opts.controller == FlashController::Sfc {
                    let mem_base = chip.sfc_mem_base.expect("validated above") as u64;
                    if mem_base
                        .checked_add(flash_end)
                        .is_none_or(|end| end > (1u64 << 32))
                    {
                        return Err(DownloadError::InvalidArg(format!(
                            "SFC 映射区间 [{mem_base:#x} + {flash_end:#x}) 超出 32 位地址空间"
                        )));
                    }
                }
                Some(s)
            }
        };
        Some(DumpPlan {
            out_path,
            flash_addr: opts.flash_addr,
            requested_size,
        })
    } else {
        None
    };

    Ok(PreparedOptions {
        write,
        dump,
        chip,
        controller: opts.controller,
        bus_width: opts.bus_width,
        fixed_apb_25mhz: opts.fixed_apb_25mhz,
        enable_uart: opts.enable_uart,
        unlock: opts.unlock,
        lock: opts.lock,
        relock: opts.relock,
    })
}

/// 只读导出 Flash 内容子计划（当指定 `--dump-flash` 时存在）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpPlan {
    pub out_path: PathBuf,
    pub flash_addr: u64,
    /// `None` 表示读取从 `flash_addr` 到整片 Flash 末尾（对应省略 `--size` 或 `--size=0`）。
    pub requested_size: Option<u64>,
}

/// 烧录写数据子计划（当指定 `--bin` 时存在）。
pub struct WritePlan {
    pub bin_path: PathBuf,
    pub file: File,
    pub bin_offset: u64,
    pub flash_addr: u64,
    pub size: u64,
    pub sectors: Vec<SectorOp>,
    pub last_sector_end: u64,
}

/// 单个 4 KiB 扇区的切片操作描述符（与设计稿第 3.5 节公式一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectorOp {
    /// 1-based 扇区序号。
    pub index: usize,
    pub total_sectors: usize,
    /// 本轮 BIN 读取起始偏移。
    pub file_pos: u64,
    /// 本轮写入的首个 Flash 字节地址。
    pub flash_pos: u32,
    /// 对齐后的 4 KiB Flash 扇区基址。
    pub sector_base: u32,
    /// 扇区内起始偏移（`0..4096`）。
    pub sector_offset: usize,
    /// 本轮取自 BIN 的字节数（`1..=4096`）。
    pub patch_len: usize,
    /// 本轮 BIN 数据写入 eSRAM 的起始地址（`esram_base + sector_offset`）。
    pub esram_patch_addr: u32,
}

impl SectorOp {
    /// 是否覆盖完整 4 KiB 扇区（无需预读原 Flash）。
    pub const fn is_full_sector(&self) -> bool {
        self.patch_len == SECTOR_SIZE as usize
    }
}

/// 经过完整前置校验、就绪可执行的烧录、导出与写保护计划（旧 TCP 专用结构）。
pub struct DownloadPlan {
    pub write: Option<WritePlan>,
    pub dump: Option<DumpPlan>,
    pub chip: ChipConfig,
    pub controller: FlashController,
    pub bus_width: BusWidthMode,
    pub fixed_apb_25mhz: bool,
    pub enable_uart: bool,
    pub unlock: bool,
    pub lock: Option<LockRequest>,
    pub relock: bool,
    pub gdb_server: GdbServerAddr,
}

impl DownloadPlan {
    pub fn into_target_plan(self) -> TargetDownloadPlan {
        TargetDownloadPlan {
            write: self.write,
            dump: self.dump,
            chip: self.chip,
            controller: self.controller,
            bus_width: self.bus_width,
            fixed_apb_25mhz: self.fixed_apb_25mhz,
            enable_uart: self.enable_uart,
            unlock: self.unlock,
            lock: self.lock,
            relock: self.relock,
            connection: TargetConnection::GdbServer(self.gdb_server),
        }
    }
}

/// 经过完整前置校验、就绪可执行的双后端（TCP / J-Link USB）通用计划。
pub struct TargetDownloadPlan {
    pub write: Option<WritePlan>,
    pub dump: Option<DumpPlan>,
    pub chip: ChipConfig,
    pub controller: FlashController,
    pub bus_width: BusWidthMode,
    pub fixed_apb_25mhz: bool,
    pub enable_uart: bool,
    pub unlock: bool,
    pub lock: Option<LockRequest>,
    pub relock: bool,
    pub connection: TargetConnection,
}

/// 按设计稿第 3.5 节规则将 `[flash_addr, flash_addr + total)` 切分为 4 KiB 扇区轮次。
pub fn build_sector_ops(
    bin_offset: u64,
    flash_addr: u64,
    total: u64,
    esram_base: u32,
) -> Result<Vec<SectorOp>, DownloadError> {
    if total == 0 {
        return Err(DownloadError::InvalidArg("写入字节数不能为 0".into()));
    }
    let mut ops = Vec::new();
    let mut done = 0u64;
    while done < total {
        let file_pos = bin_offset
            .checked_add(done)
            .ok_or_else(|| DownloadError::InvalidArg("file_pos 溢出".into()))?;
        let flash_pos = flash_addr
            .checked_add(done)
            .ok_or_else(|| DownloadError::InvalidArg("flash_pos 溢出".into()))?;
        let sector_offset = (flash_pos % SECTOR_SIZE) as usize;
        let sector_base = flash_pos - (sector_offset as u64);
        let n = (total - done).min(SECTOR_SIZE - (sector_offset as u64)) as usize;
        let esram_patch_addr = esram_base
            .checked_add(sector_offset as u32)
            .ok_or_else(|| DownloadError::InvalidArg("eSRAM 偏移溢出".into()))?;

        ops.push(SectorOp {
            index: ops.len() + 1,
            total_sectors: 0,
            file_pos,
            flash_pos: u32::try_from(flash_pos)
                .map_err(|_| DownloadError::InvalidArg("flash_pos 超出 32 位范围".into()))?,
            sector_base: u32::try_from(sector_base)
                .map_err(|_| DownloadError::InvalidArg("sector_base 超出 32 位范围".into()))?,
            sector_offset,
            patch_len: n,
            esram_patch_addr,
        });
        done += n as u64;
    }
    let count = ops.len();
    for op in &mut ops {
        op.total_sectors = count;
    }
    Ok(ops)
}

/// 解析非负地址或大小：
/// - `0x` / `0X` 十六进制（末尾 `B` 视作十六进制数字，不作单位）
/// - 十进制无后缀
/// - 十进制后接不区分大小写的 `B` / `byte` / `bytes`、`K` / `KB`、`M` / `MB`
/// 拒绝负数、小数、未知单位、空字符串和 `u64` 溢出。
pub fn parse_size_or_addr(raw: &str) -> Result<u64, DownloadError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(DownloadError::InvalidArg("数值不能为空".into()));
    }
    if s.starts_with('-') || s.starts_with('+') {
        return Err(DownloadError::InvalidArg(format!(
            "不接受带正负号的数值: \"{raw}\""
        )));
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        let hex = hex.trim();
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(DownloadError::InvalidArg(format!(
                "非法十六进制数值: \"{raw}\""
            )));
        }
        return u64::from_str_radix(hex, 16)
            .map_err(|_| DownloadError::InvalidArg(format!("十六进制数值溢出: \"{raw}\"")));
    }

    let split_idx = s
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(s.len());
    let (digits, suffix) = s.split_at(split_idx);
    if digits.is_empty() {
        return Err(DownloadError::InvalidArg(format!("非法数值: \"{raw}\"")));
    }

    let mul: u64 = match suffix.to_ascii_lowercase().as_str() {
        "" | "b" | "byte" | "bytes" => 1,
        "k" | "kb" => 1024,
        "m" | "mb" => 1024 * 1024,
        other => {
            return Err(DownloadError::InvalidArg(format!(
                "未知单位或非法后缀 \"{other}\"（来自 \"{raw}\"；仅支持 B/byte/bytes/K/KB/M/MB 或 0x 十六进制）"
            )));
        }
    };

    let base = digits
        .parse::<u64>()
        .map_err(|_| DownloadError::InvalidArg(format!("十进制数值溢出: \"{raw}\"")))?;
    base.checked_mul(mul)
        .ok_or_else(|| DownloadError::InvalidArg(format!("带单位数值乘法溢出: \"{raw}\"")))
}

/// 解析外设基址（`--ssi-base` / `--sfc-reg-base` / `--sfc-mem-base`）：
/// 仅接受无符号 32 位 `0x` 十六进制或十进制，不接受单位后缀，拒绝 `0` 和未按 4 字节对齐的地址。
pub fn parse_aligned_base(name: &str, raw: &str) -> Result<u32, DownloadError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(DownloadError::InvalidArg(format!("{name} 不能为空")));
    }
    if s.starts_with('-') || s.starts_with('+') {
        return Err(DownloadError::InvalidArg(format!(
            "非法 {name}: \"{raw}\""
        )));
    }
    let val = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(DownloadError::InvalidArg(format!(
                "非法十六进制 {name}: \"{raw}\""
            )));
        }
        u32::from_str_radix(hex, 16)
            .map_err(|_| DownloadError::InvalidArg(format!("{name} 超出 32 位范围: \"{raw}\"")))?
    } else {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DownloadError::InvalidArg(format!(
                "{name} 仅支持十进制或 0x 十六进制（不接受单位后缀）: \"{raw}\""
            )));
        }
        s.parse::<u32>()
            .map_err(|_| DownloadError::InvalidArg(format!("{name} 超出 32 位范围: \"{raw}\"")))?
    };
    validate_aligned_base(name, val)?;
    Ok(val)
}

/// 解析 `--ssi-base`（兼容原有接口名）。
pub fn parse_ssi_base(raw: &str) -> Result<u32, DownloadError> {
    parse_aligned_base("ssi-base", raw)
}

pub fn validate_aligned_base(name: &str, addr: u32) -> Result<(), DownloadError> {
    if addr == 0 {
        return Err(DownloadError::InvalidArg(format!("{name} 不能为 0")));
    }
    if !addr.is_multiple_of(4) {
        return Err(DownloadError::InvalidArg(format!(
            "{name} 必须按 4 字节对齐: {addr:#010x}"
        )));
    }
    Ok(())
}

pub fn validate_ssi_base(addr: u32) -> Result<(), DownloadError> {
    validate_aligned_base("ssi-base", addr)
}

/// 解析 `gdb-server`（仅允许 IPv4 或主机名 + `:端口`，端口 `1..=65535`，拒绝 IPv6）。
pub fn parse_gdb_server(raw: &str) -> Result<GdbServerAddr, DownloadError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(DownloadError::InvalidArg("gdb-server 不能为空".into()));
    }
    if s.contains('[') || s.contains(']') {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 不支持 IPv6 地址: \"{raw}\""
        )));
    }
    let Some((host, port_str)) = s.split_once(':') else {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 必须为 主机:端口 格式: \"{raw}\""
        )));
    };
    // 存在第二个冒号说明是裸 IPv6 或非法格式
    if port_str.contains(':') {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 不支持 IPv6 或多冒号地址: \"{raw}\""
        )));
    }
    let host = host.trim();
    if host.is_empty() {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 缺少主机名或 IPv4 地址: \"{raw}\""
        )));
    }
    // 校验主机名字符集（合法 IPv4 或域名/主机名）
    if host.parse::<Ipv4Addr>().is_err() {
        let valid_hostname = !host.starts_with('-')
            && !host.ends_with('-')
            && !host.starts_with('.')
            && !host.ends_with('.')
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
        if !valid_hostname {
            return Err(DownloadError::InvalidArg(format!(
                "gdb-server 主机名非法: \"{host}\""
            )));
        }
    }
    let port_str = port_str.trim();
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 端口非法: \"{raw}\""
        )));
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| DownloadError::InvalidArg(format!("gdb-server 端口超出范围 1..65535: \"{raw}\"")))?;
    if port == 0 {
        return Err(DownloadError::InvalidArg(format!(
            "gdb-server 端口不能为 0: \"{raw}\""
        )));
    }

    Ok(GdbServerAddr {
        host: host.to_string(),
        port,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_or_addr_units_and_hex() {
        assert_eq!(parse_size_or_addr("0").unwrap(), 0);
        assert_eq!(parse_size_or_addr("100").unwrap(), 100);
        assert_eq!(parse_size_or_addr("100B").unwrap(), 100);
        assert_eq!(parse_size_or_addr("100byte").unwrap(), 100);
        assert_eq!(parse_size_or_addr("100Bytes").unwrap(), 100);
        assert_eq!(parse_size_or_addr("10K").unwrap(), 10 * 1024);
        assert_eq!(parse_size_or_addr("100kb").unwrap(), 100 * 1024);
        assert_eq!(parse_size_or_addr("1M").unwrap(), 1024 * 1024);
        assert_eq!(parse_size_or_addr("2mb").unwrap(), 2 * 1024 * 1024);
        assert_eq!(parse_size_or_addr("0x10000").unwrap(), 0x10000);
        // 十六进制末尾 B 必须按十六进制数字解析
        assert_eq!(parse_size_or_addr("0x10B").unwrap(), 267);
        assert_eq!(parse_size_or_addr("0X10b").unwrap(), 267);

        for bad in ["", "-1", "+1", "1.5K", "10G", "0x", "0x10K", "abc", "999999999999999999999M"] {
            assert!(parse_size_or_addr(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn parse_ssi_base_validation() {
        assert_eq!(parse_ssi_base("0x30006000").unwrap(), 0x3000_6000);
        assert_eq!(parse_ssi_base("0x40010000").unwrap(), 0x4001_0000);
        assert_eq!(parse_ssi_base("805330944").unwrap(), 0x3000_6000);
        for bad in ["", "0", "0x0", "0x30006001", "0x30006002", "10K", "-4", "0x100000000"] {
            assert!(parse_ssi_base(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn parse_gdb_server_ipv4_hostname_and_reject_ipv6() {
        let a = parse_gdb_server("192.168.70.53:2331").unwrap();
        assert_eq!(a.host, "192.168.70.53");
        assert_eq!(a.port, 2331);
        let b = parse_gdb_server("localhost:3333").unwrap();
        assert_eq!(b.host, "localhost");
        assert_eq!(b.port, 3333);

        for bad in [
            "",
            "127.0.0.1",
            "127.0.0.1:0",
            "127.0.0.1:70000",
            "[::1]:2331",
            "::1:2331",
            ":2331",
        ] {
            assert!(parse_gdb_server(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn sector_ops_three_sector_example_and_1m_aligned() {
        // 设计稿第 3.5 节示例：bin-offset=10K, size=4106, flash-addr=0x10FFE -> 2 + 4096 + 8
        let ops = build_sector_ops(10 * 1024, 0x10FFE, 4106, 0x2000_0000).unwrap();
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0].sector_base, 0x10000);
        assert_eq!(ops[0].sector_offset, 0x0FFE);
        assert_eq!(ops[0].patch_len, 2);
        assert!(!ops[0].is_full_sector());
        assert_eq!(ops[0].esram_patch_addr, 0x2000_0FFE);

        assert_eq!(ops[1].sector_base, 0x11000);
        assert_eq!(ops[1].sector_offset, 0);
        assert_eq!(ops[1].patch_len, 4096);
        assert!(ops[1].is_full_sector());
        assert_eq!(ops[1].esram_patch_addr, 0x2000_0000);

        assert_eq!(ops[2].sector_base, 0x12000);
        assert_eq!(ops[2].sector_offset, 0);
        assert_eq!(ops[2].patch_len, 8);
        assert!(!ops[2].is_full_sector());
        assert_eq!(ops[2].esram_patch_addr, 0x2000_0000);

        // 1 MiB 对齐写入 -> 恰好 256 个整扇区，均复用同一 4 KiB 基址
        let ops_1m = build_sector_ops(10 * 1024, 0x10000, 1024 * 1024, 0x2000_0000).unwrap();
        assert_eq!(ops_1m.len(), 256);
        assert!(ops_1m.iter().all(|o| o.is_full_sector() && o.esram_patch_addr == 0x2000_0000));
    }

    #[test]
    fn sfc_request_conflicts_overrides_and_model_lookup() {
        let model = crate::nor::lookup_model(0xC86515).expect("GD25WQ16E");
        assert_eq!(model.name, "GigaDevice GD25WQ16E");
        assert_eq!(model.capacity_bytes, 2 * 1024 * 1024);

        let tmp = std::env::temp_dir().join("ssi_flash_sfc_unit_test.bin");
        std::fs::write(&tmp, [0xABu8; 64]).unwrap();

        // --sfc 与 --ssi-base 冲突
        let conflict = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: Some(16),
            chip: "n20".into(),
            controller: FlashController::Sfc,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: Some(0x3000_6000),
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: false,
            lock: None,
            relock: false,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        assert!(conflict.prepare().is_err());

        // 未启用 --sfc 时传 --sfc-reg-base 报错
        let sfc_arg_without_flag = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: Some(16),
            chip: "n20".into(),
            controller: FlashController::Ssi,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: Some(0x1004_1000),
            sfc_mem_base: None,
            unlock: false,
            lock: None,
            relock: false,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        assert!(sfc_arg_without_flag.prepare().is_err());

        // 正常 --sfc + 自定义覆盖基址
        let ok = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0x1000,
            bin_offset: 0,
            size: Some(32),
            chip: "n20".into(),
            controller: FlashController::Sfc,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: Some(0x1005_0000),
            sfc_mem_base: Some(0x2A00_0000),
            unlock: false,
            lock: None,
            relock: false,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        let plan = ok.prepare().unwrap();
        assert_eq!(plan.controller, FlashController::Sfc);
        assert_eq!(plan.chip.sfc_reg_base, Some(0x1005_0000));
        assert_eq!(plan.chip.sfc_mem_base, Some(0x2A00_0000));

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn relock_request_validation() {
        let tmp = std::env::temp_dir().join("ssi_flash_relock_unit_test.bin");
        std::fs::write(&tmp, [0x5Au8; 64]).unwrap();

        // --relock 必须搭配 --bin
        let no_bin = DownloadRequest {
            bin_path: None,
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: None,
            chip: "n20".into(),
            controller: FlashController::Ssi,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: false,
            lock: None,
            relock: true,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        assert!(no_bin.prepare().is_err());

        // --relock 与 --lock-size 互斥
        let conflict_lock = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: Some(16),
            chip: "n20".into(),
            controller: FlashController::Ssi,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: false,
            lock: Some(LockRequest {
                offset: 0,
                size: 5 * 1024,
            }),
            relock: true,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        assert!(conflict_lock.prepare().is_err());

        // --relock + --bin 正常通过
        let ok_relock = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: Some(16),
            chip: "n20".into(),
            controller: FlashController::Ssi,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: false,
            lock: None,
            relock: true,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        let plan = ok_relock.prepare().unwrap();
        assert!(plan.relock);
        assert!(plan.write.is_some());

        // --relock + --unlock + --bin 兼容通过
        let ok_both = DownloadRequest {
            bin_path: Some(tmp.clone()),
            dump_path: None,
            flash_addr: 0,
            bin_offset: 0,
            size: Some(16),
            chip: "n20".into(),
            controller: FlashController::Sfc,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: true,
            lock: None,
            relock: true,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };
        let plan2 = ok_both.prepare().unwrap();
        assert!(plan2.relock && plan2.unlock && plan2.controller == FlashController::Sfc);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn dump_flash_request_validation() {
        let out = std::env::temp_dir().join("ssi_flash_dump_unit_test.out.bin");
        let base_req = || DownloadRequest {
            bin_path: None,
            dump_path: Some(out.clone()),
            flash_addr: 0,
            bin_offset: 0,
            size: None,
            chip: "n20".into(),
            controller: FlashController::Ssi,
            bus_width: BusWidthMode::Auto,
            fixed_apb_25mhz: false,
            enable_uart: false,
            ssi_base: None,
            sfc_reg_base: None,
            sfc_mem_base: None,
            unlock: false,
            lock: None,
            relock: false,
            gdb_server: DEFAULT_GDB_SERVER.into(),
        };

        // 省略 size 与 size=0 均解析为 requested_size = None（读至整片末尾）
        let p_none = base_req().prepare().unwrap();
        assert_eq!(p_none.dump.as_ref().unwrap().requested_size, None);

        let mut r_zero = base_req();
        r_zero.size = Some(0);
        r_zero.flash_addr = 0x1000;
        let p_zero = r_zero.prepare().unwrap();
        assert_eq!(p_zero.dump.as_ref().unwrap().requested_size, None);
        assert_eq!(p_zero.dump.as_ref().unwrap().flash_addr, 0x1000);

        // 指定 size > 0 正常保留
        let mut r_100k = base_req();
        r_100k.flash_addr = 0x2000;
        r_100k.size = Some(100 * 1024);
        r_100k.controller = FlashController::Sfc;
        let p_100k = r_100k.prepare().unwrap();
        assert_eq!(p_100k.dump.as_ref().unwrap().requested_size, Some(100 * 1024));

        // 互斥项校验：bin / unlock / lock / relock / bin_offset / 目录 / 超 16 MiB
        let mut r_bin = base_req();
        r_bin.bin_path = Some(out.clone());
        assert!(r_bin.prepare().is_err());

        let mut r_unlock = base_req();
        r_unlock.unlock = true;
        assert!(r_unlock.prepare().is_err());

        let mut r_lock = base_req();
        r_lock.lock = Some(LockRequest { offset: 0, size: 4096 });
        assert!(r_lock.prepare().is_err());

        let mut r_relock = base_req();
        r_relock.relock = true;
        assert!(r_relock.prepare().is_err());

        let mut r_boff = base_req();
        r_boff.bin_offset = 16;
        assert!(r_boff.prepare().is_err());

        let mut r_dir = base_req();
        r_dir.dump_path = Some(std::env::temp_dir());
        assert!(r_dir.prepare().is_err());

        let mut r_oob = base_req();
        r_oob.flash_addr = MAX_3BYTE_END_ADDR;
        assert!(r_oob.prepare().is_err());
    }

    #[test]
    fn connection_input_normalize_matrix() {
        // 1. 全默认 -> 回退旧 TCP 127.0.0.1:2331，绝不误触 USB
        let def = ConnectionInput::default().normalize().unwrap();
        assert_eq!(
            def,
            TargetConnection::GdbServer(GdbServerAddr {
                host: "127.0.0.1".into(),
                port: 2331,
            })
        );

        // 2. USB 自动 / index / serial（保留前导零）/ port + 合法速度
        let auto = ConnectionInput {
            jlink: true,
            ..Default::default()
        }
        .normalize()
        .unwrap();
        assert_eq!(
            auto,
            TargetConnection::JlinkUsb {
                selector: JlinkSelector::Auto,
                speed_khz: DEFAULT_FLASH_SWD_SPEED_KHZ,
                ap_sel: None,
                expect_serial: None,
                expect_snapshot: None,
            }
        );

        let idx1 = ConnectionInput {
            jlink_index: Some(1),
            swd_speed_khz: Some(4000),
            swd_ap: Some(0),
            expect_jlink_serial: Some("000059601234".into()),
            ..Default::default()
        }
        .normalize()
        .unwrap();
        assert_eq!(
            idx1,
            TargetConnection::JlinkUsb {
                selector: JlinkSelector::Index(1),
                speed_khz: 4000,
                ap_sel: Some(0),
                expect_serial: Some("000059601234".into()),
                expect_snapshot: None,
            }
        );

        let sn = ConnectionInput {
            jlink_serial: Some("004294967295".into()),
            ..Default::default()
        }
        .normalize()
        .unwrap();
        assert_eq!(
            sn,
            TargetConnection::JlinkUsb {
                selector: JlinkSelector::Serial("004294967295".into()),
                speed_khz: DEFAULT_FLASH_SWD_SPEED_KHZ,
                ap_sel: None,
                expect_serial: None,
                expect_snapshot: None,
            }
        );

        // 3. 互斥与非法组合必须全部返回 InvalidArg (退出码 2)
        let bad_cases = [
            // TCP + USB 冲突
            ConnectionInput {
                gdb_server: Some("192.168.70.53:2331".into()),
                jlink: true,
                ..Default::default()
            },
            // 仅传 --swd-speed 不改变连接类型 -> 报错
            ConnectionInput {
                swd_speed_khz: Some(4000),
                ..Default::default()
            },
            // index + serial 冲突
            ConnectionInput {
                jlink_index: Some(0),
                jlink_serial: Some("00001234".into()),
                ..Default::default()
            },
            // 空序列号
            ConnectionInput {
                jlink_serial: Some("   ".into()),
                ..Default::default()
            },
            // 速度超范围（<100 或 >50000）
            ConnectionInput {
                jlink: true,
                swd_speed_khz: Some(99),
                ..Default::default()
            },
            ConnectionInput {
                jlink: true,
                swd_speed_khz: Some(50_001),
                ..Default::default()
            },
        ];
        for case in bad_cases {
            let err = case.normalize().unwrap_err();
            assert_eq!(err.exit_code(), 2);
        }
    }
}
