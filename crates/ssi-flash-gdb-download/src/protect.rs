//! SPI NOR Flash 硬件写保护（`--unlock` 无条件解除、`--lock-size`/`--lock-offset` 最小保护区求解）。
//!
//! 根据不同 Flash 型号的状态寄存器位布局（Winbond SEC/TB/BP/CMP、GigaDevice BP4..0/CMP、
//! Macronix BP3..0/TB、Micron/ISSI BP3..0/TB），枚举全部合法硬件保护区间，自动选择能完全
//! 覆盖 `[lock_offset, lock_offset + lock_size)` 的最小保护配置，并在写入后回读校验。

use crate::{
    DownloadError,
    nor::{FlashModel, MAX_3BYTE_END_ADDR},
};

/// 常见 SPI NOR Flash 的状态寄存器写保护编码方案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectScheme {
    /// Winbond W25Q / XMC XM25Q / Boya / Puya / Zbit / FM：
    /// SR1 = `[SRP0(7), SEC(6), TB(5), BP2(4), BP1(3), BP0(2), WEL(1), WIP(0)]`
    /// SR2 = `[..., CMP(6), ..., QE(1), SRP1(0)]`
    WinbondSecTbBp3Cmp,
    /// GigaDevice GD25Q / GD25LQ / GD25WQ（含 N20 SFC 板载 `GD25WQ16E`）：
    /// SR1 = `[SRP0(7), BP4=TB(6), BP3=SEC(5), BP2(4), BP1(3), BP0(2), WEL(1), WIP(0)]`
    /// SR2 = `[..., CMP(6), ..., QE(1), SRP1(0)]`
    GigaDeviceBp4To0Cmp,
    /// Macronix MX25L / MX25U：
    /// SR1 = `[SRWD(7), QE(6), BP3(5), BP2(4), BP1(3), BP0(2), WEL(1), WIP(0)]`
    /// CR  = `[..., TB(3), ...]`（仅 64 KiB 块粒度，写时保留 SR1.QE）
    MacronixBp3Tb,
    /// Micron N25Q/MT25Q / ISSI IS25LP / EON EN25QH：
    /// SR1 = `[SRWD(7), BP3(6), TB(5), BP2(4), BP1(3), BP0(2), WEL(1), WIP(0)]`（仅 64 KiB 块粒度）
    MicronBp3Tb,
}

/// 选定的一套硬件写保护方案（精确描述寄存器值与实际锁定区间）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSelection {
    pub req_offset: u64,
    pub req_size: u64,
    pub actual_start: u64,
    pub actual_end: u64,
    pub sr1_mask: u8,
    pub sr1_value: u8,
    pub sr2_mask: u8,
    pub sr2_value: u8,
    pub uses_sr2: bool,
    pub uses_cr: bool,
    pub is_bottom: bool,
    pub cmp: bool,
    pub desc: String,
}

impl LockSelection {
    pub const fn actual_size(&self) -> u64 {
        self.actual_end.saturating_sub(self.actual_start)
    }
}

/// 无条件解锁结果报告。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnlockReport {
    pub before_sr1: u8,
    pub before_sr2: Option<u8>,
    pub after_sr1: u8,
    pub after_sr2: Option<u8>,
}

/// 加锁结果报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockReport {
    pub selection: LockSelection,
    pub before_sr1: u8,
    pub before_sr2: Option<u8>,
    pub after_sr1: u8,
    pub after_sr2: Option<u8>,
}

/// `--relock` 在解锁前保存的原始状态寄存器写保护快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedLockState {
    pub scheme: ProtectScheme,
    pub sr1: u8,
    pub sr2: Option<u8>,
}

impl SavedLockState {
    /// 快照中是否原本存在非零写保护位。
    pub const fn has_protection(&self) -> bool {
        match self.scheme {
            ProtectScheme::WinbondSecTbBp3Cmp | ProtectScheme::GigaDeviceBp4To0Cmp => {
                (self.sr1 & 0xFC) != 0
                    || match self.sr2 {
                        Some(s2) => (s2 & 0x41) != 0,
                        None => false,
                    }
            }
            ProtectScheme::MacronixBp3Tb => (self.sr1 & 0xBC) != 0,
            ProtectScheme::MicronBp3Tb => (self.sr1 & 0xFC) != 0,
        }
    }
}

/// `--relock` 恢复原写保护配置的结果报告。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelockReport {
    pub saved: SavedLockState,
    pub before_restore_sr1: u8,
    pub before_restore_sr2: Option<u8>,
    pub after_sr1: u8,
    pub after_sr2: Option<u8>,
}

