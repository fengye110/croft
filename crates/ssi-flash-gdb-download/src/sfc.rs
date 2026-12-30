//! 基址无关的 SFC 控制器驱动（参考 `spiburn/src/sfc.c` 与 `drv_sfc.c`）。
//!
//! 构造时接收来自 `ChipConfig`（或 `--sfc-reg-base`/`--sfc-mem-base` 覆盖）的基址：
//! - 命令寄存器（读 JEDEC ID、读/写状态、写保护解锁、4 KiB 擦除）全部按 `sfc_reg_base + offset` 访问；
//! - Flash 数据读写直接访问内存映射区 `sfc_mem_base + flash_offset`（N20 为 `0x28000000`）。

use std::time::{Duration, Instant};

use croft_cortex_m3_debug::{AccessClass, FlashTarget};

use crate::{
    DownloadError,
    chip::{ChipConfig, ensure_clk_gate_on},
    nor::{self, BLOCK_SIZE_32K, EraseChunk, FlashModel, PAGE_SIZE, SECTOR_SIZE},
    request::BusWidthMode,
    sfdp::{self, CMD_READ_SFDP, SfdpInfo},
};

// SFC 控制寄存器相对 `sfc_reg_base` 的偏移（来自 `spiburn/src/sfc.c` 与 `drv_sfc.c`）
const SFC_REG_START_OFF: u32 = 0x000;
const SFC_REG_DATA_OFF: u32 = 0x004;
const SFC_REG_CMD_OFF: u32 = 0x008;
const SFC_REG_ADDR_OFF: u32 = 0x00C;
const SFC_CTRL1_OFF: u32 = 0x010;
const SFC_CTRL2_OFF: u32 = 0x014;
const SFC_MEM_CMD_OFF: u32 = 0x020;
const SFC_MEMRD_OFF: u32 = 0x024;
const SFC_CACHE_OFF: u32 = 0x030;

// 标准 SPI NOR 命令
const CMD_WRITE_STATUS: u8 = 0x01;
const CMD_WRITE_DISABLE: u8 = 0x04;
const CMD_READ_STATUS1: u8 = 0x05;
const CMD_WRITE_ENABLE: u8 = 0x06;
const CMD_FAST_READ_1LINE: u8 = 0x0B;
const CMD_READ_CONFIG: u8 = 0x15;
const CMD_SECTOR_ERASE_4K: u8 = 0x20;
const CMD_WRITE_STATUS2: u8 = 0x31;
const CMD_READ_STATUS2: u8 = 0x35;
const CMD_FAST_READ_QUAD_OUT: u8 = 0x6B;
const CMD_READ_JEDEC_ID: u8 = 0x9F;

const SR1_WIP: u8 = 1 << 0;
const SR1_WEL: u8 = 1 << 1;

/// 等待 `SFC_REG_START` 清零的超时上限。
const SFC_CMD_TIMEOUT: Duration = Duration::from_secs(2);

#[inline]
const fn cmd_bytes(bytes: u32) -> u32 {
    (bytes * 8) << 0
}

#[inline]
const fn addr_bytes(bytes: u32) -> u32 {
    (bytes * 8) << 16
}

#[inline]
const fn addr_dummy_bytes(bytes: u32) -> u32 {
    (bytes * 8) << 24
}

#[inline]
const fn rx_bytes(bytes: u32) -> u32 {
    (bytes * 8) << 8
}

#[inline]
const fn tx_bytes(bytes: u32) -> u32 {
    (bytes * 8) << 0
}

/// 基址无关的 SFC 控制器。
#[derive(Debug, Clone)]
pub struct SfcController {
    reg_base: u32,
    mem_base: u32,
    bus_lines: u8,
    read_cmd: u8,
}

