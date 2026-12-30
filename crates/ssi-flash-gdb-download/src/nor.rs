//! SPI NOR Flash 型号识别与标准命令（3 字节地址模式）。

use std::{
    borrow::Cow,
    time::{Duration, Instant},
};

use croft_cortex_m3_debug::FlashTarget;

use crate::{
    DownloadError,
    protect::{ProtectScheme, StatusRegIo},
    sfdp::{self, CMD_READ_SFDP, SfdpInfo},
    ssi::{FREQ_INIT_HZ, FREQ_WRITE_HZ, SsiController},
};

pub const SECTOR_SIZE: u64 = 4096;
pub const BLOCK_SIZE_32K: u32 = 32 * 1024;
pub const BLOCK_SIZE_64K: u32 = 64 * 1024;
pub const PAGE_SIZE: u64 = 256;
/// 首版仅支持已验证的三字节地址空间 `[0, 16 MiB)`。
pub const MAX_3BYTE_END_ADDR: u64 = 0x0100_0000;

// 标准 SPI NOR 命令
const CMD_WRITE_STATUS1: u8 = 0x01;
const CMD_READ_JEDEC_ID: u8 = 0x9F;
const CMD_READ_STATUS1: u8 = 0x05;
const CMD_READ_STATUS2: u8 = 0x35;
const CMD_WRITE_STATUS2: u8 = 0x31;
const CMD_READ_CONFIG: u8 = 0x15;
const CMD_WRITE_ENABLE: u8 = 0x06;
pub const CMD_SECTOR_ERASE_4K: u8 = 0x20;
pub const CMD_BLOCK_ERASE_32K: u8 = 0x52;
pub const CMD_BLOCK_ERASE_64K: u8 = 0xD8;
pub const CMD_PAGE_PROGRAM: u8 = 0x02;
pub const CMD_DUAL_PAGE_PROGRAM: u8 = 0xA2;
pub const CMD_QUAD_PAGE_PROGRAM: u8 = 0x32;
pub const CMD_READ_1LINE: u8 = 0x03;
pub const CMD_DUAL_OUT_READ: u8 = 0x3B;
pub const CMD_QUAD_OUT_READ: u8 = 0x6B;

/// 四线模式（Quad SPI）所需的 QE（Quad Enable）使能位编码方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QeMethod {
    /// 无需置位 QE（如 Micron MT25Q）。
    NoneRequired,
    /// SR2 bit 1（Winbond / GigaDevice / XMC / Puya / Boya / Zbit / XTX / FM / EON / Infineon）。
    Sr2Bit1,
    /// SR1 bit 6（Macronix / ISSI）。
    Sr1Bit6,
}

/// 单条 SPI NOR Flash 读/写指令的线宽与等待周期描述（芯片侧能力参数，与控制器延时解耦）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlashOp {
    pub opcode: u8,
    pub cmd_lines: u8,
    pub addr_lines: u8,
    pub data_lines: u8,
    pub mode_cycles: u8,
    pub dummy_cycles: u8,
}

impl FlashOp {
    pub const fn new(
        opcode: u8,
        cmd_lines: u8,
        addr_lines: u8,
        data_lines: u8,
        mode_cycles: u8,
        dummy_cycles: u8,
    ) -> Self {
        Self {
            opcode,
            cmd_lines,
            addr_lines,
            data_lines,
            mode_cycles,
            dummy_cycles,
        }
    }

    pub const fn total_wait_cycles(&self) -> u8 {
        self.mode_cycles.saturating_add(self.dummy_cycles)
    }
}

pub const OP_READ_1LINE: FlashOp = FlashOp::new(CMD_READ_1LINE, 1, 1, 1, 0, 0);
pub const OP_READ_2LINE_3B: FlashOp = FlashOp::new(CMD_DUAL_OUT_READ, 1, 1, 2, 0, 8);
pub const OP_READ_4LINE_6B: FlashOp = FlashOp::new(CMD_QUAD_OUT_READ, 1, 1, 4, 0, 8);
pub const OP_PROG_1LINE_02: FlashOp = FlashOp::new(CMD_PAGE_PROGRAM, 1, 1, 1, 0, 0);
pub const OP_PROG_2LINE_A2: FlashOp = FlashOp::new(CMD_DUAL_PAGE_PROGRAM, 1, 1, 2, 0, 0);
pub const OP_PROG_4LINE_32: FlashOp = FlashOp::new(CMD_QUAD_PAGE_PROGRAM, 1, 1, 4, 0, 0);

/// 合并后的单个硬件擦除块（优先 64 KiB `0xD8` -> 32 KiB `0x52` -> 4 KiB `0x20`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EraseChunk {
    pub addr: u32,
    pub size: u32,
    pub cmd: u8,
}

/// 将 4 KiB 对齐的区间 `[start, end)` 贪心合并为最少次数的硬件块擦除指令序列（默认标准指令集）。
pub fn plan_erase_chunks(start: u32, end: u32) -> Result<Vec<EraseChunk>, DownloadError> {
    plan_erase_chunks_with_cmds(
        start,
        end,
        CMD_SECTOR_ERASE_4K,
        Some(CMD_BLOCK_ERASE_32K),
        Some(CMD_BLOCK_ERASE_64K),
    )
}