/// 状态寄存器抽象 I/O，由 SSI 与 SFC 两种控制器各自实现。
pub trait StatusRegIo {
    fn read_sr1(&mut self) -> Result<u8, DownloadError>;
    fn read_sr2(&mut self) -> Result<u8, DownloadError>;
    fn read_cr(&mut self) -> Result<u8, DownloadError>;
    fn write_sr_multi(&mut self, model: &FlashModel, bytes: &[u8]) -> Result<(), DownloadError>;
    fn write_sr2(&mut self, model: &FlashModel, sr2: u8) -> Result<(), DownloadError>;
}

/// 内部候选保护项。
#[derive(Debug, Clone)]
struct Candidate {
    start: u64,
    end: u64,
    sr1_mask: u8,
    sr1_value: u8,
    sr2_mask: u8,
    sr2_value: u8,
    uses_sr2: bool,
    uses_cr: bool,
    is_bottom: bool,
    cmp: bool,
    desc: String,
}

impl Candidate {
    fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

/// 根据已探测 Flash 型号与请求的 `[lock_offset, lock_offset + lock_size)`，
/// 自动计算能完整覆盖目标区间的最小硬件保护配置。
pub fn plan_lock(
    model: &FlashModel,
    lock_offset: u64,
    lock_size: u64,
) -> Result<LockSelection, DownloadError> {
    if lock_size == 0 {
        return Err(DownloadError::InvalidArg("lock-size 不能为 0".into()));
    }
    let req_end = lock_offset
        .checked_add(lock_size)
        .ok_or_else(|| DownloadError::InvalidArg("lock-offset + lock-size 溢出".into()))?;
    let max_end = model.capacity_bytes.min(MAX_3BYTE_END_ADDR);
    if req_end > max_end {
        return Err(DownloadError::Hardware {
            stage: "lock-plan",
            addr: u32::try_from(lock_offset).ok(),
            message: format!(
                "请求保护区间 [{lock_offset:#x}..{req_end:#x}) 超出型号 {} 有效容量上限 {max_end:#x}",
                model.name
            ),
        });
    }

    let cap = model.capacity_bytes;
    let candidates = enumerate_candidates(model.protect_scheme, cap);
    let best = candidates
        .into_iter()
        .filter(|c| c.start <= lock_offset && c.end >= req_end && c.len() > 0)
        .min_by_key(|c| (c.len(), u8::from(c.cmp), u8::from(!c.is_bottom), c.start))
        .ok_or_else(|| DownloadError::Hardware {
            stage: "lock-plan",
            addr: u32::try_from(lock_offset).ok(),
            message: format!(
                "型号 {} 无可覆盖 [{lock_offset:#x}..{req_end:#x}) 的硬件写保护组合",
                model.name
            ),
        })?;

    Ok(LockSelection {
        req_offset: lock_offset,
        req_size: lock_size,
        actual_start: best.start,
        actual_end: best.end,
        sr1_mask: best.sr1_mask,
        sr1_value: best.sr1_value,
        sr2_mask: best.sr2_mask,
        sr2_value: best.sr2_value,
        uses_sr2: best.uses_sr2,
        uses_cr: best.uses_cr,
        is_bottom: best.is_bottom,
        cmp: best.cmp,
        desc: best.desc,
    })
}

/// 读取并保存当前 Flash 状态寄存器写保护快照（供 `--relock` 烧录完成后原样恢复）。
pub fn snapshot_lock_state(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
) -> Result<SavedLockState, DownloadError> {
    let sr1 = io.read_sr1()?;
    let sr2 = match model.protect_scheme {
        ProtectScheme::WinbondSecTbBp3Cmp | ProtectScheme::GigaDeviceBp4To0Cmp => {
            Some(io.read_sr2()?)
        }
        ProtectScheme::MacronixBp3Tb => Some(io.read_cr()?),
        ProtectScheme::MicronBp3Tb => None,
    };
    Ok(SavedLockState {
        scheme: model.protect_scheme,
        sr1,
        sr2,
    })
}

/// 按 `snapshot_lock_state` 保存的原始配置恢复状态寄存器写保护位（保留 `QE` 等功能位）并回读核验。
pub fn restore_lock_state(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
    saved: &SavedLockState,
) -> Result<RelockReport, DownloadError> {
    match saved.scheme {
        ProtectScheme::WinbondSecTbBp3Cmp | ProtectScheme::GigaDeviceBp4To0Cmp => {
            let before_restore_sr1 = io.read_sr1()?;
            let before_restore_sr2 = io.read_sr2()?;
            let saved_sr2 = saved.sr2.unwrap_or(before_restore_sr2);
            // 精确恢复保护相关位（SR1 bit 7..2、SR2 bit 6 & bit 0），保留当前 QE 等无关功能位
            let target_sr1 = (before_restore_sr1 & !0xFC) | (saved.sr1 & 0xFC);
            let target_sr2 = (before_restore_sr2 & !0x41) | (saved_sr2 & 0x41);

            write_sr1_sr2_verified(io, model, target_sr1, target_sr2, 0xFC, 0x41, "relock")?;
            let after_sr1 = io.read_sr1()?;
            let after_sr2 = io.read_sr2()?;
            Ok(RelockReport {
                saved: *saved,
                before_restore_sr1,
                before_restore_sr2: Some(before_restore_sr2),
                after_sr1,
                after_sr2: Some(after_sr2),
            })
        }
        ProtectScheme::MacronixBp3Tb => {
            let before_restore_sr1 = io.read_sr1()?;
            let before_restore_cr = io.read_cr()?;
            let saved_cr = saved.sr2.unwrap_or(before_restore_cr);
            let target_sr1 = (before_restore_sr1 & !0xBC) | (saved.sr1 & 0xBC);
            let target_cr = (before_restore_cr & !0x08) | (saved_cr & 0x08);
            io.write_sr_multi(model, &[target_sr1, target_cr])?;
            let after_sr1 = io.read_sr1()?;
            let after_cr = io.read_cr()?;
            if (after_sr1 & 0xBC) != (saved.sr1 & 0xBC) || (after_cr & 0x08) != (saved_cr & 0x08) {
                return Err(DownloadError::Hardware {
                    stage: "relock",
                    addr: None,
                    message: format!(
                        "恢复写保护回读不符 (Macronix): 期望 SR1={target_sr1:#04x} CR={target_cr:#04x}，实际 SR1={after_sr1:#04x} CR={after_cr:#04x}"
                    ),
                });
            }
            Ok(RelockReport {
                saved: *saved,
                before_restore_sr1,
                before_restore_sr2: Some(before_restore_cr),
                after_sr1,
                after_sr2: Some(after_cr),
            })
        }
        ProtectScheme::MicronBp3Tb => {
            let before_restore_sr1 = io.read_sr1()?;
            let target_sr1 = (before_restore_sr1 & !0xFC) | (saved.sr1 & 0xFC);
            io.write_sr_multi(model, &[target_sr1])?;
            let after_sr1 = io.read_sr1()?;
            if (after_sr1 & 0xFC) != (saved.sr1 & 0xFC) {
                return Err(DownloadError::Hardware {
                    stage: "relock",
                    addr: None,
                    message: format!(
                        "恢复写保护回读不符: 期望 SR1={target_sr1:#04x}，实际 SR1={after_sr1:#04x}"
                    ),
                });
            }
            Ok(RelockReport {
                saved: *saved,
                before_restore_sr1,
                before_restore_sr2: None,
                after_sr1,
                after_sr2: None,
            })
        }
    }
}

/// 无条件移除目标 Flash 的全部写保护位（保留 `QE` 等功能位），并回读确认。
pub fn unlock_flash(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
) -> Result<UnlockReport, DownloadError> {
    match model.protect_scheme {
        ProtectScheme::WinbondSecTbBp3Cmp | ProtectScheme::GigaDeviceBp4To0Cmp => {
            let before_sr1 = io.read_sr1()?;
            let before_sr2 = io.read_sr2()?;
            // 清除 SR1 的 SRP0(7)/bit6..bit2 全部保护位；清除 SR2 的 CMP(6) 与 SRP1(0)，保留 QE(1) 等位
            let target_sr1 = before_sr1 & !0xFC;
            let target_sr2 = before_sr2 & !0x41;

            write_sr1_sr2_verified(io, model, target_sr1, target_sr2, 0xFC, 0x41, "unlock")?;
            let after_sr1 = io.read_sr1()?;
            let after_sr2 = io.read_sr2()?;
            Ok(UnlockReport {
                before_sr1,
                before_sr2: Some(before_sr2),
                after_sr1,
                after_sr2: Some(after_sr2),
            })
        }
        ProtectScheme::MacronixBp3Tb => {
            let before_sr1 = io.read_sr1()?;
            let before_cr = io.read_cr()?;
            // 保留 SR1.QE(bit 6)，清除 SRWD(7) 与 BP3..0(5..2)
            let target_sr1 = before_sr1 & !0xBC;
            io.write_sr_multi(model, &[target_sr1, before_cr])?;
            let after_sr1 = io.read_sr1()?;
            if (after_sr1 & 0xBC) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "unlock",
                    addr: None,
                    message: format!(
                        "无条件解除写保护校验失败 (Macronix): SR1 期望保护位全 0，实际 {after_sr1:#04x}（可能被硬件 WP#/SRWD 锁定）"
                    ),
                });
            }
            Ok(UnlockReport {
                before_sr1,
                before_sr2: Some(before_cr),
                after_sr1,
                after_sr2: Some(io.read_cr()?),
            })
        }
        ProtectScheme::MicronBp3Tb => {
            let before_sr1 = io.read_sr1()?;
            let target_sr1 = before_sr1 & !0xFC;
            io.write_sr_multi(model, &[target_sr1])?;
            let after_sr1 = io.read_sr1()?;
            if (after_sr1 & 0xFC) != 0 {
                return Err(DownloadError::Hardware {
                    stage: "unlock",
                    addr: None,
                    message: format!(
                        "无条件解除写保护校验失败: SR1 期望保护位全 0，实际 {after_sr1:#04x}"
                    ),
                });
            }
            Ok(UnlockReport {
                before_sr1,
                before_sr2: None,
                after_sr1,
                after_sr2: None,
            })
        }
    }
}