impl SfcController {
    /// 初始化 SFC 控制器：打开时钟门控并关闭 SFC Cache（总线宽度由 `negotiate_bus_width` 协商）。
    pub fn init(target: &mut FlashTarget, chip: &ChipConfig) -> Result<Self, DownloadError> {
        let reg_base = chip.sfc_reg_base.ok_or_else(|| {
            DownloadError::InvalidArg(format!("芯片 {} 未配置 sfc_reg_base", chip.name))
        })?;
        let mem_base = chip.sfc_mem_base.ok_or_else(|| {
            DownloadError::InvalidArg(format!("芯片 {} 未配置 sfc_mem_base", chip.name))
        })?;

        if let Some(gate) = chip.sfc_ahb_clk_gate {
            ensure_clk_gate_on(target, chip.sysctl_base, gate, "SFC_AHB")?;
        }
        if let Some(gate) = chip.sfc_clk_gate {
            ensure_clk_gate_on(target, chip.sysctl_base, gate, "SFC")?;
        }

        // 关闭 SFC 缓存，确保通过 `sfc_mem_base` 读回校验直达 Flash 而不是命中旧缓存。
        Self::w32(target, reg_base, SFC_CACHE_OFF, 0, "SFC_CACHE")?;

        Ok(Self {
            reg_base,
            mem_base,
            bus_lines: 1,
            read_cmd: CMD_FAST_READ_1LINE,
        })
    }

    /// 按 `BusWidthMode` 协商 SFC 读总线宽度：Auto 自动尝试 4 线 (`0x6B`) -> 2 线 (`0x3B`) -> 1 线 (`0x0B`)；
    /// 强制模式（`--4line`/`--2line`）若硬件校验不一致则直接报错。
    pub fn negotiate_bus_width(
        &mut self,
        target: &mut FlashTarget,
        model: &FlashModel,
        mode: BusWidthMode,
        quad_qe_ready: bool,
    ) -> Result<(), DownloadError> {
        let set_mem_read = |t: &mut FlashTarget, cmd: u8, lines: u8| -> Result<(), DownloadError> {
            let line_bits = match lines {
                4 => 1u32 << 18, // rd-data-quad
                2 => 1u32 << 19, // rd-data-dual
                _ => 0,
            };
            Self::w32(
                t,
                self.reg_base,
                SFC_MEM_CMD_OFF,
                (8u32 << 24) | ((cmd as u32) << 8) | 0x02,
                "SFC_MEM_CMD",
            )?;
            Self::w32(
                t,
                self.reg_base,
                SFC_MEMRD_OFF,
                line_bits | (8u32 << 12) | 24 | (1u32 << 21),
                "SFC_MEMRD",
            )
        };

        // 先切 1-line 0x0B 读取前 16 字节作为基准
        set_mem_read(target, CMD_FAST_READ_1LINE, 1)?;
        if mode == BusWidthMode::Single1Line {
            self.bus_lines = 1;
            self.read_cmd = CMD_FAST_READ_1LINE;
            return Ok(());
        }
        let ref_1line = target.read_mem(self.mem_base, 16).ok();
        let has_entropy = ref_1line
            .as_ref()
            .is_some_and(|b| b.len() == 16 && b.iter().any(|&x| x != b[0]));

        // 1) 尝试 4 线 0x6B（仅在有非平凡样本且校验一致时才启用，防止未接 IO2/IO3 误判）
        if matches!(mode, BusWidthMode::Auto | BusWidthMode::Quad4Line) {
            if model.read_4line.is_some() && quad_qe_ready {
                let cmd4 = model.read_4line.map_or(CMD_FAST_READ_QUAD_OUT, |o| o.opcode);
                set_mem_read(target, cmd4, 4)?;
                let got4 = target.read_mem(self.mem_base, 16).ok();
                let ok4 = match (&ref_1line, &got4) {
                    (Some(r1), Some(r4)) if has_entropy => r1 == r4,
                    (Some(r1), Some(r4)) if mode == BusWidthMode::Quad4Line => r1 == r4,
                    _ => false,
                };
                if ok4 {
                    self.bus_lines = 4;
                    self.read_cmd = cmd4;
                    return Ok(());
                }
            }
            if mode == BusWidthMode::Quad4Line {
                set_mem_read(target, CMD_FAST_READ_1LINE, 1)?;
                return Err(DownloadError::Hardware {
                    stage: "bus-width",
                    addr: Some(self.reg_base),
                    message: format!(
                        "SFC 强制 --4line 校验失败: {} 4 线读与 1 线基准不一致（请检查 IO2/IO3 连线与 QE 位）",
                        model.name
                    ),
                });
            }
        }

        // 2) 尝试 2 线 0x3B
        if matches!(mode, BusWidthMode::Auto | BusWidthMode::Dual2Line) {
            if let Some(op2) = model.read_2line {
                set_mem_read(target, op2.opcode, 2)?;
                let got2 = target.read_mem(self.mem_base, 16).ok();
                if let (Some(r1), Some(r2)) = (&ref_1line, &got2)
                    && r1 == r2
                {
                    self.bus_lines = 2;
                    self.read_cmd = op2.opcode;
                    return Ok(());
                }
            }
            if mode == BusWidthMode::Dual2Line {
                set_mem_read(target, CMD_FAST_READ_1LINE, 1)?;
                return Err(DownloadError::Hardware {
                    stage: "bus-width",
                    addr: Some(self.reg_base),
                    message: format!(
                        "SFC 强制 --2line 校验失败: {} 2 线读与 1 线基准不一致",
                        model.name
                    ),
                });
            }
        }

        // 3) 回退 1 线 0x0B
        set_mem_read(target, CMD_FAST_READ_1LINE, 1)?;
        self.bus_lines = 1;
        self.read_cmd = CMD_FAST_READ_1LINE;
        Ok(())
    }

