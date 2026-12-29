//! SPI NOR Flash 型号识别与标准命令（3 字节地址模式）。

use std::time::{Duration, Instant};

use croft_cortex_m3_debug::FlashTarget;

use crate::{
    DownloadError,
    protect::ProtectScheme,
    ssi::{FREQ_INIT_HZ, FREQ_READ_HZ, FREQ_WRITE_HZ, SsiController},
};

pub const SECTOR_SIZE: u64 = 4096;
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
const CMD_SECTOR_ERASE_4K: u8 = 0x20;
const CMD_PAGE_PROGRAM: u8 = 0x02;
const CMD_READ_DATA: u8 = 0x03;

// SR1 状态位
const SR1_WIP: u8 = 1 << 0;
const SR1_WEL: u8 = 1 << 1;

/// 已核实的 SPI NOR Flash 型号元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlashModel {
    /// 24 位大端 JEDEC ID（`[mfr << 16 | mem_type << 8 | cap]`）。
    pub jedec_id: u32,
    pub name: &'static str,
    pub capacity_bytes: u64,
    pub sector_size: u32,
    pub page_size: u32,
    /// 允许同页分次编程的最大次数（标准 NOR 均支持逐字节分次编程，上限取 256）。
    pub max_partial_writes_per_page: u32,
    pub erase_timeout_ms: u64,
    pub page_prog_timeout_ms: u64,
    /// 写保护状态寄存器编码方案。
    pub protect_scheme: ProtectScheme,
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

const fn model(jedec_id: u32, name: &'static str, capacity_mb: u64) -> FlashModel {
    FlashModel {
        jedec_id,
        name,
        capacity_bytes: capacity_mb * 1024 * 1024,
        sector_size: SECTOR_SIZE as u32,
        page_size: PAGE_SIZE as u32,
        max_partial_writes_per_page: 256,
        erase_timeout_ms: 3_000,
        page_prog_timeout_ms: 1_000,
        protect_scheme: infer_protect_scheme(jedec_id),
    }
}

/// 已核实的常见 SPI NOR Flash 型号表。
const KNOWN_MODELS: &[FlashModel] = &[
    // Winbond
    model(0xEF4014, "Winbond W25Q80", 1),
    model(0xEF4015, "Winbond W25Q16", 2),
    model(0xEF4016, "Winbond W25Q32", 4),
    model(0xEF4017, "Winbond W25Q64", 8),
    model(0xEF4018, "Winbond W25Q128", 16),
    model(0xEF4019, "Winbond W25Q256", 32),
    model(0xEF6015, "Winbond W25Q16DW", 2),
    model(0xEF6016, "Winbond W25Q32DW", 4),
    model(0xEF6017, "Winbond W25Q64DW", 8),
    model(0xEF6018, "Winbond W25Q128FW", 16),
    model(0xEF7015, "Winbond W25Q16JV-IM", 2),
    model(0xEF7016, "Winbond W25Q32JV-IM", 4),
    model(0xEF7017, "Winbond W25Q64JV-IM", 8),
    model(0xEF7018, "Winbond W25Q128JV-IM", 16),
    // GigaDevice
    model(0xC84014, "GigaDevice GD25Q80", 1),
    model(0xC84015, "GigaDevice GD25Q16", 2),
    model(0xC84016, "GigaDevice GD25Q32", 4),
    model(0xC84017, "GigaDevice GD25Q64", 8),
    model(0xC84018, "GigaDevice GD25Q128", 16),
    model(0xC84019, "GigaDevice GD25Q256", 32),
    model(0xC86016, "GigaDevice GD25LQ32", 4),
    model(0xC86017, "GigaDevice GD25LQ64", 8),
    model(0xC86018, "GigaDevice GD25LQ128", 16),
    model(0xC86514, "GigaDevice GD25WQ80E", 1),
    model(0xC86515, "GigaDevice GD25WQ16E", 2),
    model(0xC86516, "GigaDevice GD25WQ32E", 4),
    model(0xC86517, "GigaDevice GD25WQ64E", 8),
    model(0xC86518, "GigaDevice GD25WQ128E", 16),
    // Macronix
    model(0xC22015, "Macronix MX25L1606E", 2),
    model(0xC22016, "Macronix MX25L3233F", 4),
    model(0xC22017, "Macronix MX25L6433F", 8),
    model(0xC22018, "Macronix MX25L12835F", 16),
    model(0xC22019, "Macronix MX25L25645G", 32),
    model(0xC22537, "Macronix MX25U6435F", 8),
    model(0xC22538, "Macronix MX25U12835F", 16),
    // Micron / Numonyx
    model(0x20BA16, "Micron N25Q032", 4),
    model(0x20BA17, "Micron N25Q064", 8),
    model(0x20BA18, "Micron N25Q128", 16),
    model(0x20BA19, "Micron MT25QL256", 32),
    model(0x20BB17, "Micron MT25QU64", 8),
    model(0x20BB18, "Micron MT25QU128", 16),
    // XMC
    model(0x204016, "XMC XM25QH32", 4),
    model(0x204017, "XMC XM25QH64", 8),
    model(0x204018, "XMC XM25QH128", 16),
    model(0x207016, "XMC XM25QH32B", 4),
    model(0x207017, "XMC XM25QH64A", 8),
    model(0x207018, "XMC XM25QH128A", 16),
    model(0x206017, "XMC XM25QU64", 8),
    model(0x206018, "XMC XM25QU128", 16),
    // ISSI
    model(0x9D6016, "ISSI IS25LP032", 4),
    model(0x9D6017, "ISSI IS25LP064", 8),
    model(0x9D6018, "ISSI IS25LP128", 16),
    model(0x9D6019, "ISSI IS25LP256", 32),
    // Boya / Puya / Zbit / EON / FM
    model(0x684016, "Boya BY25Q32", 4),
    model(0x684017, "Boya BY25Q64", 8),
    model(0x684018, "Boya BY25Q128", 16),
    model(0x856016, "Puya P25Q32", 4),
    model(0x856017, "Puya P25Q64", 8),
    model(0x856018, "Puya P25Q128", 16),
    model(0x5E4016, "Zbit ZB25VQ32", 4),
    model(0x5E4017, "Zbit ZB25VQ64", 8),
    model(0x5E4018, "Zbit ZB25VQ128", 16),
    model(0x1C7017, "EON EN25QH64", 8),
    model(0x1C7018, "EON EN25QH128", 16),
    model(0xA14017, "FM FM25Q64", 8),
    model(0xA14018, "FM FM25Q128", 16),
];