/// 按 `plan_lock` 自动求解最小保护区并写入状态寄存器，回读核验生效。
pub fn lock_flash(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
    lock_offset: u64,
    lock_size: u64,
) -> Result<LockReport, DownloadError> {
    let selection = plan_lock(model, lock_offset, lock_size)?;

    if selection.uses_sr2 {
        let before_sr1 = io.read_sr1()?;
        let before_sr2 = io.read_sr2()?;
        let target_sr1 = (before_sr1 & !selection.sr1_mask) | (selection.sr1_value & selection.sr1_mask);
        let target_sr2 = (before_sr2 & !selection.sr2_mask) | (selection.sr2_value & selection.sr2_mask);

        write_sr1_sr2_verified(
            io,
            model,
            target_sr1,
            target_sr2,
            selection.sr1_mask,
            selection.sr2_mask,
            "lock",
        )?;
        let after_sr1 = io.read_sr1()?;
        let after_sr2 = io.read_sr2()?;
        Ok(LockReport {
            selection,
            before_sr1,
            before_sr2: Some(before_sr2),
            after_sr1,
            after_sr2: Some(after_sr2),
        })
    } else if selection.uses_cr {
        let before_sr1 = io.read_sr1()?;
        let before_cr = io.read_cr()?;
        let target_sr1 = (before_sr1 & !selection.sr1_mask) | (selection.sr1_value & selection.sr1_mask);
        let target_cr = (before_cr & !selection.sr2_mask) | (selection.sr2_value & selection.sr2_mask);
        io.write_sr_multi(model, &[target_sr1, target_cr])?;
        let after_sr1 = io.read_sr1()?;
        let after_cr = io.read_cr()?;
        if (after_sr1 & selection.sr1_mask) != (selection.sr1_value & selection.sr1_mask)
            || (after_cr & selection.sr2_mask) != (selection.sr2_value & selection.sr2_mask)
        {
            return Err(DownloadError::Hardware {
                stage: "lock",
                addr: u32::try_from(lock_offset).ok(),
                message: format!(
                    "写保护设置回读不符: 期望 SR1={target_sr1:#04x} CR={target_cr:#04x}，实际 SR1={after_sr1:#04x} CR={after_cr:#04x}"
                ),
            });
        }
        Ok(LockReport {
            selection,
            before_sr1,
            before_sr2: Some(before_cr),
            after_sr1,
            after_sr2: Some(after_cr),
        })
    } else {
        let before_sr1 = io.read_sr1()?;
        let target_sr1 = (before_sr1 & !selection.sr1_mask) | (selection.sr1_value & selection.sr1_mask);
        io.write_sr_multi(model, &[target_sr1])?;
        let after_sr1 = io.read_sr1()?;
        if (after_sr1 & selection.sr1_mask) != (selection.sr1_value & selection.sr1_mask) {
            return Err(DownloadError::Hardware {
                stage: "lock",
                addr: u32::try_from(lock_offset).ok(),
                message: format!(
                    "写保护设置回读不符: 期望 SR1={target_sr1:#04x}，实际 SR1={after_sr1:#04x}"
                ),
            });
        }
        Ok(LockReport {
            selection,
            before_sr1,
            before_sr2: None,
            after_sr1,
            after_sr2: None,
        })
    }
}

