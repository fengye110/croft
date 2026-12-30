//! 主机侧 SSI SPI NOR Flash 烧录库（通过 GDB RSP 直控目标芯片外设）。

pub mod chip;
pub mod download;
pub mod nor;
pub mod protect;
pub mod ram_loader;
pub mod request;
pub mod sfc;
pub mod sfdp;
pub mod ssi;
pub mod uart;

use thiserror::Error;

pub use chip::{ChipConfig, RegBit, lookup_chip};
pub use download::{DownloadReport, ProgressEvent, ProgressStage, download, read_flash_region};
pub use nor::{
    FlashModel, FlashOp, MAX_3BYTE_END_ADDR, PAGE_SIZE, QeMethod, SECTOR_SIZE, lookup_model,
    resolve_model,
};
pub use protect::{
    LockReport, LockSelection, ProtectScheme, RelockReport, SavedLockState, UnlockReport, plan_lock,
};
pub use request::{
    BusWidthMode, DEFAULT_CHIP, DEFAULT_GDB_SERVER, DownloadPlan, DownloadRequest, DumpPlan,
    FlashController, GdbServerAddr, LockRequest, SectorOp, WritePlan, build_sector_ops,
    parse_aligned_base, parse_gdb_server, parse_size_or_addr, parse_ssi_base,
};
pub use sfdp::SfdpInfo;
pub use ssi::ControllerTiming;

/// 烧录流程统一错误类型（同时用于确定 CLI 退出码）。
#[derive(Debug, Error)]
pub enum DownloadError {
    /// 参数或输入文件校验错误（CLI 退出码 `2`）。
    #[error("参数/文件错误: {0}")]
    InvalidArg(String),

    /// 进程禁写策略拒绝（CLI 退出码 `1`）。
    #[error("已禁止写入目标（CROFT_M3_ALLOW_WRITES=0）")]
    WriteDisabled,

    /// 连接 GDB Server 失败（CLI 退出码 `1`）。
    #[error("连接 GDB Server {addr} 失败: {message}")]
    Connect { addr: String, message: String },

    /// 硬件/协议操作失败（CLI 退出码 `1`）。
    #[error("[{stage}]{} {message}", format_opt_addr(*.addr))]
    Hardware {
        stage: &'static str,
        addr: Option<u32>,
        message: String,
    },

    /// eSRAM、擦后或写后数据校验不符（CLI 退出码 `1`）。
    #[error("[{stage}] 校验失败 @{addr:#010x}: 期望 {expected:#04x}，实际 {actual:#04x}")]
    VerifyMismatch {
        stage: &'static str,
        addr: u32,
        expected: u8,
        actual: u8,
    },

    /// 用户取消（CLI 退出码 `130`）。
    #[error("用户取消烧录（已校验 {verified_bytes}/{total_bytes} 字节）")]
    Cancelled {
        verified_bytes: u64,
        total_bytes: u64,
    },
}

impl DownloadError {
    /// 对应 CLI 约定的进程退出码。
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::InvalidArg(_) => 2,
            Self::Cancelled { .. } => 130,
            Self::WriteDisabled
            | Self::Connect { .. }
            | Self::Hardware { .. }
            | Self::VerifyMismatch { .. } => 1,
        }
    }
}

fn format_opt_addr(addr: Option<u32>) -> String {
    match addr {
        Some(a) => format!(" ({a:#010x})"),
        None => String::new(),
    }
}