/// 按具体 Flash 型号（含 SFDP 动态解析结果）支持的擦除指令贪心合并擦除块。
pub fn plan_erase_chunks_for_model(
    model: &FlashModel,
    start: u32,
    end: u32,
) -> Result<Vec<EraseChunk>, DownloadError> {
    plan_erase_chunks_with_cmds(
        start,
        end,
        model.erase_4k_cmd,
        model.erase_32k_cmd,
        model.erase_64k_cmd,
    )
}

fn plan_erase_chunks_with_cmds(
    start: u32,
    end: u32,
    cmd_4k: u8,
    cmd_32k: Option<u8>,
    cmd_64k: Option<u8>,
) -> Result<Vec<EraseChunk>, DownloadError> {
    if !start.is_multiple_of(SECTOR_SIZE as u32)
        || !end.is_multiple_of(SECTOR_SIZE as u32)
        || end < start
    {
        return Err(DownloadError::InvalidArg(format!(
            "擦除区间 [{start:#010x}..{end:#010x}) 必须按 4 KiB 对齐且非负"
        )));
    }
    let mut chunks = Vec::new();
    let mut cur = start;
    while cur < end {
        let rem = end - cur;
        if let Some(c64) = cmd_64k
            && cur.is_multiple_of(BLOCK_SIZE_64K)
            && rem >= BLOCK_SIZE_64K
        {
            chunks.push(EraseChunk {
                addr: cur,
                size: BLOCK_SIZE_64K,
                cmd: c64,
            });
            cur += BLOCK_SIZE_64K;
        } else if let Some(c32) = cmd_32k
            && cur.is_multiple_of(BLOCK_SIZE_32K)
            && rem >= BLOCK_SIZE_32K
        {
            chunks.push(EraseChunk {
                addr: cur,
                size: BLOCK_SIZE_32K,
                cmd: c32,
            });
            cur += BLOCK_SIZE_32K;
        } else {
            chunks.push(EraseChunk {
                addr: cur,
                size: SECTOR_SIZE as u32,
                cmd: cmd_4k,
            });
            cur += SECTOR_SIZE as u32;
        }
    }
    Ok(chunks)
}

// SR1 状态位
const SR1_WIP: u8 = 1 << 0;
const SR1_WEL: u8 = 1 << 1;

/// SPI NOR Flash 型号元数据（芯片侧参数，与主控侧采样延迟解耦；支持静态 3 字节精确表 + SFDP 动态构建）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashModel {
    /// 24 位大端 JEDEC ID（`[mfr << 16 | mem_type << 8 | cap]`，必须 3 字节完整匹配）。
    pub jedec_id: u32,
    pub name: Cow<'static, str>,
    pub capacity_bytes: u64,
    pub sector_size: u32,
    pub page_size: u32,
    /// 是否经由 JEDEC SFDP (`0x5A`) 动态识别或补充。
    pub from_sfdp: bool,
    /// 四线使能 QE 位方式。
    pub qe_method: QeMethod,
    pub read_1line: FlashOp,
    pub read_2line: Option<FlashOp>,
    pub read_4line: Option<FlashOp>,
    pub prog_1line: FlashOp,
    /// 仅明确支持 1-1-2 两线页编程 `0xA2` 的型号（如 Puya SONOS、Micron）置 `Some`。
    pub prog_2line: Option<FlashOp>,
    /// 支持 1-1-4 四线页编程 `0x32` 的型号置 `Some`。
    pub prog_4line: Option<FlashOp>,
    pub erase_4k_cmd: u8,
    pub erase_32k_cmd: Option<u8>,
    pub erase_64k_cmd: Option<u8>,
    /// 手册输出有效延时 tCLQV 最大值（ns，仅作参考，实际 RX Sample Delay 由控制器动态校准）。
    pub tclqv_max_ns: u16,
    /// 允许同页分次编程的最大次数（标准 NOR 均支持逐字节分次编程，上限取 256）。
    pub max_partial_writes_per_page: u32,
    pub erase_timeout_ms: u64,
    pub page_prog_timeout_ms: u64,
    /// 写保护状态寄存器编码方案。
    pub protect_scheme: ProtectScheme,
}

#[derive(Clone, Copy)]
struct StaticModelSpec {
    jedec_id: u32,
    name: &'static str,
    capacity_mb: u64,
    qe_method: QeMethod,
    supports_dual_prog_a2: bool,
    supports_quad_prog_32: bool,
    tclqv_max_ns: u16,
    erase_timeout_ms: u64,
    page_prog_timeout_ms: u64,
}

const fn infer_protect_scheme(jedec_id: u32) -> ProtectScheme {
    let mfr = (jedec_id >> 16) & 0xFF;
    let mem_type = (jedec_id >> 8) & 0xFF;
    match (mfr, mem_type) {
        (0xC8, _) => ProtectScheme::GigaDeviceBp4To0Cmp,
        (0xC2, _) => ProtectScheme::MacronixBp3Tb,
        (0x20, 0xBA | 0xBB) | (0x9D, _) | (0x1C, _) => ProtectScheme::MicronBp3Tb,
        _ => ProtectScheme::WinbondSecTbBp3Cmp,
    }
}