/// 兼容新旧 Winbond / GigaDevice 芯片的 SR1+SR2 写入与回读校验：
/// 先用 `0x01` 写 2 字节 `[sr1, sr2]`；若读回 SR2 与期望不符（如仅支持 `0x31` 单独写 SR2 的版本），
/// 则再补发一次 `0x31` 写 `sr2` 并重新回读确认。
fn write_sr1_sr2_verified(
    io: &mut impl StatusRegIo,
    model: &FlashModel,
    target_sr1: u8,
    target_sr2: u8,
    sr1_mask: u8,
    sr2_mask: u8,
    stage: &'static str,
) -> Result<(), DownloadError> {
    io.write_sr_multi(model, &[target_sr1, target_sr2])?;
    let mut got_sr1 = io.read_sr1()?;
    let mut got_sr2 = io.read_sr2()?;

    if (got_sr2 & sr2_mask) != (target_sr2 & sr2_mask) {
        io.write_sr2(model, target_sr2)?;
        got_sr2 = io.read_sr2()?;
    }
    if (got_sr1 & sr1_mask) != (target_sr1 & sr1_mask) {
        // 某些器件在 2 字节 0x01 被忽略时，单独 1 字节 0x01 可生效
        io.write_sr_multi(model, &[target_sr1])?;
        got_sr1 = io.read_sr1()?;
    }

    if (got_sr1 & sr1_mask) != (target_sr1 & sr1_mask)
        || (got_sr2 & sr2_mask) != (target_sr2 & sr2_mask)
    {
        return Err(DownloadError::Hardware {
            stage,
            addr: None,
            message: format!(
                "状态寄存器回读不符: 期望 SR1={target_sr1:#04x}(mask {sr1_mask:#04x}) SR2={target_sr2:#04x}(mask {sr2_mask:#04x})，实际 SR1={got_sr1:#04x} SR2={got_sr2:#04x}（请检查硬件 WP#/SRP 锁定状态）"
            ),
        });
    }
    Ok(())
}