/// 根据 24 位 JEDEC ID 查找已核实的 Flash 型号。
pub fn lookup_model(jedec_id: u32) -> Option<FlashModel> {
    KNOWN_MODELS.iter().copied().find(|m| m.jedec_id == jedec_id)
}

/// 探测 Flash JEDEC ID、校验型号表以及同页分次编程可行性。
pub fn probe(target: &mut FlashTarget, ssi: &mut SsiController) -> Result<FlashModel, DownloadError> {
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

    let model = lookup_model(jedec_id).ok_or_else(|| DownloadError::Hardware {
        stage: "flash-probe",
        addr: None,
        message: format!(
            "未识别的 SPI NOR Flash 型号: JEDEC ID={jedec_id:#08x} (raw=[{:02x}, {:02x}, {:02x}])，拒绝继续擦写",
            raw[0], raw[1], raw[2]
        ),
    })?;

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

    Ok(model)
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

/// 按实测 `rx_depth` 分段读取任意长度 Flash 数据（`0x03`，25 MHz 目标频率）。
/// 单笔长度取 `rx_depth - 1`（最小 1），避免 DW_apb_ssi 收满整深度时触发 `SR.RFF` / `RISR.RXOI` 误报。
pub fn read_data(
    target: &mut FlashTarget,
    ssi: &mut SsiController,
    start_addr: u32,
    len: usize,
) -> Result<Vec<u8>, DownloadError> {
    let mut out = Vec::with_capacity(len);
    let mut off = 0usize;
    let max_chunk = (ssi.rx_depth().saturating_sub(1)).max(1).min(65_536) as usize;
    while off < len {
        let chunk_len = (len - off).min(max_chunk);
        let cur_addr = start_addr
            .checked_add(off as u32)
            .ok_or_else(|| DownloadError::InvalidArg("读地址溢出".into()))?;
        let part = ssi.eeprom_read(
            target,
            FREQ_READ_HZ,
            CMD_READ_DATA,
            Some(cur_addr),
            chunk_len,
        )?;
        out.extend_from_slice(&part);
        off += chunk_len;
    }
    Ok(out)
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
    write_enable_checked(target, ssi, sector_base, "erase")?;
    ssi.tx_only(target, FREQ_WRITE_HZ, CMD_SECTOR_ERASE_4K, Some(sector_base), &[])?;
    wait_wip_clear(
        target,
        ssi,
        FREQ_WRITE_HZ,
        Duration::from_millis(model.erase_timeout_ms),
        "erase",
        Some(sector_base),
    )
}

/// 将 4096 字节按页边界与 `tx_depth - 4` 拆分事务写入单个扇区。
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
    let max_tx_data = (ssi.tx_depth().saturating_sub(4)) as usize;
    let prog_timeout = Duration::from_millis(model.page_prog_timeout_ms);

    let mut off = 0usize;
    while off < data.len() {
        let cur_addr = sector_base + off as u32;
        let page_rem = (PAGE_SIZE as usize) - ((cur_addr as usize) % (PAGE_SIZE as usize));
        let chunk_len = (data.len() - off).min(page_rem).min(max_tx_data);
        let slice = &data[off..off + chunk_len];

        write_enable_checked(target, ssi, cur_addr, "write")?;
        ssi.tx_only(target, FREQ_WRITE_HZ, CMD_PAGE_PROGRAM, Some(cur_addr), slice)?;
        wait_wip_clear(
            target,
            ssi,
            FREQ_WRITE_HZ,
            prog_timeout,
            "write",
            Some(cur_addr),
        )?;

        off += chunk_len;
    }
    Ok(())
}