const fn infer_qe_method(jedec_id: u32) -> QeMethod {
    let mfr = (jedec_id >> 16) & 0xFF;
    let mem_type = (jedec_id >> 8) & 0xFF;
    match (mfr, mem_type) {
        (0x20, 0xBA | 0xBB) => QeMethod::NoneRequired,
        (0xC2, _) | (0x9D, _) => QeMethod::Sr1Bit6,
        _ => QeMethod::Sr2Bit1,
    }
}

const fn std_spec(
    jedec_id: u32,
    name: &'static str,
    capacity_mb: u64,
    tclqv_max_ns: u16,
) -> StaticModelSpec {
    let mfr = (jedec_id >> 16) & 0xFF;
    let mem_type = (jedec_id >> 8) & 0xFF;
    // Macronix 4线编程为 1-4-4 (0x38) 非 1-1-4 (0x32)，保守默认单线写
    let quad_prog_32 = mfr != 0xC2;
    let dual_prog_a2 = matches!((mfr, mem_type), (0x20, 0xBA | 0xBB) | (0x85, 0x60));
    let erase_to = if matches!((mfr, mem_type), (0x85, 0x60)) {
        1_000
    } else {
        3_000
    };
    StaticModelSpec {
        jedec_id,
        name,
        capacity_mb,
        qe_method: infer_qe_method(jedec_id),
        supports_dual_prog_a2: dual_prog_a2,
        supports_quad_prog_32: quad_prog_32,
        tclqv_max_ns,
        erase_timeout_ms: erase_to,
        page_prog_timeout_ms: 1_000,
    }
}

impl StaticModelSpec {
    fn into_model(self) -> FlashModel {
        FlashModel {
            jedec_id: self.jedec_id,
            name: Cow::Borrowed(self.name),
            capacity_bytes: self.capacity_mb * 1024 * 1024,
            sector_size: SECTOR_SIZE as u32,
            page_size: PAGE_SIZE as u32,
            from_sfdp: false,
            qe_method: self.qe_method,
            read_1line: OP_READ_1LINE,
            read_2line: Some(OP_READ_2LINE_3B),
            read_4line: Some(OP_READ_4LINE_6B),
            prog_1line: OP_PROG_1LINE_02,
            prog_2line: self.supports_dual_prog_a2.then_some(OP_PROG_2LINE_A2),
            prog_4line: self.supports_quad_prog_32.then_some(OP_PROG_4LINE_32),
            erase_4k_cmd: CMD_SECTOR_ERASE_4K,
            erase_32k_cmd: Some(CMD_BLOCK_ERASE_32K),
            erase_64k_cmd: Some(CMD_BLOCK_ERASE_64K),
            tclqv_max_ns: self.tclqv_max_ns,
            max_partial_writes_per_page: 256,
            erase_timeout_ms: self.erase_timeout_ms,
            page_prog_timeout_ms: self.page_prog_timeout_ms,
            protect_scheme: infer_protect_scheme(self.jedec_id),
        }
    }
}