    pub const fn reg_base(&self) -> u32 {
        self.reg_base
    }

    pub const fn mem_base(&self) -> u32 {
        self.mem_base
    }

    pub const fn bus_lines(&self) -> u8 {
        self.bus_lines
    }

    pub fn mode_desc(&self) -> String {
        format!("{}-line(rd={:#04x})", self.bus_lines, self.read_cmd)
    }

    /// 通过 SFC 命令寄存器读取任意偏移的 4 字节 SFDP 数据（`0x5A + 3B addr + 1B dummy`）。
    fn read_sfdp_bytes(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        len: usize,
    ) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut off = 0usize;
        while off < len {
            let n = (len - off).min(4) as u32;
            Self::w32(target, self.reg_base, SFC_REG_DATA_OFF, 0, "SFC_REG_DATA").ok()?;
            Self::w32(
                target,
                self.reg_base,
                SFC_CTRL1_OFF,
                cmd_bytes(1) | addr_bytes(3) | addr_dummy_bytes(1),
                "SFC_CTRL1",
            )
            .ok()?;
            Self::w32(
                target,
                self.reg_base,
                SFC_CTRL2_OFF,
                rx_bytes(n) | tx_bytes(0),
                "SFC_CTRL2",
            )
            .ok()?;
            Self::w32(
                target,
                self.reg_base,
                SFC_REG_ADDR_OFF,
                (addr + off as u32) << 8,
                "SFC_REG_ADDR",
            )
            .ok()?;
            self.send_cmd(target, CMD_READ_SFDP, Some(addr + off as u32)).ok()?;
            let raw = Self::r32(target, self.reg_base, SFC_REG_DATA_OFF, "SFC_REG_DATA").ok()?;
            // SFC_REG_DATA 大端移入：最高有效字节先到，按 n 字节从高位到低位提取
            for i in 0..n {
                let shift = (n - 1 - i) * 8;
                out.push(((raw >> shift) & 0xFF) as u8);
            }
            off += n as usize;
        }
        Some(out)
    }

    pub fn read_sfdp(&self, target: &mut FlashTarget) -> Option<SfdpInfo> {
        let hdr_vec = self.read_sfdp_bytes(target, 0, 16)?;
        let hdr: [u8; 16] = hdr_vec.try_into().ok()?;
        let (major, minor, ptp, dwords) = sfdp::parse_sfdp_header(&hdr)?;
        let bfpt = self.read_sfdp_bytes(target, ptp, dwords * 4)?;
        sfdp::parse_sfdp_bfpt(&hdr, major, minor, &bfpt)
    }

    /// 探测 SFC 挂载的 Flash JEDEC ID 与 SFDP，结合静态表识别型号（只读，不擅自修改写保护状态）。
    pub fn probe(&self, target: &mut FlashTarget) -> Result<(FlashModel, Option<SfdpInfo>), DownloadError> {
        let raw_id = self.reg_read(target, CMD_READ_JEDEC_ID, 3)?;
        let jedec_id = raw_id & 0x00FF_FFFF;
        let mfr = ((jedec_id >> 16) & 0xFF) as u8;
        if jedec_id == 0x000000 || jedec_id == 0xFFFFFF || mfr == 0x00 || mfr == 0xFF {
            return Err(DownloadError::Hardware {
                stage: "sfc-probe",
                addr: Some(self.reg_base),
                message: format!("SFC 读取到无效 JEDEC ID: {jedec_id:#08x}"),
            });
        }

        let sfdp_info = self.read_sfdp(target);
        let model = nor::resolve_model(jedec_id, sfdp_info.as_ref())?;
        Ok((model, sfdp_info))
    }

    /// 通过 `sfc_mem_base + start_addr` 直接读取 Flash 数据（每次最多 64 KiB，由 RSP 按 4 KiB 分包）。
    pub fn read_data(
        &self,
        target: &mut FlashTarget,
        start_addr: u32,
        len: usize,
    ) -> Result<Vec<u8>, DownloadError> {
        let mut out = Vec::with_capacity(len);
        let mut off = 0usize;
        while off < len {
            let chunk_len = (len - off).min(65_536);
            let mem_addr = self
                .mem_base
                .checked_add(start_addr)
                .and_then(|a| a.checked_add(off as u32))
                .ok_or_else(|| DownloadError::InvalidArg("SFC 映射读地址溢出".into()))?;
            let part = target
                .read_mem_classed(mem_addr, chunk_len, AccessClass::SfcWindow)
                .map_err(|e| DownloadError::Hardware {
                    stage: "sfc-read",
                    addr: Some(mem_addr),
                    message: format!("直接读取 SFC 映射内存 {mem_addr:#010x} ({chunk_len}B) 失败: {e:#}"),
                })?;
            out.extend_from_slice(&part);
            off += chunk_len;
        }
        Ok(out)
    }

    /// 按 `EraseChunk` 擦除单个块（4 KiB `0x20` / 32 KiB `0x52` / 64 KiB `0xD8`）。
    pub fn erase_block(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        chunk: EraseChunk,
    ) -> Result<(), DownloadError> {
        self.write_enable_checked(target, chunk.addr, "erase")?;
        Self::w32(
            target,
            self.reg_base,
            SFC_CTRL1_OFF,
            cmd_bytes(1) | addr_bytes(3),
            "SFC_CTRL1",
        )?;
        Self::w32(target, self.reg_base, SFC_CTRL2_OFF, rx_bytes(0), "SFC_CTRL2")?;
        Self::w32(
            target,
            self.reg_base,
            SFC_REG_ADDR_OFF,
            chunk.addr << 8,
            "SFC_REG_ADDR",
        )?;
        self.send_cmd(target, chunk.cmd, Some(chunk.addr))?;
        let timeout_ms = if chunk.size >= BLOCK_SIZE_32K {
            model.erase_timeout_ms.max(10_000)
        } else {
            model.erase_timeout_ms
        };
        self.wait_wip_clear(
            target,
            Duration::from_millis(timeout_ms),
            "erase",
            Some(chunk.addr),
        )
    }

    /// 擦除单个 4 KiB 扇区：发写使能（核对 WEL）+ 0x20 命令 + 轮询 WIP 清零。
    pub fn erase_sector_4k(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        sector_base: u32,
    ) -> Result<(), DownloadError> {
        if !sector_base.is_multiple_of(SECTOR_SIZE as u32) {
            return Err(DownloadError::InvalidArg(format!(
                "SFC 扇区擦除地址未按 4 KiB 对齐: {sector_base:#010x}"
            )));
        }
        self.erase_block(
            target,
            model,
            EraseChunk {
                addr: sector_base,
                size: SECTOR_SIZE as u32,
                cmd: CMD_SECTOR_ERASE_4K,
            },
        )
    }

    /// 连续高速写入任意长度已擦除区间：跳过全 `0xFF` 页，按 4 KiB 大块通过二进制 RSP `X` 报文
    /// 直接写入 `sfc_mem_base`（参考 `drv_sfc.c::sfc_fal_write`，每大块末尾等待一次 WIP）。
    pub fn program_region(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        start_addr: u32,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        let page_timeout = Duration::from_millis(model.page_prog_timeout_ms);
        let page_sz = PAGE_SIZE as usize;
        let mut off = 0usize;

        while off < data.len() {
            // 跳过连续全 0xFF 页（擦除后已为 0xFF）
            let page_end = (off + page_sz).min(data.len());
            if data[off..page_end].iter().all(|&b| b == 0xFF) {
                off = page_end;
                continue;
            }
            // 合并最多 4 KiB 连续非全 FF 数据为一次大块写入
            let mut end = page_end;
            while end < data.len() && (end - off) < SECTOR_SIZE as usize {
                let next_end = (end + page_sz).min(data.len());
                if data[end..next_end].iter().all(|&b| b == 0xFF) {
                    break;
                }
                end = next_end;
            }
            let flash_off = start_addr + off as u32;
            let mem_addr = self
                .mem_base
                .checked_add(flash_off)
                .ok_or_else(|| DownloadError::InvalidArg("SFC 映射写地址溢出".into()))?;
            target
                .write_mem_classed(mem_addr, &data[off..end], AccessClass::SfcWindow)
                .map_err(|e| DownloadError::Hardware {
                    stage: "write",
                    addr: Some(flash_off),
                    message: format!(
                        "直接写入 SFC 映射内存 {mem_addr:#010x} ({}B) 失败: {e:#}",
                        end - off
                    ),
                })?;
            self.wait_wip_clear(target, page_timeout, "write", Some(flash_off))?;
            off = end;
        }
        let _ = self.reg_write(target, CMD_WRITE_DISABLE, &[]);
        Ok(())
    }

    /// 将 4096 字节写入单个扇区（委托给大块通道）。
    pub fn program_sector_4k(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        sector_base: u32,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        if data.len() != SECTOR_SIZE as usize {
            return Err(DownloadError::InvalidArg(format!(
                "SFC 扇区写入长度必须为 4096，实际 {}",
                data.len()
            )));
        }
        self.program_region(target, model, sector_base, data)
    }

    /// 任务收尾：等待 Flash 空闲、发送 Write Disable 并确保 SFC Cache 关闭。
    pub fn shutdown(&self, target: &mut FlashTarget) -> Result<(), DownloadError> {
        let wip = self.wait_wip_clear(target, Duration::from_millis(500), "shutdown", None);
        let wrdi = self.reg_write(target, CMD_WRITE_DISABLE, &[]);
        let cache = Self::w32(target, self.reg_base, SFC_CACHE_OFF, 0, "SFC_CACHE");
        wip?;
        wrdi?;
        cache
    }

    pub fn read_status1(&self, target: &mut FlashTarget) -> Result<u8, DownloadError> {
        Ok((self.reg_read(target, CMD_READ_STATUS1, 1)? & 0xFF) as u8)
    }

    pub fn read_status2(&self, target: &mut FlashTarget) -> Result<u8, DownloadError> {
        Ok((self.reg_read(target, CMD_READ_STATUS2, 1)? & 0xFF) as u8)
    }

    pub fn read_config_reg(&self, target: &mut FlashTarget) -> Result<u8, DownloadError> {
        Ok((self.reg_read(target, CMD_READ_CONFIG, 1)? & 0xFF) as u8)
    }

    pub fn write_status_regs(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        bytes: &[u8],
    ) -> Result<(), DownloadError> {
        self.write_enable_checked(target, 0, "status-write")?;
        self.reg_write(target, CMD_WRITE_STATUS, bytes)?;
        self.wait_wip_clear(
            target,
            Duration::from_millis(model.page_prog_timeout_ms),
            "status-write",
            None,
        )
    }

    pub fn write_status2_reg(
        &self,
        target: &mut FlashTarget,
        model: &FlashModel,
        sr2: u8,
    ) -> Result<(), DownloadError> {
        self.write_enable_checked(target, 0, "status2-write")?;
        self.reg_write(target, CMD_WRITE_STATUS2, &[sr2])?;
        self.wait_wip_clear(
            target,
            Duration::from_millis(model.page_prog_timeout_ms),
            "status2-write",
            None,
        )
    }

    fn write_enable_checked(
        &self,
        target: &mut FlashTarget,
        addr: u32,
        stage: &'static str,
    ) -> Result<(), DownloadError> {
        self.reg_write(target, CMD_WRITE_ENABLE, &[])?;
        let sr1 = self.read_status1(target)?;
        if (sr1 & SR1_WEL) == 0 {
            return Err(DownloadError::Hardware {
                stage,
                addr: Some(addr),
                message: format!("SFC 写使能后 WEL 未置位 (SR1={sr1:#04x})，Flash 可能受写保护"),
            });
        }
        Ok(())
    }

    pub fn wait_wip_clear(
        &self,
        target: &mut FlashTarget,
        timeout: Duration,
        stage: &'static str,
        addr: Option<u32>,
    ) -> Result<(), DownloadError> {
        let deadline = Instant::now() + timeout;
        loop {
            let sr1 = self.read_status1(target)?;
            if (sr1 & SR1_WIP) == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DownloadError::Hardware {
                    stage,
                    addr,
                    message: format!("等待 SFC Flash WIP 清零超时 (SR1={sr1:#04x})"),
                });
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn send_cmd(
        &self,
        target: &mut FlashTarget,
        cmd: u8,
        addr: Option<u32>,
    ) -> Result<(), DownloadError> {
        Self::w32(
            target,
            self.reg_base,
            SFC_REG_CMD_OFF,
            (cmd as u32) << 24,
            "SFC_REG_CMD",
        )?;
        Self::w32(target, self.reg_base, SFC_REG_START_OFF, 1, "SFC_REG_START")?;

        let deadline = Instant::now() + SFC_CMD_TIMEOUT;
        loop {
            let busy = Self::r32(target, self.reg_base, SFC_REG_START_OFF, "SFC_REG_START")?;
            if busy == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DownloadError::Hardware {
                    stage: "sfc-cmd",
                    addr,
                    message: format!(
                        "等待 SFC_REG_START 清零超时 (cmd={cmd:#04x}, START={busy:#010x})"
                    ),
                });
            }
        }
    }

    fn reg_read(
        &self,
        target: &mut FlashTarget,
        cmd: u8,
        rbytes: u32,
    ) -> Result<u32, DownloadError> {
        if rbytes == 0 || rbytes > 4 {
            return Err(DownloadError::InvalidArg(format!(
                "SFC 命令读长度必须在 1..=4，实际 {rbytes}"
            )));
        }
        Self::w32(target, self.reg_base, SFC_REG_DATA_OFF, 0, "SFC_REG_DATA")?;
        Self::w32(target, self.reg_base, SFC_CTRL1_OFF, cmd_bytes(1), "SFC_CTRL1")?;
        Self::w32(
            target,
            self.reg_base,
            SFC_CTRL2_OFF,
            rx_bytes(rbytes) | tx_bytes(0),
            "SFC_CTRL2",
        )?;
        self.send_cmd(target, cmd, None)?;
        let raw = Self::r32(target, self.reg_base, SFC_REG_DATA_OFF, "SFC_REG_DATA")?;
        let mask = if rbytes == 4 {
            u32::MAX
        } else {
            (1u32 << (rbytes * 8)) - 1
        };
        Ok(raw & mask)
    }

    fn reg_write(
        &self,
        target: &mut FlashTarget,
        cmd: u8,
        data: &[u8],
    ) -> Result<(), DownloadError> {
        if data.len() > 4 {
            return Err(DownloadError::InvalidArg(format!(
                "SFC 命令写长度最多 4 字节，实际 {}",
                data.len()
            )));
        }
        Self::w32(target, self.reg_base, SFC_CTRL1_OFF, cmd_bytes(1), "SFC_CTRL1")?;
        Self::w32(
            target,
            self.reg_base,
            SFC_CTRL2_OFF,
            rx_bytes(0) | tx_bytes(data.len() as u32),
            "SFC_CTRL2",
        )?;
        if !data.is_empty() {
            let mut wdata = 0u32;
            for (i, &b) in data.iter().enumerate() {
                wdata |= (b as u32) << (24 - i * 8);
            }
            Self::w32(target, self.reg_base, SFC_REG_DATA_OFF, wdata, "SFC_REG_DATA")?;
        }
        self.send_cmd(target, cmd, None)
    }

    fn r32(
        target: &mut FlashTarget,
        base: u32,
        off: u32,
        name: &str,
    ) -> Result<u32, DownloadError> {
        let addr = base.wrapping_add(off);
        target.read32(addr).map_err(|e| DownloadError::Hardware {
            stage: "sfc",
            addr: Some(addr),
            message: format!("读 {name} ({addr:#010x}) 失败: {e:#}"),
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
                stage: "sfc",
                addr: Some(addr),
                message: format!("写 {name} ({addr:#010x}={val:#x}) 失败: {e:#}"),
            })
    }
}
