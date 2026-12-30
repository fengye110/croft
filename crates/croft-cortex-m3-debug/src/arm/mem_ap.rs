//! ADIv5 AHB MEM-AP 发现、CSW/TAR 缓存、1 KiB 分块连续读写与完成屏障。
//!
//! 严格区分访问类别：
//! - `AccessClass::Ram`：允许按 `min(剩余字数, 1 KiB TAR 边界, 位流容量)` 批量流水线读写；
//!   启用 `ORUNDETECT` 后若中途发生 WAIT，清粘滞位后从首个未确认字安全续传；非对齐头尾允许 8-bit CSW。
//! - `AccessClass::SsiDr / UartShadow / SfcWindow / Mmio`：有总线/FIFO 副作用，单笔或单窗口执行，
//!   遇到任何中途 WAIT/FAULT 绝不重放已发出的前缀，直接报告错误并标记必要状态。

use std::time::{Duration, Instant};

use super::{
    dp::{
        ABORT_CLEAR_ALL_STICKY, ABORT_ORUNERRCLR, CTRL_STICKYERR, CTRL_STICKYORUN, CTRL_WDATAERR,
        DP_CTRL_STAT, DP_RDBUFF, SwdDp, SwdWire,
    },
    swd::{SwdAck, SwdOp},
};
use crate::target::{AccessClass, LinkHealth, TargetError, TargetErrorCode};

// MEM-AP 寄存器字节偏移
const AP_CSW: u8 = 0x00;
const AP_TAR: u8 = 0x04;
const AP_DRW: u8 = 0x0C;
const AP_IDR: u8 = 0xFC;

// CSW 位字段
const CSW_SIZE_MASK: u32 = 0x7;
const CSW_SIZE_8: u32 = 0x0;
const CSW_SIZE_16: u32 = 0x1;
const CSW_SIZE_32: u32 = 0x2;

const CSW_ADDRINC_MASK: u32 = 0x3 << 4;
const CSW_ADDRINC_OFF: u32 = 0x0 << 4;
const CSW_ADDRINC_SINGLE: u32 = 0x1 << 4;

const CSW_DBGSWENABLE: u32 = 1 << 31;
const CSW_PROT_PRIV_DATA: u32 = 0x2200_0000; // HPROT[1]=Privileged, HPROT[0]=Data (常用 AHB-AP 缺省)

/// Cortex-M3 CPUID 寄存器地址与校验掩码。
pub const SCB_CPUID_ADDR: u32 = 0xE000_ED00;
pub const CORTEX_M3_CPUID_MASK: u32 = 0xFF00_FFF0;
pub const CORTEX_M3_CPUID_EXPECTED: u32 = 0x4100_C230;

/// TAR 自增不回绕的对齐边界（ADIv5 最小保证 1 KiB）。
const TAR_BOUNDARY_BYTES: u32 = 1024;
/// 批量操作遇到 WAIT 时的最大恢复次数（仅限无副作用 RAM）。
const MAX_RAM_BATCH_RETRIES: usize = 32;

/// 绑定到单个 AHB MEM-AP 的访问控制器。
pub struct MemAp {
    ap_sel: u8,
    idr: u32,
    csw_template: u32,
    csw_cache: Option<u32>,
    tar_cache: Option<u32>,
    supports_byte_access: bool,
    supports_halfword_access: bool,
    cpuid: u32,
}

impl MemAp {
    /// 扫描 AP 0..=7，识别唯一的 Cortex-M3 AHB-AP 并校验 CPUID（`0xE000ED00`）。
    pub fn discover_cortex_m3<W: SwdWire>(
        dp: &mut SwdDp<W>,
        preferred_ap: Option<u8>,
        deadline: Instant,
    ) -> Result<Self, TargetError> {
        let candidates_to_scan: Vec<u8> = match preferred_ap {
            Some(ap) => vec![ap],
            None => (0u8..8u8).collect(),
        };

        let mut found: Vec<Self> = Vec::new();
        let mut last_cpuid: Option<u32> = None;

        for ap_sel in candidates_to_scan {
            // 读取 AP IDR（APBANKSEL=0xF, reg=0xFC），posted read 需 RDBUFF
            let Ok(_) = dp.ap_read(ap_sel, AP_IDR, deadline) else {
                let _ = dp.clear_sticky_after_error(deadline);
                continue;
            };
            let Ok(idr) = dp.read_rdbuff(deadline) else {
                let _ = dp.clear_sticky_after_error(deadline);
                continue;
            };
            if idr == 0 {
                continue;
            }
            // ADIv5 IDR: Class [16:13] == 0b1000 (MEM-AP), Type [3:0] == 0b0001 (AHB-AP)
            let class = (idr >> 13) & 0x0F;
            let ap_type = idr & 0x0F;
            if class != 0x8 || ap_type != 0x1 {
                continue;
            }

            // 读取当前 CSW 作为模板，保留芯片默认 Prot/Cache/MasterType 位
            let Ok(_) = dp.ap_read(ap_sel, AP_CSW, deadline) else {
                let _ = dp.clear_sticky_after_error(deadline);
                continue;
            };
            let Ok(orig_csw) = dp.read_rdbuff(deadline) else {
                let _ = dp.clear_sticky_after_error(deadline);
                continue;
            };
            let base_csw = if orig_csw != 0 {
                (orig_csw & !(CSW_SIZE_MASK | CSW_ADDRINC_MASK)) | CSW_DBGSWENABLE
            } else {
                CSW_DBGSWENABLE | CSW_PROT_PRIV_DATA
            };

            let mut ap = Self {
                ap_sel,
                idr,
                csw_template: base_csw,
                csw_cache: None,
                tar_cache: None,
                supports_byte_access: false,
                supports_halfword_access: false,
                cpuid: 0,
            };

            // 探测是否支持 8-bit 字节与 16-bit 半字访问（写 CSW Size 后回读核验）
            let byte_csw = (ap.csw_template & !(CSW_SIZE_MASK | CSW_ADDRINC_MASK))
                | CSW_SIZE_8
                | CSW_ADDRINC_SINGLE;
            if dp.ap_write(ap_sel, AP_CSW, byte_csw, deadline).is_ok()
                && dp.ap_read(ap_sel, AP_CSW, deadline).is_ok()
                && let Ok(rb) = dp.read_rdbuff(deadline)
            {
                ap.supports_byte_access = (rb & CSW_SIZE_MASK) == CSW_SIZE_8;
            }
            let half_csw = (ap.csw_template & !(CSW_SIZE_MASK | CSW_ADDRINC_MASK))
                | CSW_SIZE_16
                | CSW_ADDRINC_SINGLE;
            if dp.ap_write(ap_sel, AP_CSW, half_csw, deadline).is_ok()
                && dp.ap_read(ap_sel, AP_CSW, deadline).is_ok()
                && let Ok(rb) = dp.read_rdbuff(deadline)
            {
                ap.supports_halfword_access = (rb & CSW_SIZE_MASK) == CSW_SIZE_16;
            }
            let _ = dp.clear_sticky_after_error(deadline);
            ap.invalidate_caches();

            // 经候选 AP 读 0xE000ED00 核验 Cortex-M3 CPUID
            match ap.read32(dp, SCB_CPUID_ADDR, deadline) {
                Ok(cpuid) => {
                    last_cpuid = Some(cpuid);
                    if (cpuid & CORTEX_M3_CPUID_MASK) == CORTEX_M3_CPUID_EXPECTED {
                        ap.cpuid = cpuid;
                        found.push(ap);
                    }
                }
                Err(_) => {
                    let _ = dp.clear_sticky_after_error(deadline);
                }
            }
        }

        match found.len() {
            0 => {
                if let Some(cpuid) = last_cpuid {
                    Err(TargetError::new(
                        TargetErrorCode::WrongCore,
                        format!(
                            "目标核心不是 Cortex-M3: 读到 CPUID={cpuid:#010x}（期望 (CPUID & {CORTEX_M3_CPUID_MASK:#010x}) == {CORTEX_M3_CPUID_EXPECTED:#010x}）"
                        ),
                    ))
                } else {
                    Err(TargetError::new(
                        TargetErrorCode::WrongCore,
                        "未在 AP 0..7 中发现可访问 Cortex-M3 的 AHB MEM-AP（请检查目标上电、复位及 SWD 连接）",
                    ))
                }
            }
            1 => Ok(found.remove(0)),
            n => Err(TargetError::new(
                TargetErrorCode::AmbiguousProbe,
                format!("扫描到 {n} 个 Cortex-M3 AHB-AP，首版仅支持单核目标，请显式指定 APSEL"),
            )),
        }
    }