/// 枚举指定保护方案与 Flash 容量下的全部硬件合法非空保护区间。
fn enumerate_candidates(scheme: ProtectScheme, cap: u64) -> Vec<Candidate> {
    let mut out = Vec::new();
    match scheme {
        ProtectScheme::WinbondSecTbBp3Cmp => {
            // SR1: [SRP0(7), SEC(6), TB(5), BP2..0(4..2)], SR2: [CMP(6), ..., SRP1(0)]
            let push_wb = |out: &mut Vec<Candidate>,
                           sec: bool,
                           tb: bool,
                           bp: u8,
                           cmp: bool,
                           base_sz: u64,
                           unit_desc: &str| {
                let (start, end, eff_bottom) = match (cmp, tb) {
                    (false, true) => (0, base_sz, true),
                    (false, false) => (cap - base_sz, cap, false),
                    (true, true) => (base_sz, cap, false),
                    (true, false) => (0, cap - base_sz, true),
                };
                if start >= end {
                    return;
                }
                let sr1_val = (u8::from(sec) << 6) | (u8::from(tb) << 5) | ((bp & 0x7) << 2);
                let sr2_val = u8::from(cmp) << 6;
                out.push(Candidate {
                    start,
                    end,
                    sr1_mask: 0xFC,
                    sr1_value: sr1_val,
                    sr2_mask: 0x41,
                    sr2_value: sr2_val,
                    uses_sr2: true,
                    uses_cr: false,
                    is_bottom: eff_bottom,
                    cmp,
                    desc: format!(
                        "{unit_desc} (SEC={} TB={} BP={bp:03b} CMP={})",
                        u8::from(sec),
                        u8::from(tb),
                        u8::from(cmp)
                    ),
                });
            };

            // 1. 4 KiB 扇区粒度（SEC=1）：BP=1..4 对应 4K, 8K, 16K, 32K（即 1/2/4/8 个 4 KiB 块）
            for (bp, sectors) in [(1u8, 1u64), (2, 2), (3, 4), (4, 8)] {
                let sz = sectors * 4096;
                if sz < cap {
                    for tb in [true, false] {
                        for cmp in [false, true] {
                            push_wb(
                                &mut out,
                                true,
                                tb,
                                bp,
                                cmp,
                                sz,
                                &format!("{sectors}x4KiB"),
                            );
                        }
                    }
                }
            }

            // 2. 64 KiB 块粒度（SEC=0）：min_blk = max(64KiB, cap / 64), BP=1..6 倍增
            let min_blk = (cap / 64).max(64 * 1024);
            for bp in 1u8..=6 {
                let sz = (min_blk << (bp - 1)).min(cap);
                if sz < cap {
                    for tb in [true, false] {
                        for cmp in [false, true] {
                            push_wb(
                                &mut out,
                                false,
                                tb,
                                bp,
                                cmp,
                                sz,
                                &format!("{}x64KiB", sz / 65536),
                            );
                        }
                    }
                }
            }

            // 3. 全片保护（BP=7, CMP=0）
            push_wb(&mut out, false, false, 7, false, cap, "ALL");
        }

        ProtectScheme::GigaDeviceBp4To0Cmp => {
            // SR1: [SRP0(7), BP4=TB(6), BP3=SEC(5), BP2..0(4..2)], SR2: [CMP(6), ..., SRP1(0)]
            let push_gd = |out: &mut Vec<Candidate>,
                           bp4_bottom: bool,
                           bp3_sec: bool,
                           bp2_0: u8,
                           cmp: bool,
                           base_sz: u64,
                           unit_desc: &str| {
                let (start, end, eff_bottom) = match (cmp, bp4_bottom) {
                    (false, true) => (0, base_sz, true),
                    (false, false) => (cap - base_sz, cap, false),
                    (true, true) => (base_sz, cap, false),
                    (true, false) => (0, cap - base_sz, true),
                };
                if start >= end {
                    return;
                }
                let bp4_0 = (u8::from(bp4_bottom) << 4) | (u8::from(bp3_sec) << 3) | (bp2_0 & 0x7);
                let sr1_val = bp4_0 << 2;
                let sr2_val = u8::from(cmp) << 6;
                out.push(Candidate {
                    start,
                    end,
                    sr1_mask: 0xFC,
                    sr1_value: sr1_val,
                    sr2_mask: 0x41,
                    sr2_value: sr2_val,
                    uses_sr2: true,
                    uses_cr: false,
                    is_bottom: eff_bottom,
                    cmp,
                    desc: format!(
                        "{unit_desc} (BP4..0={bp4_0:05b} CMP={})",
                        u8::from(cmp)
                    ),
                });
            };

            // 1. 4 KiB 扇区粒度（BP3=1）：BP2..0=1..4 对应 4K, 8K, 16K, 32K
            for (bp, sectors) in [(1u8, 1u64), (2, 2), (3, 4), (4, 8)] {
                let sz = sectors * 4096;
                if sz < cap {
                    for bp4_bottom in [true, false] {
                        for cmp in [false, true] {
                            push_gd(
                                &mut out,
                                bp4_bottom,
                                true,
                                bp,
                                cmp,
                                sz,
                                &format!("{sectors}x4KiB"),
                            );
                        }
                    }
                }
            }

            // 2. 64 KiB 块粒度（BP3=0）
            let min_blk = (cap / 64).max(64 * 1024);
            for bp in 1u8..=6 {
                let sz = (min_blk << (bp - 1)).min(cap);
                if sz < cap {
                    for bp4_bottom in [true, false] {
                        for cmp in [false, true] {
                            push_gd(
                                &mut out,
                                bp4_bottom,
                                false,
                                bp,
                                cmp,
                                sz,
                                &format!("{}x64KiB", sz / 65536),
                            );
                        }
                    }
                }
            }

            // 3. 全片保护（BP3=0, BP2..0=7, CMP=0）
            push_gd(&mut out, false, false, 7, false, cap, "ALL");
        }

        ProtectScheme::MacronixBp3Tb => {
            // SR1: [SRWD(7), QE(6), BP3..0(5..2)], CR: [TB(3)]，仅 64 KiB 块粒度
            for bp in 1u8..=10 {
                let sz = (64 * 1024u64 << (bp - 1)).min(cap);
                for tb in [true, false] {
                    let (start, end) = if sz >= cap {
                        (0, cap)
                    } else if tb {
                        (0, sz)
                    } else {
                        (cap - sz, cap)
                    };
                    out.push(Candidate {
                        start,
                        end,
                        sr1_mask: 0xBC,
                        sr1_value: (bp & 0xF) << 2,
                        sr2_mask: 0x08,
                        sr2_value: u8::from(tb) << 3,
                        uses_sr2: false,
                        uses_cr: true,
                        is_bottom: tb,
                        cmp: false,
                        desc: format!(
                            "{}x64KiB (BP={bp:04b} TB={})",
                            (end - start) / 65536,
                            u8::from(tb)
                        ),
                    });
                }
                if sz >= cap {
                    break;
                }
            }
        }

        ProtectScheme::MicronBp3Tb => {
            // SR1: [SRWD(7), BP3(6), TB(5), BP2..0(4..2)]，仅 64 KiB 块粒度
            for bp in 1u8..=10 {
                let sz = (64 * 1024u64 << (bp - 1)).min(cap);
                for tb in [true, false] {
                    let (start, end) = if sz >= cap {
                        (0, cap)
                    } else if tb {
                        (0, sz)
                    } else {
                        (cap - sz, cap)
                    };
                    let bp3 = (bp >> 3) & 1;
                    let bp2_0 = bp & 0x7;
                    let sr1_val = (bp3 << 6) | (u8::from(tb) << 5) | (bp2_0 << 2);
                    out.push(Candidate {
                        start,
                        end,
                        sr1_mask: 0xFC,
                        sr1_value: sr1_val,
                        sr2_mask: 0,
                        sr2_value: 0,
                        uses_sr2: false,
                        uses_cr: false,
                        is_bottom: tb,
                        cmp: false,
                        desc: format!(
                            "{}x64KiB (BP={bp:04b} TB={})",
                            (end - start) / 65536,
                            u8::from(tb)
                        ),
                    });
                }
                if sz >= cap {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nor::lookup_model;

    struct FakeSrIo {
        sr1: u8,
        sr2: u8,
        cr: u8,
        ignore_sr2_in_01: bool,
        writes_01: Vec<Vec<u8>>,
        writes_31: Vec<u8>,
    }

    impl FakeSrIo {
        fn new(sr1: u8, sr2: u8) -> Self {
            Self {
                sr1,
                sr2,
                cr: 0,
                ignore_sr2_in_01: false,
                writes_01: Vec::new(),
                writes_31: Vec::new(),
            }
        }
    }

    impl StatusRegIo for FakeSrIo {
        fn read_sr1(&mut self) -> Result<u8, DownloadError> {
            Ok(self.sr1)
        }
        fn read_sr2(&mut self) -> Result<u8, DownloadError> {
            Ok(self.sr2)
        }
        fn read_cr(&mut self) -> Result<u8, DownloadError> {
            Ok(self.cr)
        }
        fn write_sr_multi(&mut self, _model: &FlashModel, bytes: &[u8]) -> Result<(), DownloadError> {
            self.writes_01.push(bytes.to_vec());
            if let Some(&b0) = bytes.first() {
                self.sr1 = b0 & 0xFC;
            }
            if let Some(&b1) = bytes.get(1) {
                if !self.ignore_sr2_in_01 {
                    self.sr2 = b1;
                }
                self.cr = b1;
            }
            Ok(())
        }
        fn write_sr2(&mut self, _model: &FlashModel, sr2: u8) -> Result<(), DownloadError> {
            self.writes_31.push(sr2);
            self.sr2 = sr2;
            Ok(())
        }
    }

    #[test]
    fn plan_lock_winbond_4k_and_block_granularity() {
        let w25q128 = lookup_model(0xEF4018).unwrap();
        // 最小 4 KiB 块，请求 5 KiB -> 锁 2 个 4 KiB 块 (8 KiB)
        let s5k = plan_lock(&w25q128, 0, 5 * 1024).unwrap();
        assert_eq!((s5k.actual_start, s5k.actual_end), (0, 8 * 1024));
        assert_eq!(s5k.sr1_value, 0x68); // SEC=1, TB=1, BP=010
        assert_eq!(s5k.sr2_value, 0x00);

        // 请求 10 KiB -> 锁 4 个 4 KiB 块 (16 KiB)
        let s10k = plan_lock(&w25q128, 0, 10 * 1024).unwrap();
        assert_eq!((s10k.actual_start, s10k.actual_end), (0, 16 * 1024));
        assert_eq!(s10k.sr1_value, 0x6C); // SEC=1, TB=1, BP=011

        // 顶部 5 KiB -> 锁顶部 8 KiB (SEC=1, TB=0, BP=010)
        let top5k = plan_lock(&w25q128, 0x00FF_E000, 5 * 1024).unwrap();
        assert_eq!((top5k.actual_start, top5k.actual_end), (0x00FF_E000, 0x0100_0000));
        assert_eq!(top5k.sr1_value, 0x48);

        // 100 KiB 超过 32 KiB 扇区上限 -> 自动升级 64K 块级最小档（W25Q128 为 256 KiB）
        let s100k = plan_lock(&w25q128, 0, 100 * 1024).unwrap();
        assert_eq!((s100k.actual_start, s100k.actual_end), (0, 256 * 1024));
        assert_eq!(s100k.sr1_value, 0x24); // SEC=0, TB=1, BP=001
    }

    #[test]
    fn plan_lock_gd25wq16e_and_macronix_64k_only() {
        let gd16 = lookup_model(0xC86515).unwrap();
        // GD25WQ16E: BP4=TB(bit6), BP3=SEC(bit5)
        let s5k = plan_lock(&gd16, 0, 5 * 1024).unwrap();
        assert_eq!((s5k.actual_start, s5k.actual_end), (0, 8 * 1024));
        assert_eq!(s5k.sr1_value, 0x68); // BP4=1(Bottom), BP3=1(4K), BP2..0=010

        let top5k = plan_lock(&gd16, 0x001F_E000, 5 * 1024).unwrap();
        assert_eq!((top5k.actual_start, top5k.actual_end), (0x001F_E000, 0x0020_0000));
        assert_eq!(top5k.sr1_value, 0x28); // BP4=0(Top), BP3=1(4K), BP2..0=010

        let s64k = plan_lock(&gd16, 0, 64 * 1024).unwrap();
        assert_eq!((s64k.actual_start, s64k.actual_end), (0, 64 * 1024));
        assert_eq!(s64k.sr1_value, 0x44); // BP4=1(Bottom), BP3=0(64K), BP2..0=001

        // Macronix MX25L6433F 仅支持 64 KiB 块粒度
        let mx64 = lookup_model(0xC22017).unwrap();
        let m5k = plan_lock(&mx64, 0, 5 * 1024).unwrap();
        assert_eq!((m5k.actual_start, m5k.actual_end), (0, 64 * 1024));
        let m70k = plan_lock(&mx64, 0, 70 * 1024).unwrap();
        assert_eq!((m70k.actual_start, m70k.actual_end), (0, 128 * 1024));
    }

    #[test]
    fn unlock_is_unconditional_preserves_qe_and_falls_back_to_cmd31() {
        let w25q128 = lookup_model(0xEF4018).unwrap();
        // 即使原 SR1 已经是 0，--unlock 依然执行写操作且保留 QE (bit 1)
        let mut io = FakeSrIo::new(0x00, 0x02);
        let rep = unlock_flash(&mut io, &w25q128).unwrap();
        assert_eq!(io.writes_01.len(), 1);
        assert_eq!(rep.after_sr1, 0x00);
        assert_eq!(rep.after_sr2, Some(0x02));

        // 模拟仅支持 0x31 单独写 SR2 的芯片：CMP=1 时自动补发 0x31 清 CMP 并保留 QE
        let mut io2 = FakeSrIo::new(0x6C, 0x42);
        io2.ignore_sr2_in_01 = true;
        let rep2 = unlock_flash(&mut io2, &w25q128).unwrap();
        assert_eq!(io2.writes_31, vec![0x02]);
        assert_eq!(rep2.after_sr1, 0x00);
        assert_eq!(rep2.after_sr2, Some(0x02));
    }

    #[test]
    fn snapshot_and_restore_lock_state_all_schemes() {
        // 1) Winbond: 含 CMP=1 与 QE=1，并且模拟仅支持 0x31 写 SR2 的芯片
        let w25q128 = lookup_model(0xEF4018).unwrap();
        let mut io = FakeSrIo::new(0x48, 0x42);
        io.ignore_sr2_in_01 = true;
        let saved = snapshot_lock_state(&mut io, &w25q128).unwrap();
        assert!(saved.has_protection());
        assert_eq!((saved.sr1, saved.sr2), (0x48, Some(0x42)));

        let u = unlock_flash(&mut io, &w25q128).unwrap();
        assert_eq!((u.after_sr1, u.after_sr2), (0x00, Some(0x02)));

        let r = restore_lock_state(&mut io, &w25q128, &saved).unwrap();
        assert_eq!((r.before_restore_sr1, r.before_restore_sr2), (0x00, Some(0x02)));
        assert_eq!((r.after_sr1, r.after_sr2), (0x48, Some(0x42)));
        assert_eq!(io.writes_31.last(), Some(&0x42));

        // 无锁快照 has_protection() 为 false，且恢复时保持无锁与 QE=1
        let mut io_unlocked = FakeSrIo::new(0x00, 0x02);
        let saved_none = snapshot_lock_state(&mut io_unlocked, &w25q128).unwrap();
        assert!(!saved_none.has_protection());
        let r_none = restore_lock_state(&mut io_unlocked, &w25q128, &saved_none).unwrap();
        assert_eq!((r_none.after_sr1, r_none.after_sr2), (0x00, Some(0x02)));

        // 2) GigaDevice GD25WQ16E
        let gd16 = lookup_model(0xC86515).unwrap();
        let mut io_gd = FakeSrIo::new(0x28, 0x02);
        let saved_gd = snapshot_lock_state(&mut io_gd, &gd16).unwrap();
        assert!(saved_gd.has_protection());
        unlock_flash(&mut io_gd, &gd16).unwrap();
        assert_eq!(io_gd.sr1, 0x00);
        let r_gd = restore_lock_state(&mut io_gd, &gd16, &saved_gd).unwrap();
        assert_eq!((r_gd.after_sr1, r_gd.after_sr2), (0x28, Some(0x02)));

        // 3) Macronix MX25L6433F: 保留 SR1.QE(bit 6) 并恢复 BP3..0 与 CR.TB(bit 3)
        let mx64 = lookup_model(0xC22017).unwrap();
        let mut io_mx = FakeSrIo::new(0x4C, 0x00); // QE(bit6)=1, BP=0011(0x0C)
        io_mx.cr = 0x08; // TB=1
        let saved_mx = snapshot_lock_state(&mut io_mx, &mx64).unwrap();
        assert!(saved_mx.has_protection());
        assert_eq!((saved_mx.sr1, saved_mx.sr2), (0x4C, Some(0x08)));
        unlock_flash(&mut io_mx, &mx64).unwrap();
        assert_eq!(io_mx.sr1, 0x40); // QE 保留，BP 清零
        let r_mx = restore_lock_state(&mut io_mx, &mx64, &saved_mx).unwrap();
        assert_eq!((r_mx.after_sr1, r_mx.after_sr2), (0x4C, Some(0x08)));

        // 4) Micron N25Q128: 仅单字节 SR1
        let mt128 = lookup_model(0x20BA18).unwrap();
        let mut io_mt = FakeSrIo::new(0x24, 0x00);
        let saved_mt = snapshot_lock_state(&mut io_mt, &mt128).unwrap();
        assert!(saved_mt.has_protection());
        assert_eq!((saved_mt.sr1, saved_mt.sr2), (0x24, None));
        unlock_flash(&mut io_mt, &mt128).unwrap();
        assert_eq!(io_mt.sr1, 0x00);
        let r_mt = restore_lock_state(&mut io_mt, &mt128, &saved_mt).unwrap();
        assert_eq!((r_mt.after_sr1, r_mt.after_sr2), (0x24, None));
    }
}