/// 国际及国产主流 SPI NOR Flash 精确 3 字节 JEDEC ID 表（防厂商 ID 撞车，如 0x20 Micron vs XMC）。
const KNOWN_MODELS: &[StaticModelSpec] = &[
    // Winbond（华邦）
    std_spec(0xEF4014, "Winbond W25Q80", 1, 7),
    std_spec(0xEF4015, "Winbond W25Q16", 2, 7),
    std_spec(0xEF4016, "Winbond W25Q32", 4, 7),
    std_spec(0xEF4017, "Winbond W25Q64JV", 8, 6),
    std_spec(0xEF4018, "Winbond W25Q128JV", 16, 6),
    std_spec(0xEF4019, "Winbond W25Q256JV", 32, 6),
    std_spec(0xEF6015, "Winbond W25Q16JW", 2, 8),
    std_spec(0xEF6016, "Winbond W25Q32JW", 4, 8),
    std_spec(0xEF6017, "Winbond W25Q64JW", 8, 8),
    std_spec(0xEF6018, "Winbond W25Q128JW", 16, 8),
    std_spec(0xEF7015, "Winbond W25Q16JV-IM", 2, 7),
    std_spec(0xEF7016, "Winbond W25Q32JV-IM", 4, 7),
    std_spec(0xEF7017, "Winbond W25Q64JV-IM", 8, 7),
    std_spec(0xEF7018, "Winbond W25Q128JV-IM", 16, 7),
    // GigaDevice（兆易创新）
    std_spec(0xC84014, "GigaDevice GD25Q80", 1, 7),
    std_spec(0xC84015, "GigaDevice GD25Q16", 2, 7),
    std_spec(0xC84016, "GigaDevice GD25Q32", 4, 7),
    std_spec(0xC84017, "GigaDevice GD25Q64E", 8, 7),
    std_spec(0xC84018, "GigaDevice GD25Q128E", 16, 7),
    std_spec(0xC84019, "GigaDevice GD25Q256E", 32, 7),
    std_spec(0xC86016, "GigaDevice GD25LQ32E", 4, 8),
    std_spec(0xC86017, "GigaDevice GD25LQ64E", 8, 8),
    std_spec(0xC86018, "GigaDevice GD25LQ128E", 16, 8),
    std_spec(0xC86514, "GigaDevice GD25WQ80E", 1, 12),
    std_spec(0xC86515, "GigaDevice GD25WQ16E", 2, 12),
    std_spec(0xC86516, "GigaDevice GD25WQ32E", 4, 12),
    std_spec(0xC86517, "GigaDevice GD25WQ64E", 8, 12),
    std_spec(0xC86518, "GigaDevice GD25WQ128E", 16, 12),
    // Macronix（旺宏）
    std_spec(0xC22015, "Macronix MX25L1606E", 2, 8),
    std_spec(0xC22016, "Macronix MX25L3233F", 4, 8),
    std_spec(0xC22017, "Macronix MX25L6433F", 8, 8),
    std_spec(0xC22018, "Macronix MX25L12835F", 16, 8),
    std_spec(0xC22019, "Macronix MX25L25645G", 32, 8),
    std_spec(0xC22537, "Macronix MX25U6435F", 8, 8),
    std_spec(0xC22538, "Macronix MX25U12835F", 16, 8),
    // Micron（美光，支持 0xA2 两线写）
    std_spec(0x20BA16, "Micron MT25QL032", 4, 6),
    std_spec(0x20BA17, "Micron MT25QL064", 8, 6),
    std_spec(0x20BA18, "Micron MT25QL128ABA", 16, 6),
    std_spec(0x20BA19, "Micron MT25QL256ABA", 32, 6),
    std_spec(0x20BB17, "Micron MT25QU064", 8, 7),
    std_spec(0x20BB18, "Micron MT25QU128ABA", 16, 7),
    // Infineon / Spansion（英飞凌）
    std_spec(0x016017, "Infineon S25FL064L", 8, 8),
    std_spec(0x016018, "Infineon S25FL128L", 16, 8),
    std_spec(0x016019, "Infineon S25FL256L", 32, 8),
    std_spec(0x012018, "Infineon S25FL128S", 16, 8),
    // ISSI（矽成）
    std_spec(0x9D6016, "ISSI IS25LP032", 4, 8),
    std_spec(0x9D6017, "ISSI IS25LP064A", 8, 8),
    std_spec(0x9D6018, "ISSI IS25LP128", 16, 8),
    std_spec(0x9D6019, "ISSI IS25LP256", 32, 8),
    std_spec(0x9D7017, "ISSI IS25WP064A", 8, 8),
    std_spec(0x9D7018, "ISSI IS25WP128", 16, 8),
    // XMC（武汉新芯：厂商字节同为 0x20，靠完整 3 字节与 Micron 区分）
    std_spec(0x204016, "XMC XM25QH32", 4, 7),
    std_spec(0x204017, "XMC XM25QH64C/D", 8, 7),
    std_spec(0x204018, "XMC XM25QH128C/D", 16, 7),
    std_spec(0x207016, "XMC XM25QH32B", 4, 7),
    std_spec(0x207017, "XMC XM25QH64A", 8, 7),
    std_spec(0x207018, "XMC XM25QH128A", 16, 7),
    std_spec(0x206017, "XMC XM25QU64", 8, 8),
    std_spec(0x206018, "XMC XM25QU128", 16, 8),
    std_spec(0x203817, "XMC XM25QU64C", 8, 8),
    std_spec(0x203818, "XMC XM25QU128C", 16, 8),
    // Puya（普冉：85 60 xx SONOS 支持 0xA2 两线写；85 20 xx ETOX 走 0x02 单线写）
    std_spec(0x856016, "Puya P25Q32H", 4, 7),
    std_spec(0x856017, "Puya P25Q64H", 8, 7),
    std_spec(0x856018, "Puya P25Q128H", 16, 7),
    std_spec(0x852017, "Puya PY25Q64HA", 8, 7),
    std_spec(0x852018, "Puya PY25Q128HA", 16, 7),
    // Zbit（恒烁）
    std_spec(0x5E4016, "Zbit ZB25VQ32", 4, 8),
    std_spec(0x5E4017, "Zbit ZB25VQ64", 8, 8),
    std_spec(0x5E4018, "Zbit ZB25VQ128", 16, 8),
    std_spec(0x5E6017, "Zbit ZB25LQ64", 8, 8),
    std_spec(0x5E6018, "Zbit ZB25LQ128", 16, 8),
    // Boya（博雅）
    std_spec(0x684016, "Boya BY25Q32", 4, 8),
    std_spec(0x684017, "Boya BY25Q64AS", 8, 8),
    std_spec(0x684018, "Boya BY25Q128ES", 16, 8),
    // XTX（芯天下）
    std_spec(0x0B4016, "XTX XT25F32B", 4, 8),
    std_spec(0x0B4017, "XTX XT25F64B", 8, 8),
    std_spec(0x0B4018, "XTX XT25F128B", 16, 8),
    // FMSH（复旦微）
    std_spec(0xA14017, "FMSH FM25Q64A", 8, 8),
    std_spec(0xA14018, "FMSH FM25Q128A", 16, 8),
    // EON
    std_spec(0x1C7017, "EON EN25QH64", 8, 8),
    std_spec(0x1C7018, "EON EN25QH128", 16, 8),
];