    pub const fn ap_sel(&self) -> u8 {
        self.ap_sel
    }

    pub const fn idr(&self) -> u32 {
        self.idr
    }

    pub const fn cpuid(&self) -> u32 {
        self.cpuid
    }

    pub fn invalidate_caches(&mut self) {
        self.csw_cache = None;
        self.tar_cache = None;
    }

    /// 单字 32-bit 对齐读取（优先在单条 `0xCF` 中合并 `AP_TAR + AP_DRW + DP_RDBUFF`，减少 USB 往返）。
    pub fn read32<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        deadline: Instant,
    ) -> Result<u32, TargetError> {
        if !addr.is_multiple_of(4) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("read32 地址未 4 字节对齐: {addr:#010x}"),
            ));
        }
        self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_OFF, deadline)?;
        let select_bank0 = (self.ap_sel as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        const SINGLE_IDLE: usize = 4;
        let need_tar = self.tar_cache != Some(addr);
        let needed_frames = if need_tar { 3 } else { 2 };
        if dp.max_frames_per_batch_with_idle(SINGLE_IDLE) >= needed_frames {
            let mut ops = Vec::with_capacity(needed_frames);
            if need_tar {
                ops.push(SwdOp::Write {
                    ap: true,
                    addr: AP_TAR,
                    value: addr,
                });
            }
            ops.push(SwdOp::Read {
                ap: true,
                addr: AP_DRW,
            });
            ops.push(SwdOp::Read {
                ap: false,
                addr: DP_RDBUFF,
            });
            let batch = dp.execute_batch(&ops, SINGLE_IDLE, deadline)?;
            if let Some(err_idx) = batch.first_error_index {
                let err_frame = batch.frames[err_idx];
                if err_frame.ack == SwdAck::Wait {
                    dp.write_abort(ABORT_ORUNERRCLR, deadline)?;
                    let rdbuff_idx = ops.len() - 1;
                    if err_idx == rdbuff_idx {
                        // AP_DRW 已收到 ACK=OK，总线读已在途：绝不重发 AP_DRW，仅排空 RDBUFF
                        self.tar_cache = Some(addr);
                        return dp.read_rdbuff(deadline);
                    }
                    // AP_TAR 或 AP_DRW 收到 WAIT（尚未启动总线读）：核对无粘滞错后回退单步重试
                    let cs = dp.dp_read(DP_CTRL_STAT, deadline)?;
                    if (cs & (CTRL_STICKYERR | CTRL_WDATAERR)) != 0 {
                        let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                        self.invalidate_caches();
                        return Err(TargetError::new(
                            TargetErrorCode::SwdFault,
                            format!("read32 @{addr:#010x} WAIT 后检测到粘滞错误 (CTRL/STAT={cs:#010x})"),
                        ));
                    }
                    self.tar_cache = None;
                } else {
                    let cs = dp.clear_sticky_after_error(deadline).unwrap_or(0);
                    self.invalidate_caches();
                    let code = match err_frame.ack {
                        SwdAck::Fault => TargetErrorCode::SwdFault,
                        SwdAck::Ok => TargetErrorCode::BadParity,
                        SwdAck::Wait => TargetErrorCode::WaitTimeout,
                        SwdAck::ProtocolError(_) => TargetErrorCode::ProtocolError,
                    };
                    return Err(TargetError::new(
                        code,
                        format!(
                            "read32 @{addr:#010x} 第 {err_idx} 帧失败 (ack={:?}, parity_ok={}, CTRL/STAT={cs:#010x})",
                            err_frame.ack, err_frame.parity_ok
                        ),
                    ));
                }
            } else {
                self.tar_cache = Some(addr);
                return Ok(batch.frames[ops.len() - 1].data);
            }
        }

        // 回退单步路径（预算极小或前导帧遇 WAIT）
        self.set_tar(dp, addr, deadline)?;
        let _ = dp.ap_read(self.ap_sel, AP_DRW, deadline)?;
        let val = dp.read_rdbuff(deadline)?;
        Ok(val)
    }

    /// 单字 32-bit 对齐写入（优先在单条 `0xCF` 中合并 `AP_TAR + AP_DRW + DP_RDBUFF + DP_CTRL_STAT`，减少 USB 往返）。
    pub fn write32<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        value: u32,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if !addr.is_multiple_of(4) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("write32 地址未 4 字节对齐: {addr:#010x}"),
            ));
        }
        self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_OFF, deadline)?;
        let select_bank0 = (self.ap_sel as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        const SINGLE_IDLE: usize = 4;
        let need_tar = self.tar_cache != Some(addr);
        let needed_frames = if need_tar { 4 } else { 3 };
        if dp.max_frames_per_batch_with_idle(SINGLE_IDLE) >= needed_frames {
            let mut ops = Vec::with_capacity(needed_frames);
            if need_tar {
                ops.push(SwdOp::Write {
                    ap: true,
                    addr: AP_TAR,
                    value: addr,
                });
            }
            let drw_idx = ops.len();
            ops.push(SwdOp::Write {
                ap: true,
                addr: AP_DRW,
                value,
            });
            ops.push(SwdOp::Read {
                ap: false,
                addr: DP_RDBUFF,
            });
            ops.push(SwdOp::Read {
                ap: false,
                addr: DP_CTRL_STAT,
            });
            let batch = dp.execute_batch(&ops, SINGLE_IDLE, deadline)?;
            if let Some(err_idx) = batch.first_error_index {
                let err_frame = batch.frames[err_idx];
                if err_frame.ack == SwdAck::Wait {
                    dp.write_abort(ABORT_ORUNERRCLR, deadline)?;
                    if err_idx > drw_idx {
                        // AP_DRW 已收到 ACK=OK（写已在途）：绝不重发 AP_DRW，仅完成屏障并检查粘滞错
                        self.tar_cache = Some(addr);
                        let _ = dp.read_rdbuff(deadline)?;
                        dp.check_sticky_ok(deadline)?;
                        return Ok(());
                    }
                    // AP_TAR 或 AP_DRW 收到 WAIT（写尚未受理）：确认无粘滞错后回退单步重试
                    let cs = dp.dp_read(DP_CTRL_STAT, deadline)?;
                    if (cs & (CTRL_STICKYERR | CTRL_WDATAERR)) != 0 {
                        let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                        self.invalidate_caches();
                        return Err(TargetError::new(
                            TargetErrorCode::SwdFault,
                            format!("write32 @{addr:#010x} WAIT 后检测到粘滞错误 (CTRL/STAT={cs:#010x})"),
                        ));
                    }
                    self.tar_cache = None;
                } else {
                    let cs = dp.clear_sticky_after_error(deadline).unwrap_or(0);
                    self.invalidate_caches();
                    let code = match err_frame.ack {
                        SwdAck::Fault => TargetErrorCode::SwdFault,
                        SwdAck::Ok => TargetErrorCode::BadParity,
                        SwdAck::Wait => TargetErrorCode::WaitTimeout,
                        SwdAck::ProtocolError(_) => TargetErrorCode::ProtocolError,
                    };
                    return Err(TargetError::new(
                        code,
                        format!(
                            "write32 @{addr:#010x} 第 {err_idx} 帧失败 (ack={:?}, parity_ok={}, CTRL/STAT={cs:#010x})",
                            err_frame.ack, err_frame.parity_ok
                        ),
                    ));
                }
            } else {
                let cs = batch.frames[ops.len() - 1].data;
                if (cs & (CTRL_STICKYERR | CTRL_STICKYORUN | CTRL_WDATAERR)) != 0 {
                    let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                    self.invalidate_caches();
                    return Err(TargetError::new(
                        TargetErrorCode::SwdFault,
                        format!("write32 @{addr:#010x} 完成后检测到粘滞错误 (CTRL/STAT={cs:#010x})"),
                    ));
                }
                self.tar_cache = Some(addr);
                return Ok(());
            }
        }

        // 回退单步路径（预算极小或前导帧遇 WAIT）
        self.set_tar(dp, addr, deadline)?;
        dp.ap_write(self.ap_sel, AP_DRW, value, deadline)?;
        // 写完成屏障：通过 RDBUFF 强制等待上笔 AP 写结束并核对粘滞错误
        let _ = dp.read_rdbuff(deadline)?;
        Ok(())
    }

    /// 连续 32-bit 字读取（遵守 1 KiB TAR 边界与 posted-read RDBUFF 排空）。
    pub fn read_words<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        start_addr: u32,
        count: usize,
        class: AccessClass,
        deadline: Instant,
    ) -> Result<Vec<u32>, TargetError> {
        if !start_addr.is_multiple_of(4) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("read_words 地址未 4 字节对齐: {start_addr:#010x}"),
            ));
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        let byte_len = (count as u64)
            .checked_mul(4)
            .ok_or_else(|| TargetError::new(TargetErrorCode::UnsupportedAccess, "read_words 长度溢出"))?;
        if (start_addr as u64).checked_add(byte_len).is_none_or(|e| e > (1u64 << 32)) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("read_words 区间 [{start_addr:#010x} + {byte_len}) 超出 32 位地址空间"),
            ));
        }

        if count == 1 {
            return Ok(vec![self.read32(dp, start_addr, deadline)?]);
        }

        self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
        let select_bank0 = (self.ap_sel as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        let mut out = Vec::with_capacity(count);
        let mut done = 0usize;
        // 外设总线在相邻帧间加入 8 个空闲周期避免 APB 桥背压 WAIT；普通 RAM 走 0 空闲全速流水线
        let mut inter_idle = if class.is_side_effect_free_ram() {
            0
        } else {
            8
        };
        let mut retry_count = 0usize;

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ReadRole {
            Tar,
            Prime,
            Data,
            Flush,
        }

        while done < count {
            let max_frames = dp.max_frames_per_batch_with_idle(inter_idle);
            let mut ops = Vec::with_capacity(max_frames);
            let mut roles = Vec::with_capacity(max_frames);
            let batch_start_addr = start_addr.wrapping_add((done as u32) * 4);
            let mut planned = 0usize;

            // 单条 0xCF 合并 AP_TAR 与一个或多个 1 KiB 子段（外设限单段，RAM 填满单包预算）
            while done + planned < count {
                let seg_addr = start_addr.wrapping_add(((done + planned) as u32) * 4);
                let words_to_1k =
                    ((TAR_BOUNDARY_BYTES - (seg_addr & (TAR_BOUNDARY_BYTES - 1))) / 4) as usize;
                // 每个子段至少需要 3 帧：1 AP_TAR + >=1 AP_DRW + 1 DP_RDBUFF
                let rem_frames = max_frames.saturating_sub(ops.len());
                if rem_frames < 3 {
                    break;
                }
                let seg_words = (count - done - planned)
                    .min(words_to_1k)
                    .min(rem_frames - 2);
                if seg_words == 0 {
                    break;
                }

                ops.push(SwdOp::Write {
                    ap: true,
                    addr: AP_TAR,
                    value: seg_addr,
                });
                roles.push(ReadRole::Tar);
                for i in 0..seg_words {
                    ops.push(SwdOp::Read {
                        ap: true,
                        addr: AP_DRW,
                    });
                    roles.push(if i == 0 {
                        ReadRole::Prime
                    } else {
                        ReadRole::Data
                    });
                }
                ops.push(SwdOp::Read {
                    ap: false,
                    addr: DP_RDBUFF,
                });
                roles.push(ReadRole::Flush);
                planned += seg_words;

                if !class.is_side_effect_free_ram() {
                    break;
                }
            }

            if planned == 0 {
                // 极端极小预算（max_frames < 3）回退单字读
                let cur_addr = start_addr.wrapping_add((done as u32) * 4);
                out.push(self.read32(dp, cur_addr, deadline)?);
                done += 1;
                self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
                dp.write_select(select_bank0, deadline)?;
                continue;
            }

            let batch = dp.execute_batch(&ops, inter_idle, deadline)?;
            self.tar_cache = None;

            if let Some(err_idx) = batch.first_error_index {
                let err_frame = batch.frames[err_idx];
                if err_frame.ack == SwdAck::Wait
                    && retry_count < MAX_RAM_BATCH_RETRIES
                    && Instant::now() < deadline
                {
                    dp.write_abort(ABORT_ORUNERRCLR, deadline)?;
                    let cs = dp.dp_read(DP_CTRL_STAT, deadline)?;
                    if (cs & (CTRL_STICKYERR | CTRL_WDATAERR)) != 0 {
                        let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                        self.invalidate_caches();
                        dp.mark_health(LinkHealth::OutcomeUnknown);
                        return Err(TargetError::new(
                            TargetErrorCode::SwdFault,
                            format!(
                                "批量读 ({class:?}) @{batch_start_addr:#010x} 遇到 WAIT 后检测到 STICKYERR/WDATAERR (CTRL/STAT={cs:#010x})"
                            ),
                        ));
                    }
                    let mut confirmed = 0usize;
                    let mut inflight = false;
                    for i in 0..err_idx {
                        match roles[i] {
                            ReadRole::Tar => inflight = false,
                            ReadRole::Prime => inflight = true,
                            ReadRole::Data => {
                                out.push(batch.frames[i].data);
                                confirmed += 1;
                                inflight = true;
                            }
                            ReadRole::Flush => {
                                out.push(batch.frames[i].data);
                                confirmed += 1;
                                inflight = false;
                            }
                        }
                    }
                    if inflight {
                        // 单笔 DP_RDBUFF 排空最后一笔已启动（ACK=OK）但未读出的总线读，不触发新 AP 读
                        out.push(dp.read_rdbuff(deadline)?);
                        confirmed += 1;
                    }
                    done += confirmed;
                    retry_count += 1;
                    inter_idle = if inter_idle == 0 {
                        4
                    } else {
                        (inter_idle * 2).min(64)
                    };
                    dp.invalidate_caches();
                    self.invalidate_caches();
                    self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
                    dp.write_select(select_bank0, deadline)?;
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }

                // FAULT / BadParity / 非法 ACK / 重试耗尽：绝不重放，清理粘滞位后报错
                let cs = dp.clear_sticky_after_error(deadline).unwrap_or(0);
                self.invalidate_caches();
                let confirmed_words = roles[..err_idx]
                    .iter()
                    .filter(|r| matches!(r, ReadRole::Data | ReadRole::Flush))
                    .count();
                let fail_addr = batch_start_addr.wrapping_add((confirmed_words as u32) * 4);
                let code = match err_frame.ack {
                    SwdAck::Wait => TargetErrorCode::WaitTimeout,
                    SwdAck::Fault => TargetErrorCode::SwdFault,
                    SwdAck::Ok => TargetErrorCode::BadParity,
                    SwdAck::ProtocolError(_) => TargetErrorCode::ProtocolError,
                };
                return Err(TargetError::new(
                    code,
                    format!(
                        "批量读 ({class:?}) @{batch_start_addr:#010x} 第 {err_idx} 帧失败 (fail_addr={fail_addr:#010x}, ack={:?}, parity_ok={}, CTRL/STAT={cs:#010x})",
                        err_frame.ack, err_frame.parity_ok
                    ),
                ));
            }

            // 全部帧 OK 且 parity 正确：收集所有 Data 与 Flush 帧
            for (i, &role) in roles.iter().enumerate() {
                if matches!(role, ReadRole::Data | ReadRole::Flush) {
                    out.push(batch.frames[i].data);
                }
            }
            done += planned;
            retry_count = 0;
        }

        Ok(out)
    }

    /// 连续 32-bit 字写入（遵守 1 KiB TAR 边界、批尾 RDBUFF 完成屏障与副作用隔离）。
    pub fn write_words<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        start_addr: u32,
        words: &[u32],
        class: AccessClass,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if !start_addr.is_multiple_of(4) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("write_words 地址未 4 字节对齐: {start_addr:#010x}"),
            ));
        }
        if words.is_empty() {
            return Ok(());
        }
        let byte_len = (words.len() as u64)
            .checked_mul(4)
            .ok_or_else(|| TargetError::new(TargetErrorCode::UnsupportedAccess, "write_words 长度溢出"))?;
        if (start_addr as u64).checked_add(byte_len).is_none_or(|e| e > (1u64 << 32)) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("write_words 区间 [{start_addr:#010x} + {byte_len}) 超出 32 位地址空间"),
            ));
        }

        if words.len() == 1 {
            return self.write32(dp, start_addr, words[0], deadline);
        }

        self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
        let select_bank0 = (self.ap_sel as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        let mut done = 0usize;
        let mut inter_idle = if class.is_side_effect_free_ram() {
            0
        } else {
            8
        };
        let mut retry_count = 0usize;

        while done < words.len() {
            let max_frames = dp.max_frames_per_batch_with_idle(inter_idle);
            // 批尾预留 2 帧：DP_RDBUFF 完成屏障 + DP_CTRL_STAT 粘滞错误核对
            let body_budget = max_frames.saturating_sub(2);
            let mut ops = Vec::with_capacity(max_frames);
            let mut is_drw = Vec::with_capacity(max_frames);
            let batch_start_addr = start_addr.wrapping_add((done as u32) * 4);
            let mut planned = 0usize;

            // 单条 0xCF 合并 AP_TAR 与一个或多个 1 KiB 子段（外设限单段，RAM 填满单包预算）
            while done + planned < words.len() {
                let seg_addr = start_addr.wrapping_add(((done + planned) as u32) * 4);
                let words_to_1k =
                    ((TAR_BOUNDARY_BYTES - (seg_addr & (TAR_BOUNDARY_BYTES - 1))) / 4) as usize;
                let rem_body = body_budget.saturating_sub(ops.len());
                if rem_body < 2 {
                    break;
                }
                let seg_words = (words.len() - done - planned)
                    .min(words_to_1k)
                    .min(rem_body - 1);
                if seg_words == 0 {
                    break;
                }

                ops.push(SwdOp::Write {
                    ap: true,
                    addr: AP_TAR,
                    value: seg_addr,
                });
                is_drw.push(false);
                for &w in &words[done + planned..done + planned + seg_words] {
                    ops.push(SwdOp::Write {
                        ap: true,
                        addr: AP_DRW,
                        value: w,
                    });
                    is_drw.push(true);
                }
                planned += seg_words;

                if !class.is_side_effect_free_ram() {
                    break;
                }
            }

            if planned == 0 {
                // 极端极小预算回退单字写
                let cur_addr = start_addr.wrapping_add((done as u32) * 4);
                self.write32(dp, cur_addr, words[done], deadline)?;
                done += 1;
                self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
                dp.write_select(select_bank0, deadline)?;
                continue;
            }

            let body_frames = ops.len();
            ops.push(SwdOp::Read {
                ap: false,
                addr: DP_RDBUFF,
            });
            is_drw.push(false);
            ops.push(SwdOp::Read {
                ap: false,
                addr: DP_CTRL_STAT,
            });
            is_drw.push(false);

            let batch = dp.execute_batch(&ops, inter_idle, deadline)?;
            self.tar_cache = None;

            if let Some(err_idx) = batch.first_error_index {
                let err_frame = batch.frames[err_idx];
                // 收到 WAIT 时按 ADIv5 ORUNDETECT 精确跳过已确认前缀并从首个未接收帧续写（绝不重放）：
                if err_frame.ack == SwdAck::Wait
                    && retry_count < MAX_RAM_BATCH_RETRIES
                    && Instant::now() < deadline
                {
                    let confirmed = is_drw[..err_idx].iter().filter(|&&b| b).count();
                    dp.write_abort(ABORT_ORUNERRCLR, deadline)?;
                    let _ = dp.read_rdbuff(deadline)?;
                    let cs = dp.dp_read(DP_CTRL_STAT, deadline)?;
                    if (cs & (CTRL_STICKYERR | CTRL_WDATAERR)) != 0 {
                        let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                        self.invalidate_caches();
                        dp.mark_health(LinkHealth::OutcomeUnknown);
                        return Err(TargetError::new(
                            TargetErrorCode::SwdFault,
                            format!(
                                "批量写 ({class:?}) @{batch_start_addr:#010x} 遇到 WAIT 后检测到 STICKYERR/WDATAERR (CTRL/STAT={cs:#010x})"
                            ),
                        ));
                    }
                    done += confirmed;
                    if err_idx >= body_frames {
                        retry_count = 0;
                    } else {
                        retry_count += 1;
                        inter_idle = if inter_idle == 0 {
                            4
                        } else {
                            (inter_idle * 2).min(64)
                        };
                        std::thread::sleep(Duration::from_micros(200));
                    }
                    dp.invalidate_caches();
                    self.invalidate_caches();
                    self.set_csw(dp, CSW_SIZE_32, CSW_ADDRINC_SINGLE, deadline)?;
                    dp.write_select(select_bank0, deadline)?;
                    continue;
                }

                // FAULT / BadParity / 非法 ACK / 重试耗尽：绝不盲目重放，记录失败点并标 OutcomeUnknown
                let cs = dp.clear_sticky_after_error(deadline).unwrap_or(0);
                self.invalidate_caches();
                if !class.is_side_effect_free_ram() {
                    dp.mark_health(LinkHealth::OutcomeUnknown);
                }
                let confirmed = is_drw[..err_idx].iter().filter(|&&b| b).count();
                let fail_addr = batch_start_addr.wrapping_add((confirmed as u32) * 4);
                let code = if !class.is_side_effect_free_ram() {
                    TargetErrorCode::OutcomeUnknown
                } else {
                    match err_frame.ack {
                        SwdAck::Wait => TargetErrorCode::WaitTimeout,
                        SwdAck::Fault => TargetErrorCode::SwdFault,
                        SwdAck::Ok => TargetErrorCode::BadParity,
                        SwdAck::ProtocolError(_) => TargetErrorCode::ProtocolError,
                    }
                };
                return Err(TargetError::new(
                    code,
                    format!(
                        "批量写 ({class:?}) @{batch_start_addr:#010x} 第 {err_idx} 帧失败 (fail_addr={fail_addr:#010x}, ack={:?}, CTRL/STAT={cs:#010x}，禁止自动重放)",
                        err_frame.ack
                    ),
                ));
            }

            // 校验批尾 CTRL/STAT 无延迟写入粘滞错误
            let cs = batch.frames[body_frames + 1].data;
            let err_bits = cs & (CTRL_STICKYERR | CTRL_STICKYORUN | CTRL_WDATAERR);
            if err_bits != 0 {
                let _ = dp.write_abort(ABORT_CLEAR_ALL_STICKY, deadline);
                self.invalidate_caches();
                dp.mark_health(LinkHealth::OutcomeUnknown);
                return Err(TargetError::new(
                    TargetErrorCode::SwdFault,
                    format!(
                        "批量写 ({class:?}) @{batch_start_addr:#010x} ({planned} words) 批尾屏障检测到延迟粘滞错误: CTRL/STAT={cs:#010x}"
                    ),
                ));
            }

            done += planned;
            retry_count = 0;
        }

        Ok(())
    }

    /// 读取任意字节长度内存（对齐主体走高速 32-bit 批读，非对齐头尾在允许时走 8-bit 通道）。
    pub fn read_mem<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        len: usize,
        class: AccessClass,
        deadline: Instant,
    ) -> Result<Vec<u8>, TargetError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        if (addr as u64).checked_add(len as u64).is_none_or(|e| e > (1u64 << 32)) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("read_mem 区间 [{addr:#010x} + {len}) 超出 32 位地址空间"),
            ));
        }

        let mut out = Vec::with_capacity(len);
        let mut cur = addr;
        let mut rem = len;

        // 1. 非 4 字节对齐头部
        let head = (cur as usize) & 3;
        if head != 0 {
            let take = (4 - head).min(rem);
            self.read_unaligned_subword(dp, cur, take, class, &mut out, deadline)?;
            cur = cur.wrapping_add(take as u32);
            rem -= take;
        }

        // 2. 4 字节对齐主体
        let aligned_words = rem / 4;
        if aligned_words > 0 {
            let words = self.read_words(dp, cur, aligned_words, class, deadline)?;
            for w in words {
                out.extend_from_slice(&w.to_le_bytes());
            }
            let bytes = aligned_words * 4;
            cur = cur.wrapping_add(bytes as u32);
            rem -= bytes;
        }

        // 3. 尾部剩余 < 4 字节
        if rem > 0 {
            self.read_unaligned_subword(dp, cur, rem, class, &mut out, deadline)?;
        }

        Ok(out)
    }

    /// 写入任意字节长度内存（对齐主体走高速 32-bit 批写，非对齐头尾仅在允许时走 8-bit 通道或普通 RAM 读改写）。
    pub fn write_mem<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        data: &[u8],
        class: AccessClass,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if data.is_empty() {
            return Ok(());
        }
        if (addr as u64).checked_add(data.len() as u64).is_none_or(|e| e > (1u64 << 32)) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("write_mem 区间 [{addr:#010x} + {}) 超出 32 位地址空间", data.len()),
            ));
        }

        let mut cur = addr;
        let mut off = 0usize;

        // 1. 非 4 字节对齐头部
        let head = (cur as usize) & 3;
        if head != 0 {
            let take = (4 - head).min(data.len() - off);
            self.write_unaligned_subword(dp, cur, &data[off..off + take], class, deadline)?;
            cur = cur.wrapping_add(take as u32);
            off += take;
        }

        // 2. 4 字节对齐主体
        let aligned_words = (data.len() - off) / 4;
        if aligned_words > 0 {
            let mut words = Vec::with_capacity(aligned_words);
            for chunk in data[off..off + aligned_words * 4].chunks_exact(4) {
                words.push(u32::from_le_bytes(chunk.try_into().unwrap()));
            }
            self.write_words(dp, cur, &words, class, deadline)?;
            let bytes = aligned_words * 4;
            cur = cur.wrapping_add(bytes as u32);
            off += bytes;
        }

        // 3. 尾部剩余 < 4 字节
        if off < data.len() {
            self.write_unaligned_subword(dp, cur, &data[off..], class, deadline)?;
        }

        Ok(())
    }

    fn read_unaligned_subword<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        len: usize,
        class: AccessClass,
        out: &mut Vec<u8>,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if self.supports_halfword_access && len == 2 && addr.is_multiple_of(2) {
            self.set_csw(dp, CSW_SIZE_16, CSW_ADDRINC_OFF, deadline)?;
            self.set_tar(dp, addr, deadline)?;
            let _ = dp.ap_read(self.ap_sel, AP_DRW, deadline)?;
            let word = dp.read_rdbuff(deadline)?;
            let lane = ((addr & 3) * 8) as u32;
            let hw = ((word >> lane) & 0xFFFF) as u16;
            out.extend_from_slice(&hw.to_le_bytes());
            return Ok(());
        }
        if self.supports_byte_access {
            self.set_csw(dp, CSW_SIZE_8, CSW_ADDRINC_OFF, deadline)?;
            for i in 0..len {
                let a = addr.wrapping_add(i as u32);
                self.set_tar(dp, a, deadline)?;
                let _ = dp.ap_read(self.ap_sel, AP_DRW, deadline)?;
                let word = dp.read_rdbuff(deadline)?;
                // ADIv5 字节通道位于 (addr & 3) * 8
                let lane = ((a & 3) * 8) as u32;
                out.push(((word >> lane) & 0xFF) as u8);
            }
            return Ok(());
        }
        if !class.is_side_effect_free_ram() && class != AccessClass::SfcWindow {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("外设/受限区域 ({class:?}) @{addr:#010x} 禁止通过扩大 32-bit 读模拟非对齐访问"),
            ));
        }
        let aligned = addr & !3;
        let word = self.read32(dp, aligned, deadline)?;
        let bytes = word.to_le_bytes();
        let lane = (addr & 3) as usize;
        out.extend_from_slice(&bytes[lane..lane + len]);
        Ok(())
    }

    fn write_unaligned_subword<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        bytes: &[u8],
        class: AccessClass,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if self.supports_halfword_access
            && bytes.len() == 2
            && addr.is_multiple_of(2)
            && class != AccessClass::SfcWindow
        {
            self.set_csw(dp, CSW_SIZE_16, CSW_ADDRINC_OFF, deadline)?;
            self.set_tar(dp, addr, deadline)?;
            let lane = ((addr & 3) * 8) as u32;
            let hw = u16::from_le_bytes([bytes[0], bytes[1]]) as u32;
            dp.ap_write(self.ap_sel, AP_DRW, hw << lane, deadline)?;
            let _ = dp.read_rdbuff(deadline)?;
            dp.check_sticky_ok(deadline)?;
            return Ok(());
        }
        if self.supports_byte_access && class != AccessClass::SfcWindow {
            self.set_csw(dp, CSW_SIZE_8, CSW_ADDRINC_OFF, deadline)?;
            for (i, &b) in bytes.iter().enumerate() {
                let a = addr.wrapping_add(i as u32);
                self.set_tar(dp, a, deadline)?;
                let lane = ((a & 3) * 8) as u32;
                let drw_val = (b as u32) << lane;
                dp.ap_write(self.ap_sel, AP_DRW, drw_val, deadline)?;
            }
            let _ = dp.read_rdbuff(deadline)?;
            dp.check_sticky_ok(deadline)?;
            return Ok(());
        }
        if !class.is_side_effect_free_ram() {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("非 RAM 区域 ({class:?}) @{addr:#010x} 禁止使用读改写模拟非对齐写"),
            ));
        }
        let aligned = addr & !3;
        let mut word_bytes = self.read32(dp, aligned, deadline)?.to_le_bytes();
        let lane = (addr & 3) as usize;
        word_bytes[lane..lane + bytes.len()].copy_from_slice(bytes);
        self.write32(dp, aligned, u32::from_le_bytes(word_bytes), deadline)
    }

    fn set_csw<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        size_bits: u32,
        addrinc_bits: u32,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        let want = (self.csw_template & !(CSW_SIZE_MASK | CSW_ADDRINC_MASK))
            | size_bits
            | addrinc_bits;
        if self.csw_cache == Some(want) {
            return Ok(());
        }
        dp.ap_write(self.ap_sel, AP_CSW, want, deadline)?;
        self.csw_cache = Some(want);
        Ok(())
    }

    fn set_tar<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        addr: u32,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if self.tar_cache == Some(addr) {
            return Ok(());
        }
        dp.ap_write(self.ap_sel, AP_TAR, addr, deadline)?;
        self.tar_cache = Some(addr);
        Ok(())
    }

    #[allow(dead_code)]
    const fn _keep_size16_const() -> u32 {
        CSW_SIZE_16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        arm::swd::{SWD_FRAME_BITS, build_swd_request, parity_u32},
        jlink::stream::SwdBitStream,
    };
    use std::collections::VecDeque;

    /// 构造精确模拟 J-Link 0xCF 采样边沿（+8 ACK, +11 Data, +43 Parity）的响应位流。
    fn synth_wire_resp(bits: usize, frames: &[(usize, SwdAck, u32, bool)]) -> Vec<u8> {
        let mut buf = vec![0u8; bits.div_ceil(8)];
        let mut set_bit = |pos: usize, v: bool| {
            if v {
                buf[pos >> 3] |= 1u8 << (pos & 7);
            }
        };
        for &(start, ack, data, force_bad_parity) in frames {
            let ack_bits = match ack {
                SwdAck::Ok => 0b001u8,
                SwdAck::Wait => 0b010u8,
                SwdAck::Fault => 0b100u8,
                SwdAck::ProtocolError(v) => v & 0x7,
            };
            for i in 0..3 {
                set_bit(start + 8 + i, ((ack_bits >> i) & 1) != 0);
            }
            for i in 0..32 {
                set_bit(start + 11 + i, ((data >> i) & 1) != 0);
            }
            let par = parity_u32(data) ^ force_bad_parity;
            set_bit(start + 43, par);
        }
        buf
    }

    struct ScriptedWire {
        max_bits: usize,
        replies: VecDeque<Vec<u8>>,
        calls: usize,
    }

    impl ScriptedWire {
        fn new(replies: Vec<Vec<u8>>) -> Self {
            Self {
                max_bits: 4080,
                replies: replies.into(),
                calls: 0,
            }
        }
    }

    impl SwdWire for ScriptedWire {
        fn max_swd_bits(&self) -> usize {
            self.max_bits
        }
        fn swd_io(&mut self, _stream: &SwdBitStream, _deadline: Instant) -> Result<Vec<u8>, TargetError> {
            self.calls += 1;
            Ok(self.replies.pop_front().expect("unexpected swd_io call"))
        }
        fn is_desynced(&self) -> bool {
            false
        }
    }

    #[test]
    fn dpidr_request_byte_is_0xa5() {
        assert_eq!(build_swd_request(false, true, 0x00), 0xA5);
        assert!(!parity_u32(0x2BA0_1477));
        assert!(parity_u32(0x0000_0001));
    }

    #[test]
    fn read_words_crosses_1k_boundary_and_drains_posted_pipeline() {
        // 从 0x2000_03FC 读 3 字：单条 0xCF 自动拆为两段并合并 AP_TAR：
        // 段 1 (1 字 @ 0x2000_03FC): TAR, DRW(prime), RDBUFF(0x1111_1111)
        // 段 2 (2 字 @ 0x2000_0400): TAR, DRW(prime), DRW(0x2222_2222), RDBUFF(0x3333_3333)
        let dl = Instant::now() + Duration::from_secs(2);
        let ok_single = |val: u32| synth_wire_resp(SWD_FRAME_BITS + 8, &[(0, SwdAck::Ok, val, false)]);
        let batch_7f = synth_wire_resp(
            SWD_FRAME_BITS * 7 + 8,
            &[
                (0, SwdAck::Ok, 0, false),                         // TAR(0x2000_03FC)
                (SWD_FRAME_BITS, SwdAck::Ok, 0xAAAA_AAAA, false),  // DRW(prime)
                (SWD_FRAME_BITS * 2, SwdAck::Ok, 0x1111_1111, false), // RDBUFF -> W0
                (SWD_FRAME_BITS * 3, SwdAck::Ok, 0, false),        // TAR(0x2000_0400)
                (SWD_FRAME_BITS * 4, SwdAck::Ok, 0xDEAD_BEEF, false), // DRW(prime)
                (SWD_FRAME_BITS * 5, SwdAck::Ok, 0x2222_2222, false), // DRW -> W1
                (SWD_FRAME_BITS * 6, SwdAck::Ok, 0x3333_3333, false), // RDBUFF -> W2
            ],
        );
        let wire = ScriptedWire::new(vec![
            // set_csw(32, SINGLE): write SELECT=0, write AP_CSW
            ok_single(0),
            ok_single(0),
            // 单条 0xCF 完成跨 1 KiB 的两段共 3 字读取
            batch_7f,
        ]);
        let mut dp = SwdDp::new(wire);
        let mut ap = MemAp {
            ap_sel: 0,
            idr: 0x2477_0011,
            csw_template: CSW_DBGSWENABLE | CSW_PROT_PRIV_DATA,
            csw_cache: None,
            tar_cache: None,
            supports_byte_access: true,
            supports_halfword_access: true,
            cpuid: 0x412F_C230,
        };
        let words = ap.read_words(&mut dp, 0x2000_03FC, 3, AccessClass::Ram, dl).unwrap();
        assert_eq!(words, vec![0x1111_1111, 0x2222_2222, 0x3333_3333]);
        assert_eq!(dp.wire().calls, 3);
    }

    #[test]
    fn ssi_dr_write_wait_mid_batch_resumes_without_replay_and_fault_stops() {
        let dl = Instant::now() + Duration::from_secs(2);
        let ok_single = |val: u32| synth_wire_resp(SWD_FRAME_BITS + 8, &[(0, SwdAck::Ok, val, false)]);
        let stride = SWD_FRAME_BITS + 8;

        // 1. 3 字写入（单包 6 帧：TAR, DRW0, DRW1, DRW2, RDBUFF, CTRL/STAT）在 DRW1 (第 2 帧) 遇 WAIT：
        //    DRW0 已 ACK=OK 绝不重放，仅从 DRW1 续写剩余 2 字（5 帧：TAR, DRW1, DRW2, RDBUFF, CTRL/STAT）
        let wait_mid = synth_wire_resp(
            stride * 6 + 8,
            &[
                (0, SwdAck::Ok, 0, false),          // TAR
                (stride, SwdAck::Ok, 0, false),     // DRW0 (OK)
                (stride * 2, SwdAck::Wait, 0, false), // DRW1 (WAIT)
                (stride * 3, SwdAck::Fault, 0, false),
                (stride * 4, SwdAck::Fault, 0, false),
                (stride * 5, SwdAck::Fault, 0, false),
            ],
        );
        // 续写时 inter_idle 翻倍为 16（stride=62），5 帧全部 OK
        let stride2 = SWD_FRAME_BITS + 16;
        let ok_tail = synth_wire_resp(
            stride2 * 5 + 8,
            &[
                (0, SwdAck::Ok, 0, false),                 // TAR (0x3000_6064)
                (stride2, SwdAck::Ok, 0, false),           // DRW1
                (stride2 * 2, SwdAck::Ok, 0, false),       // DRW2
                (stride2 * 3, SwdAck::Ok, 0, false),       // RDBUFF
                (stride2 * 4, SwdAck::Ok, 0xF000_0001, false), // CTRL/STAT 无错误
            ],
        );
        let wire_ok = ScriptedWire::new(vec![
            ok_single(0),           // SELECT=0
            ok_single(0),           // CSW
            wait_mid,               // TAR+DRW0 OK，DRW1 WAIT
            ok_single(0),           // ABORT(ORUNERRCLR)
            ok_single(0),           // RDBUFF
            ok_single(0xF000_0001), // CTRL/STAT 无 STICKYERR/WDATAERR
            ok_single(0),           // 重设 SELECT=0
            ok_single(0),           // 重设 CSW
            ok_tail,                // 续写 TAR(0x3000_6064) + 剩余 2 字成功
        ]);
        let mut dp_ok = SwdDp::new(wire_ok);
        let mut ap_ok = MemAp {
            ap_sel: 0,
            idr: 0x2477_0011,
            csw_template: CSW_DBGSWENABLE | CSW_PROT_PRIV_DATA,
            csw_cache: None,
            tar_cache: None,
            supports_byte_access: true,
            supports_halfword_access: true,
            cpuid: 0x412F_C230,
        };
        ap_ok
            .write_words(&mut dp_ok, 0x3000_6060, &[1, 2, 3], AccessClass::SsiDr, dl)
            .unwrap();
        assert_eq!(dp_ok.health(), LinkHealth::Healthy);

        // 2. 中途遇 FAULT 绝不重放，立即返回 OutcomeUnknown
        let fault_mid = synth_wire_resp(
            stride * 6 + 8,
            &[
                (0, SwdAck::Ok, 0, false),
                (stride, SwdAck::Ok, 0, false),
                (stride * 2, SwdAck::Fault, 0, false),
                (stride * 3, SwdAck::Fault, 0, false),
                (stride * 4, SwdAck::Fault, 0, false),
                (stride * 5, SwdAck::Fault, 0, false),
            ],
        );
        let wire_fault = ScriptedWire::new(vec![
            ok_single(0),           // SELECT=0
            ok_single(0),           // CSW
            fault_mid,              // 批量写遇中途 FAULT
            ok_single(0xF000_0021), // clear_sticky 读 CTRL/STAT
            ok_single(0),           // clear_sticky 写 ABORT
        ]);
        let mut dp_fault = SwdDp::new(wire_fault);
        let mut ap_fault = MemAp {
            ap_sel: 0,
            idr: 0x2477_0011,
            csw_template: CSW_DBGSWENABLE | CSW_PROT_PRIV_DATA,
            csw_cache: None,
            tar_cache: None,
            supports_byte_access: true,
            supports_halfword_access: true,
            cpuid: 0x412F_C230,
        };
        let err = ap_fault
            .write_words(&mut dp_fault, 0x3000_6060, &[1, 2, 3], AccessClass::SsiDr, dl)
            .unwrap_err();
        assert_eq!(err.code, TargetErrorCode::OutcomeUnknown);
        assert_eq!(dp_fault.health(), LinkHealth::OutcomeUnknown);
    }

    #[test]
    fn read32_and_write32_merge_single_cf_and_handle_wait_without_replay() {
        let dl = Instant::now() + Duration::from_secs(2);
        let ok_single = |val: u32| synth_wire_resp(SWD_FRAME_BITS + 8, &[(0, SwdAck::Ok, val, false)]);
        let stride = SWD_FRAME_BITS + 4;

        // 1. read32 未命中 TAR(3帧) -> 命中 TAR(2帧) -> RDBUFF 遇 WAIT 不重发 AP_DRW
        let r_3f = synth_wire_resp(
            stride * 3 + 8,
            &[
                (0, SwdAck::Ok, 0, false),
                (stride, SwdAck::Ok, 0, false),
                (stride * 2, SwdAck::Ok, 0xCAFE_BABE, false),
            ],
        );
        let r_2f = synth_wire_resp(
            stride * 2 + 8,
            &[
                (0, SwdAck::Ok, 0, false),
                (stride, SwdAck::Ok, 0x1234_5678, false),
            ],
        );
        let r_2f_wait_rdbuff = synth_wire_resp(
            stride * 2 + 8,
            &[
                (0, SwdAck::Ok, 0, false),    // AP_DRW OK（总线读已在途）
                (stride, SwdAck::Wait, 0, false), // DP_RDBUFF WAIT
            ],
        );
        // 2. write32 命中 TAR(3帧: DRW + RDBUFF + CTRL/STAT) -> 正常成功；
        //    再测 RDBUFF 遇 WAIT 不重发 AP_DRW；再测批尾 CTRL/STAT 检出 STICKYERR 返回 SwdFault
        let w_3f_ok = synth_wire_resp(
            stride * 3 + 8,
            &[
                (0, SwdAck::Ok, 0, false),
                (stride, SwdAck::Ok, 0, false),
                (stride * 2, SwdAck::Ok, 0xF000_0001, false),
            ],
        );
        let w_3f_wait_rdbuff = synth_wire_resp(
            stride * 3 + 8,
            &[
                (0, SwdAck::Ok, 0, false),        // AP_DRW OK（写已在途）
                (stride, SwdAck::Wait, 0, false), // DP_RDBUFF WAIT
                (stride * 2, SwdAck::Fault, 0, false),
            ],
        );
        let w_3f_sticky = synth_wire_resp(
            stride * 3 + 8,
            &[
                (0, SwdAck::Ok, 0, false),
                (stride, SwdAck::Ok, 0, false),
                (stride * 2, SwdAck::Ok, 0xF000_0021, false), // STICKYERR=1
            ],
        );

        let wire = ScriptedWire::new(vec![
            ok_single(0),           // set_csw -> SELECT=0
            ok_single(0),           // set_csw -> CSW
            r_3f,                   // read32(0x3000_6028) 3 帧
            r_2f,                   // read32(0x3000_6028) 命中 tar_cache 2 帧
            r_2f_wait_rdbuff,       // read32(0x3000_6028) RDBUFF 遇 WAIT
            ok_single(0),           // ABORT(ORUNERRCLR)
            ok_single(0x9988_7766), // 单笔 DP_RDBUFF 取回在途读（零重发 AP_DRW）
            w_3f_ok,                // write32(0x3000_6028) 命中 tar_cache 3 帧成功
            w_3f_wait_rdbuff,       // write32(0x3000_6028) RDBUFF 遇 WAIT
            ok_single(0),           // ABORT(ORUNERRCLR)
            ok_single(0),           // 单笔 DP_RDBUFF 等待写完成
            ok_single(0xF000_0001), // check_sticky_ok 读 CTRL/STAT 正常
            w_3f_sticky,            // write32 批尾检出 STICKYERR
            ok_single(0),           // ABORT(CLEAR_ALL_STICKY)
        ]);
        let mut dp = SwdDp::new(wire);
        let mut ap = MemAp {
            ap_sel: 0,
            idr: 0x2477_0011,
            csw_template: CSW_DBGSWENABLE | CSW_PROT_PRIV_DATA,
            csw_cache: None,
            tar_cache: None,
            supports_byte_access: true,
            supports_halfword_access: true,
            cpuid: 0x412F_C230,
        };

        assert_eq!(ap.read32(&mut dp, 0x3000_6028, dl).unwrap(), 0xCAFE_BABE);
        assert_eq!(ap.read32(&mut dp, 0x3000_6028, dl).unwrap(), 0x1234_5678);
        assert_eq!(ap.read32(&mut dp, 0x3000_6028, dl).unwrap(), 0x9988_7766);
        ap.write32(&mut dp, 0x3000_6028, 0x55AA_0011, dl).unwrap();
        ap.write32(&mut dp, 0x3000_6028, 0x55AA_0022, dl).unwrap();
        let err = ap.write32(&mut dp, 0x3000_6028, 0x55AA_0033, dl).unwrap_err();
        assert_eq!(err.code, TargetErrorCode::SwdFault);
    }
}