/// 根据完整 24 位 JEDEC ID 查找已核实的 Flash 型号。
pub fn lookup_model(jedec_id: u32) -> Option<FlashModel> {
    KNOWN_MODELS
        .iter()
        .find(|m| m.jedec_id == jedec_id)
        .map(|s| s.into_model())
}

/// 综合 3 字节 JEDEC ID 静态表与 JEDEC SFDP (`0x5A`) 动态解析结果，生成最终 `FlashModel`：
/// - 静态表命中：以表项为基础，并用 SFDP 核对/补充 1-1-2、1-1-4 读及擦除参数；
/// - 静态表未命中但 SFDP 有效：动态构建 `FlashModel`（兼容未知国产替代料，写操作采用最稳妥单线 `0x02`）。
pub fn resolve_model(
    jedec_id: u32,
    sfdp: Option<&SfdpInfo>,
) -> Result<FlashModel, DownloadError> {
    if let Some(mut model) = lookup_model(jedec_id) {
        if let Some(info) = sfdp {
            model.from_sfdp = true;
            if let Some(op2) = info.read_1_1_2 {
                model.read_2line = Some(op2);
            }
            if let Some(op4) = info.read_1_1_4 {
                model.read_4line = Some(op4);
            }
            if let Some(c4) = info.erase_4k_cmd {
                model.erase_4k_cmd = c4;
            }
            if let Some(c32) = info.erase_32k_cmd {
                model.erase_32k_cmd = Some(c32);
            }
            if let Some(c64) = info.erase_64k_cmd {
                model.erase_64k_cmd = Some(c64);
            }
        }
        return Ok(model);
    }

    if let Some(info) = sfdp {
        let mfr_name = match (jedec_id >> 16) & 0xFF {
            0xEF => "Winbond",
            0xC8 => "GigaDevice",
            0xC2 => "Macronix",
            0x20 => "Micron/XMC",
            0x01 => "Infineon",
            0x9D => "ISSI",
            0x85 => "Puya",
            0x5E => "Zbit",
            0x68 => "Boya",
            0x0B => "XTX",
            0xA1 => "FMSH",
            0x1C => "EON",
            _ => "Generic",
        };
        let qe_method = info.qe_method.unwrap_or_else(|| infer_qe_method(jedec_id));
        return Ok(FlashModel {
            jedec_id,
            name: Cow::Owned(format!(
                "{mfr_name} SFDP-{jedec_id:06X} (rev {}.{})",
                info.major_rev, info.minor_rev
            )),
            capacity_bytes: info.capacity_bytes,
            sector_size: SECTOR_SIZE as u32,
            page_size: PAGE_SIZE as u32,
            from_sfdp: true,
            qe_method,
            read_1line: OP_READ_1LINE,
            read_2line: info.read_1_1_2,
            read_4line: info.read_1_1_4,
            prog_1line: OP_PROG_1LINE_02,
            // 未知替代料默认不冒进开启 0xA2 两线写；若 SFDP 声明支持 1-1-4 读且非 Macronix 编码可试 0x32 4线写
            prog_2line: None,
            prog_4line: (info.read_1_1_4.is_some() && ((jedec_id >> 16) & 0xFF) != 0xC2)
                .then_some(OP_PROG_4LINE_32),
            erase_4k_cmd: info.erase_4k_cmd.unwrap_or(CMD_SECTOR_ERASE_4K),
            erase_32k_cmd: info.erase_32k_cmd,
            erase_64k_cmd: info.erase_64k_cmd,
            tclqv_max_ns: 8,
            max_partial_writes_per_page: 256,
            erase_timeout_ms: 3_000,
            page_prog_timeout_ms: 1_000,
            protect_scheme: infer_protect_scheme(jedec_id),
        });
    }

    Err(DownloadError::Hardware {
        stage: "flash-probe",
        addr: None,
        message: format!(
            "未识别的 SPI NOR Flash 型号且不支持有效 SFDP: JEDEC ID={jedec_id:#08x}，拒绝继续操作"
        ),
    })
}

/// 通过 SSI 低速读取并解析芯片 JEDEC SFDP 参数表（不支持 SFDP 的芯片安全返回 `None`）。
pub fn read_sfdp_ssi(target: &mut FlashTarget, ssi: &mut SsiController) -> Option<SfdpInfo> {
    let hdr_vec = ssi
        .eeprom_read_with_dummy(target, FREQ_INIT_HZ, CMD_READ_SFDP, 0x000000, 1, 16)
        .ok()?;
    let hdr: [u8; 16] = hdr_vec.try_into().ok()?;
    let (major, minor, ptp, dwords) = sfdp::parse_sfdp_header(&hdr)?;
    let byte_len = (dwords * 4).min((ssi.rx_depth().saturating_sub(1)) as usize);
    if byte_len < 9 * 4 {
        return None;
    }
    let bfpt = ssi
        .eeprom_read_with_dummy(target, FREQ_INIT_HZ, CMD_READ_SFDP, ptp, 1, byte_len)
        .ok()?;
    sfdp::parse_sfdp_bfpt(&hdr, major, minor, &bfpt)
}

/// 确保 4 线模式所需的 QE（Quad Enable）位已置位。
/// - 返回 `Ok(true)` 表示 QE 已就绪（无需修改或已成功置位并回读确认）；
/// - 返回 `Ok(false)` 表示当前不允许写状态寄存器（例如只读 `--dump-flash` 且原 QE=0），调用方可安全降级。
pub fn ensure_quad_enable(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
    allow_write_qe: bool,
) -> Result<bool, DownloadError> {
    match model.qe_method {
        QeMethod::NoneRequired => Ok(true),
        QeMethod::Sr2Bit1 => {
            let sr2 = io.read_sr2()?;
            if (sr2 & (1 << 1)) != 0 {
                return Ok(true);
            }
            if !allow_write_qe {
                return Ok(false);
            }
            let sr1 = io.read_sr1()?;
            let target_sr2 = sr2 | (1 << 1);
            io.write_sr_multi(model, &[sr1, target_sr2])?;
            let mut got_sr2 = io.read_sr2()?;
            if (got_sr2 & (1 << 1)) == 0 {
                io.write_sr2(model, target_sr2)?;
                got_sr2 = io.read_sr2()?;
            }
            Ok((got_sr2 & (1 << 1)) != 0)
        }
        QeMethod::Sr1Bit6 => {
            let sr1 = io.read_sr1()?;
            if (sr1 & (1 << 6)) != 0 {
                return Ok(true);
            }
            if !allow_write_qe {
                return Ok(false);
            }
            let target_sr1 = sr1 | (1 << 6);
            io.write_sr_multi(model, &[target_sr1])?;
            let got_sr1 = io.read_sr1()?;
            Ok((got_sr1 & (1 << 6)) != 0)
        }
    }
}

/// 探测 Flash JEDEC ID、尝试读取 SFDP 并结合静态表识别型号，同时校验同页分次编程可行性。
pub fn probe(target: &mut FlashTarget, ssi: &mut SsiController) -> Result<(FlashModel, Option<SfdpInfo>), DownloadError> {
    let raw = ssi.eeprom_read(target, FREQ_INIT_HZ, CMD_READ_JEDEC_ID, None, 3)?;
    let jedec_id = ((raw[0] as u32) << 16) | ((raw[1] as u32) << 8) | (raw[2] as u32);
    if jedec_id == 0x000000 || jedec_id == 0xFFFFFF || raw[0] == 0xFF || raw[0] == 0x00 {
        return Err(DownloadError::Hardware {
            stage: "flash-probe",
            addr: None,
            message: format!(
                "读取到无效 JEDEC ID: {jedec_id:#08x} (raw=[{:02x}, {:02x}, {:02x}])",
                raw[0], raw[1], raw[2]
            ),
        });
    }

    let sfdp_info = read_sfdp_ssi(target, ssi);
    let model = resolve_model(jedec_id, sfdp_info.as_ref())?;

    // 确认在当前实测 tx_depth 下同页分次编程次数不超过型号允许上限
    let max_data_per_tx = ssi.tx_depth().saturating_sub(4);
    let splits_per_page = (model.page_size).div_ceil(max_data_per_tx);
    if splits_per_page > model.max_partial_writes_per_page {
        return Err(DownloadError::Hardware {
            stage: "flash-probe",
            addr: None,
            message: format!(
                "型号 {} 每页最多允许 {} 次分次编程，但当前 tx_depth={} 需要 {} 次",
                model.name, model.max_partial_writes_per_page, ssi.tx_depth(), splits_per_page
            ),
        });
    }

    Ok((model, sfdp_info))
}

/// 校验完整目标区间（含覆盖的 4 KiB 扇区）不超出 Flash 实际容量及 3 字节地址上限。
pub fn validate_range(
    model: &FlashModel,
    flash_addr: u64,
    size: u64,
    last_sector_end: u64,
) -> Result<(), DownloadError> {
    let end = flash_addr
        .checked_add(size)
        .ok_or_else(|| DownloadError::InvalidArg("Flash 结束地址溢出".into()))?;
    let max_end = model.capacity_bytes.min(MAX_3BYTE_END_ADDR);
    if end > max_end || last_sector_end > max_end {
        return Err(DownloadError::Hardware {
            stage: "flash-range",
            addr: u32::try_from(flash_addr).ok(),
            message: format!(
                "目标范围 [{flash_addr:#x}, {end:#x})（覆盖扇区末尾 {last_sector_end:#x}）超出型号 {} 有效 3 字节地址上限 {max_end:#x}（物理容量 {:#x}）",
                model.name, model.capacity_bytes
            ),
        });
    }
    Ok(())
}

/// 读取状态寄存器 SR1（`0x05`）。
pub fn read_status1(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    freq_hz: u32,
) -> Result<u8, DownloadError> {
    let buf = ssi.eeprom_read(target, freq_hz, CMD_READ_STATUS1, None, 1)?;
    Ok(buf[0])
}

/// 读取状态寄存器 SR2（`0x35`）。
pub fn read_status2(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    freq_hz: u32,
) -> Result<u8, DownloadError> {
    let buf = ssi.eeprom_read(target, freq_hz, CMD_READ_STATUS2, None, 1)?;
    Ok(buf[0])
}

/// 读取配置寄存器 CR（`0x15`，用于 Macronix）。
pub fn read_config_reg(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    freq_hz: u32,
) -> Result<u8, DownloadError> {
    let buf = ssi.eeprom_read(target, freq_hz, CMD_READ_CONFIG, None, 1)?;
    Ok(buf[0])
}

/// 写状态寄存器（`0x06` + `0x01` + 等待 WIP 清零）。
pub fn write_status_regs(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    bytes: &[u8],
) -> Result<(), DownloadError> {
    write_enable_checked(target, ssi, 0, "status-write")?;
    ssi.tx_only(target, FREQ_WRITE_HZ, CMD_WRITE_STATUS1, None, bytes)?;
    wait_wip_clear(
        target,
        ssi,
        FREQ_WRITE_HZ,
        Duration::from_millis(model.page_prog_timeout_ms),
        "status-write",
        None,
    )
}

/// 单独写状态寄存器 SR2（`0x06` + `0x31` + 等待 WIP 清零）。
pub fn write_status2_reg(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    sr2: u8,
) -> Result<(), DownloadError> {
    write_enable_checked(target, ssi, 0, "status2-write")?;
    ssi.tx_only(target, FREQ_WRITE_HZ, CMD_WRITE_STATUS2, None, &[sr2])?;
    wait_wip_clear(
        target,
        ssi,
        FREQ_WRITE_HZ,
        Duration::from_millis(model.page_prog_timeout_ms),
        "status2-write",
        None,
    )
}

/// 确认 Flash 空闲（WIP=0）。
pub fn wait_wip_clear(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    freq_hz: u32,
    timeout: Duration,
    stage: &'static str,
    addr: Option<u32>,
) -> Result<(), DownloadError> {
    let deadline = Instant::now() + timeout;
    loop {
        let sr1 = read_status1(target, ssi, freq_hz)?;
        if (sr1 & SR1_WIP) == 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(DownloadError::Hardware {
                stage,
                addr,
                message: format!("等待 Flash WIP 清零超时 (SR1={sr1:#04x})"),
            });
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// 发送写使能（`0x06`）并读状态寄存器确认 `WEL=1`。
fn write_enable_checked(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    addr: u32,
    stage: &'static str,
) -> Result<(), DownloadError> {
    ssi.tx_only(target, FREQ_WRITE_HZ, CMD_WRITE_ENABLE, None, &[])?;
    let sr1 = read_status1(target, ssi, FREQ_WRITE_HZ)?;
    if (sr1 & SR1_WEL) == 0 {
        return Err(DownloadError::Hardware {
            stage,
            addr: Some(addr),
            message: format!("写使能后 WEL 未置位 (SR1={sr1:#04x})，Flash 可能处于写保护状态"),
        });
    }
    Ok(())
}

/// 读取任意长度 Flash 数据：自动使用已校准的两线 `0x3B` 32-bit 批量通道，否则走单线 `0x03` 批量通道。
pub fn read_data(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    start_addr: u32,
    len: usize,
) -> Result<Vec<u8>, DownloadError> {
    ssi.read_fast(target, start_addr, len)
}

/// 按单个 `EraseChunk`（4 KiB `0x20` / 32 KiB `0x52` / 64 KiB `0xD8`）擦除 Flash 块。
pub fn erase_block(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    chunk: EraseChunk,
) -> Result<(), DownloadError> {
    erase_block_with_idle_work(target, ssi, model, chunk, |_| Ok(()))
}

/// 擦除单个 Flash 块，并在发出擦除命令后、等待 `WIP=0` 之前执行一段不触碰 Flash/SSI 的空闲工作
/// （例如趁 Flash 芯片内部物理擦除间隙向目标 eSRAM 预装载首块镜像数据，零额外等待开销）。
pub fn erase_block_with_idle_work<F>(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    chunk: EraseChunk,
    idle_work: F,
) -> Result<(), DownloadError>
where
    F: FnOnce(&mut FlashTarget) -> Result<(), DownloadError>,
{
    write_enable_checked(target, ssi, chunk.addr, "erase")?;
    ssi.tx_only(target, FREQ_WRITE_HZ, chunk.cmd, Some(chunk.addr), &[])?;
    idle_work(target)?;
    let timeout_ms = if chunk.size >= BLOCK_SIZE_32K {
        model.erase_timeout_ms.max(10_000)
    } else {
        model.erase_timeout_ms
    };
    wait_wip_clear(
        target,
        ssi,
        FREQ_WRITE_HZ,
        Duration::from_millis(timeout_ms),
        "erase",
        Some(chunk.addr),
    )
}

/// 擦除单个 4 KiB 扇区（`0x06` + WEL 确认 + `0x20` + WIP 等待）。
pub fn erase_sector_4k(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    sector_base: u32,
) -> Result<(), DownloadError> {
    if !sector_base.is_multiple_of(SECTOR_SIZE as u32) {
        return Err(DownloadError::InvalidArg(format!(
            "扇区擦除地址未按 4 KiB 对齐: {sector_base:#010x}"
        )));
    }
    erase_block(
        target,
        ssi,
        model,
        EraseChunk {
            addr: sector_base,
            size: SECTOR_SIZE as u32,
            cmd: CMD_SECTOR_ERASE_4K,
        },
    )
}

/// 连续高速编程任意长度已擦除区间（内部按页边界、32-bit 帧 + DR 批量写，自动跳过全 `0xFF` 页）。
pub fn program_region(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    start_addr: u32,
    data: &[u8],
) -> Result<(), DownloadError> {
    ssi.program_region_fast(
        target,
        start_addr,
        data,
        Duration::from_millis(model.page_prog_timeout_ms),
    )
}

/// 将 4096 字节写入单个扇区（委托给高速批量通道）。
pub fn program_sector_4k(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    model: &FlashModel,
    sector_base: u32,
    data: &[u8],
) -> Result<(), DownloadError> {
    if data.len() != SECTOR_SIZE as usize {
        return Err(DownloadError::InvalidArg(format!(
            "扇区写入数据长度必须为 4096，实际 {}",
            data.len()
        )));
    }
    let _ = CMD_PAGE_PROGRAM;
    program_region(target, ssi, model, sector_base, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_erase_chunks_greedy_64k_32k_4k() {
        // 0x00FC0000 + 100 KiB -> 64 KiB (0xD8) + 32 KiB (0x52) + 4 KiB (0x20)
        let c100 = plan_erase_chunks(0x00FC_0000, 0x00FC_0000 + 100 * 1024).unwrap();
        assert_eq!(
            c100,
            vec![
                EraseChunk { addr: 0x00FC_0000, size: 65536, cmd: CMD_BLOCK_ERASE_64K },
                EraseChunk { addr: 0x00FD_0000, size: 32768, cmd: CMD_BLOCK_ERASE_32K },
                EraseChunk { addr: 0x00FD_8000, size: 4096, cmd: CMD_SECTOR_ERASE_4K },
            ]
        );

        // 非 64K 对齐起始：0x0000_C000..0x0002_4000 (96 KiB)
        // -> 4x4K 到 0x10000 + 1x64K 到 0x20000 + 4x4K 到 0x24000
        let c_unaligned = plan_erase_chunks(0x0000_C000, 0x0002_4000).unwrap();
        assert_eq!(c_unaligned.len(), 9);
        assert_eq!(c_unaligned[4], EraseChunk { addr: 0x0001_0000, size: 65536, cmd: CMD_BLOCK_ERASE_64K });

        // 非 4 KiB 对齐或反向区间必须报错
        assert!(plan_erase_chunks(0x1001, 0x2000).is_err());
        assert!(plan_erase_chunks(0x2000, 0x1000).is_err());
    }

    #[test]
    fn three_byte_jedec_disambiguation_and_sfdp_fallback() {
        // 厂商字节同为 0x20：Micron 支持 0xA2 且无需 QE，XMC 不支持 0xA2 且 QE 在 SR2 bit1
        let micron = lookup_model(0x20BA18).unwrap();
        assert_eq!(micron.qe_method, QeMethod::NoneRequired);
        assert_eq!(micron.prog_2line.unwrap().opcode, CMD_DUAL_PAGE_PROGRAM);

        let xmc = lookup_model(0x204018).unwrap();
        assert_eq!(xmc.qe_method, QeMethod::Sr2Bit1);
        assert!(xmc.prog_2line.is_none());

        // Puya 85 60 xx (SONOS) 支持 0xA2；85 20 xx (ETOX) 走 0x02
        let puya_sonos = lookup_model(0x856017).unwrap();
        assert_eq!(puya_sonos.prog_2line.unwrap().opcode, CMD_DUAL_PAGE_PROGRAM);
        let puya_etox = lookup_model(0x852017).unwrap();
        assert!(puya_etox.prog_2line.is_none());

        // GD25WQ64E tCLQV=12ns；Infineon/XTX/FMSH/Zbit 均已收录
        assert_eq!(lookup_model(0xC86517).unwrap().tclqv_max_ns, 12);
        assert!(lookup_model(0x016017).is_some());
        assert!(lookup_model(0x0B4017).is_some());
        assert!(lookup_model(0xA14017).is_some());

        // 未知 ID 无 SFDP 时拒绝；带有效 SFDP 时动态识别成功
        assert!(resolve_model(0x994017, None).is_err());
        let sfdp = SfdpInfo {
            major_rev: 1,
            minor_rev: 6,
            capacity_bytes: 8 * 1024 * 1024,
            read_1_1_2: Some(OP_READ_2LINE_3B),
            read_1_1_4: Some(OP_READ_4LINE_6B),
            erase_4k_cmd: Some(0x20),
            erase_32k_cmd: Some(0x52),
            erase_64k_cmd: Some(0xD8),
            qe_method: Some(QeMethod::Sr2Bit1),
            header_bytes: [0; 16],
        };
        let dyn_m = resolve_model(0x994017, Some(&sfdp)).unwrap();
        assert!(dyn_m.from_sfdp);
        assert_eq!(dyn_m.capacity_bytes, 8 * 1024 * 1024);
        assert_eq!(dyn_m.read_4line.unwrap().opcode, 0x6B);
        assert!(dyn_m.prog_2line.is_none());
    }
}
