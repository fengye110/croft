//! Cortex-M3 CoreDebug 核控制：停机快照、寄存器存取、与受控 RAM Flashloader 执行事务。
//!
//! 遵循设计文档 v2.0 第 6.1 节与第 7.4 节：
//! - 写 DHCSR 必须携带 `DBGKEY (0xA05F_0000)`；
//! - 读写核心寄存器（DCRSR/DCRDR）前必须确认 `S_HALT == 1`，每次传输等待 `S_REGRDY == 1`；
//! - 执行 RAM stub 前校验特权 Thread 模式（`IPSR == 0`）、完整保存现场、设置受控上下文、
//!   校验预期 `BKPT #0` 停止点与无异常抢占，退出后完整恢复现场并核对停机。

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use super::{
    dp::{SwdDp, SwdWire},
    mem_ap::MemAp,
};
use crate::target::{AccessClass, LinkHealth, TargetError, TargetErrorCode};

// CoreDebug / SCS / FPB / DWT 寄存器地址
pub const DFSR_ADDR: u32 = 0xE000_ED30;
pub const DHCSR_ADDR: u32 = 0xE000_EDF0;
pub const DCRSR_ADDR: u32 = 0xE000_EDF4;
pub const DCRDR_ADDR: u32 = 0xE000_EDF8;
pub const DEMCR_ADDR: u32 = 0xE000_EDFC;
pub const FP_CTRL_ADDR: u32 = 0xE000_2000;
pub const DWT_CTRL_ADDR: u32 = 0xE000_1000;

// DEMCR 控制位
pub const DEMCR_TRCENA: u32 = 1 << 24;

// FPB 控制位
const FP_CTRL_ENABLE: u32 = 1 << 0;
const FP_CTRL_KEY: u32 = 1 << 1;

// Thumb `BKPT #0` 补丁字节
const THUMB_BKPT0_BYTES: [u8; 2] = [0x00, 0xBE];

// DHCSR 常量
pub const DHCSR_DBGKEY: u32 = 0xA05F_0000;
pub const DHCSR_C_DEBUGEN: u32 = 1 << 0;
pub const DHCSR_C_HALT: u32 = 1 << 1;
pub const DHCSR_C_STEP: u32 = 1 << 2;
pub const DHCSR_C_MASKINTS: u32 = 1 << 3;
pub const DHCSR_S_REGRDY: u32 = 1 << 16;
pub const DHCSR_S_HALT: u32 = 1 << 17;
pub const DHCSR_S_SLEEP: u32 = 1 << 18;
pub const DHCSR_S_LOCKUP: u32 = 1 << 19;
pub const DHCSR_S_RESET_ST: u32 = 1 << 25;

// DFSR 位定义（写 1 清除）
pub const DFSR_HALTED: u32 = 1 << 0;
pub const DFSR_BKPT: u32 = 1 << 1;
pub const DFSR_DWTTRAP: u32 = 1 << 2;
pub const DFSR_VCATCH: u32 = 1 << 3;
pub const DFSR_EXTERNAL: u32 = 1 << 4;
pub const DFSR_ALL_MASK: u32 =
    DFSR_HALTED | DFSR_BKPT | DFSR_DWTTRAP | DFSR_VCATCH | DFSR_EXTERNAL;

// DCRSR 标志与寄存器编号（ARMv7-M DDI 0403 C1.6.3）
const DCRSR_REGWNR: u32 = 1 << 16;
pub const REG_SP: u32 = 13;
pub const REG_LR: u32 = 14;
pub const REG_PC: u32 = 15;
pub const REG_XPSR: u32 = 16;
pub const REG_MSP: u32 = 17;
pub const REG_PSP: u32 = 18;
/// 特殊寄存器组合字：bits[7:0]=PRIMASK, [15:8]=BASEPRI, [23:16]=FAULTMASK, [31:24]=CONTROL。
pub const REG_SPECIAL: u32 = 20;

/// Thumb `BKPT #0` 机器码（小端半字 `0xBE00`）。
const THUMB_BKPT0: u16 = 0xBE00;

/// 连接并停机时捕获的核初始状态快照。
#[derive(Debug, Clone, Copy)]
pub struct CoreStateSnapshot {
    pub initial_dhcsr: u32,
    pub initial_dfsr: u32,
    pub was_halted: bool,
    pub saw_reset: bool,
}

/// 执行 RAM stub 前保存的完整 Cortex-M3 核心寄存器现场。
#[derive(Debug, Clone, Copy)]
pub struct CoreRegSnapshot {
    pub gpr: [u32; 13], // r0..=r12
    pub lr: u32,
    pub pc: u32,
    pub xpsr: u32,
    pub msp: u32,
    pub psp: u32,
    pub special: u32,
}

/// RAM stub 受控执行成功结果。
#[derive(Debug, Clone, Copy)]
pub struct StubExecOutcome {
    pub r0: u32,
    pub stop_pc: u32,
    pub dfsr: u32,
}

/// RAM stub 运行期间可与目标 CPU 并发执行的后台 AHB-AP 内存传输（用于乒乓双缓冲流水线）。
///
/// 调用方必须保证目标地址区间与当前 stub 执行所使用的缓冲、代码、参数及栈空间完全物理隔离。
pub enum RamStubOverlap<'a> {
    /// 目标 CPU 正在烧写当前缓冲时，经 AHB-AP 后台预写下一批数据到另一块独立 RAM 缓冲。
    WriteRam { addr: u32, data: &'a [u8] },
    /// 目标 CPU 正在读取下一批 Flash 到另一块独立 RAM 缓冲时，经 AHB-AP 后台回读上一批数据。
    ReadRam {
        addr: u32,
        len: usize,
        out: &'a mut Vec<u8>,
    },
}

/// RAM stub 受控执行失败分类（明确区分未触碰、已恢复、取消与脏状态）。
#[derive(Debug, Clone)]
pub enum StubExecError {
    /// 执行前核状态不符合安全执行契约（例如处于 Handler 模式或 Lockup），未修改任何核心寄存器。
    UnsupportedBeforeTouch(String),
    /// 用户主动取消（已尝试中断停机并恢复现场）。
    Cancelled(String),
    /// 目标发生了非预期停机、超时、通信错或现场恢复失败，禁止盲目回退。
    Failed(TargetError),
}

/// 查询目标核是否已停机（读取 DHCSR.S_HALT）。
pub fn is_halted<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    deadline: Instant,
) -> Result<bool, TargetError> {
    let dhcsr = ap.read32(dp, DHCSR_ADDR, deadline)?;
    Ok((dhcsr & DHCSR_S_HALT) != 0)
}

/// 捕获初始核状态并确保目标 Cortex-M3 进入停机状态（不复位、不改 PC/SP）。
pub fn halt_and_snapshot<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    deadline: Instant,
) -> Result<CoreStateSnapshot, TargetError> {
    let initial_dhcsr = ap.read32(dp, DHCSR_ADDR, deadline)?;
    let initial_dfsr = ap.read32(dp, DFSR_ADDR, deadline)?;
    let was_halted = (initial_dhcsr & DHCSR_S_HALT) != 0;
    let mut saw_reset = (initial_dhcsr & DHCSR_S_RESET_ST) != 0;

    if !was_halted {
        ap.write32(
            dp,
            DHCSR_ADDR,
            DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT,
            deadline,
        )?;
        let mut halted = false;
        while Instant::now() < deadline {
            let cur = ap.read32(dp, DHCSR_ADDR, deadline)?;
            if (cur & DHCSR_S_RESET_ST) != 0 {
                saw_reset = true;
            }
            if (cur & DHCSR_S_HALT) != 0 {
                halted = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if !halted {
            return Err(TargetError::new(
                TargetErrorCode::WaitTimeout,
                "请求停机 (DHCSR C_DEBUGEN|C_HALT) 超时，目标核心未进入 S_HALT",
            ));
        }
    } else if (initial_dhcsr & DHCSR_C_DEBUGEN) == 0 {
        // 确保 C_DEBUGEN 打开以便后续受控调试/寄存器访问
        ap.write32(
            dp,
            DHCSR_ADDR,
            DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT,
            deadline,
        )?;
    }

    Ok(CoreStateSnapshot {
        initial_dhcsr,
        initial_dfsr,
        was_halted,
        saw_reset,
    })
}

/// 在停机状态下读取单个 Cortex-M3 核心寄存器（0..=20）。
pub fn read_core_reg<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    reg_sel: u32,
    deadline: Instant,
) -> Result<u32, TargetError> {
    ap.write32(dp, DCRSR_ADDR, reg_sel & 0x1F, deadline)?;
    wait_regrdy(dp, ap, deadline)?;
    ap.read32(dp, DCRDR_ADDR, deadline)
}

/// 在停机状态下写入单个 Cortex-M3 核心寄存器（0..=20）。
pub fn write_core_reg<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    reg_sel: u32,
    value: u32,
    deadline: Instant,
) -> Result<(), TargetError> {
    ap.write32(dp, DCRDR_ADDR, value, deadline)?;
    ap.write32(dp, DCRSR_ADDR, DCRSR_REGWNR | (reg_sel & 0x1F), deadline)?;
    wait_regrdy(dp, ap, deadline)
}

fn wait_regrdy<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    deadline: Instant,
) -> Result<(), TargetError> {
    loop {
        let dhcsr = ap.read32(dp, DHCSR_ADDR, deadline)?;
        if (dhcsr & DHCSR_S_HALT) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("访问核心寄存器时目标未处于停机状态 (DHCSR={dhcsr:#010x})"),
            ));
        }
        if (dhcsr & DHCSR_S_REGRDY) != 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(TargetError::new(
                TargetErrorCode::WaitTimeout,
                "等待 DHCSR.S_REGRDY 超时",
            ));
        }
    }
}

/// 读取完整核心寄存器快照（优先单次 0xCF 批读并逐项核验 `S_HALT & S_REGRDY`，任一项未就绪自动回退单笔轮询）。
pub fn save_core_regs<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    deadline: Instant,
) -> Result<CoreRegSnapshot, TargetError> {
    const SELS: [u32; 19] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, REG_LR, REG_PC, REG_XPSR, REG_MSP, REG_PSP,
        REG_SPECIAL,
    ];
    let vals = read_core_regs_fast(dp, ap, &SELS, deadline)?;
    let mut gpr = [0u32; 13];
    gpr.copy_from_slice(&vals[..13]);
    Ok(CoreRegSnapshot {
        gpr,
        lr: vals[13],
        pc: vals[14],
        xpsr: vals[15],
        msp: vals[16],
        psp: vals[17],
        special: vals[18],
    })
}

/// 恢复完整核心寄存器快照（先恢复 MSP/PSP 与 SPECIAL，避免 SP 别名覆盖）。
pub fn restore_core_regs<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    snap: &CoreRegSnapshot,
    deadline: Instant,
) -> Result<(), TargetError> {
    let pairs = [
        (REG_MSP, snap.msp),
        (REG_PSP, snap.psp),
        (REG_SPECIAL, snap.special),
        (0, snap.gpr[0]),
        (1, snap.gpr[1]),
        (2, snap.gpr[2]),
        (3, snap.gpr[3]),
        (4, snap.gpr[4]),
        (5, snap.gpr[5]),
        (6, snap.gpr[6]),
        (7, snap.gpr[7]),
        (8, snap.gpr[8]),
        (9, snap.gpr[9]),
        (10, snap.gpr[10]),
        (11, snap.gpr[11]),
        (12, snap.gpr[12]),
        (REG_LR, snap.lr),
        (REG_PC, snap.pc),
        (REG_XPSR, snap.xpsr),
    ];
    write_core_regs_fast(dp, ap, &pairs, deadline)
}

/// 批量读取一组核心寄存器：在单条 `0xCF` 中依次写 `DCRSR`、读 `DHCSR` 核验 `S_HALT & S_REGRDY`、读 `DCRDR`。
/// 只要出现任一寄存器未就绪、WAIT/FAULT 或预算不足，即透明回退到逐寄存器 `read_core_reg`。
fn read_core_regs_fast<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    sels: &[u32],
    deadline: Instant,
) -> Result<Vec<u32>, TargetError> {
    use super::{
        dp::{DP_RDBUFF, SwdDp},
        swd::SwdOp,
    };
    const AP_TAR: u8 = 0x04;
    const AP_DRW: u8 = 0x0C;

    // 每个寄存器 8 帧：TAR=DCRSR, DRW=sel, TAR=DHCSR, DRW(r), RDBUFF(dhcsr), TAR=DCRDR, DRW(r), RDBUFF(val)
    let needed_frames = sels.len() * 8;
    if !sels.is_empty() && dp.max_frames_per_batch_with_idle(0) >= needed_frames {
        // 先借 read32 确保 CSW=32/ADDRINC_OFF 且核已停机
        let dh = ap.read32(dp, DHCSR_ADDR, deadline)?;
        if (dh & DHCSR_S_HALT) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("访问核心寄存器时目标未处于停机状态 (DHCSR={dh:#010x})"),
            ));
        }
        let select_bank0 = (ap.ap_sel() as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        let mut ops = Vec::with_capacity(needed_frames);
        for &sel in sels {
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DCRSR_ADDR });
            ops.push(SwdOp::Write { ap: true, addr: AP_DRW, value: sel & 0x1F });
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DHCSR_ADDR });
            ops.push(SwdOp::Read { ap: true, addr: AP_DRW });
            ops.push(SwdOp::Read { ap: false, addr: DP_RDBUFF });
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DCRDR_ADDR });
            ops.push(SwdOp::Read { ap: true, addr: AP_DRW });
            ops.push(SwdOp::Read { ap: false, addr: DP_RDBUFF });
        }
        if let Ok(batch) = dp.execute_batch(&ops, 0, deadline) {
            ap.invalidate_caches();
            if batch.first_error_index.is_none() {
                let mut out = Vec::with_capacity(sels.len());
                let mut all_ready = true;
                for i in 0..sels.len() {
                    let dh_val = batch.frames[i * 8 + 4].data;
                    if (dh_val & (DHCSR_S_HALT | DHCSR_S_REGRDY)) != (DHCSR_S_HALT | DHCSR_S_REGRDY) {
                        all_ready = false;
                        break;
                    }
                    out.push(batch.frames[i * 8 + 7].data);
                }
                if all_ready {
                    return Ok(out);
                }
            } else {
                let _ = dp.clear_sticky_after_error(deadline);
                ap.invalidate_caches();
            }
        } else {
            let _ = SwdDp::clear_sticky_after_error(dp, deadline);
            ap.invalidate_caches();
        }
    }

    // 回退逐寄存器安全轮询读
    let mut out = Vec::with_capacity(sels.len());
    for &sel in sels {
        out.push(read_core_reg(dp, ap, sel, deadline)?);
    }
    Ok(out)
}

/// 批量写入一组核心寄存器：在单条 `0xCF` 中依次写 `DCRDR`、写 `DCRSR|REGWnR`、读 `DHCSR` 核验 `S_HALT & S_REGRDY`。
/// 只要出现任一寄存器未就绪或总线异常，立即对剩余寄存器回退逐个 `write_core_reg`。
fn write_core_regs_fast<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    pairs: &[(u32, u32)],
    deadline: Instant,
) -> Result<(), TargetError> {
    use super::{dp::DP_RDBUFF, swd::SwdOp};
    const AP_TAR: u8 = 0x04;
    const AP_DRW: u8 = 0x0C;

    // 每个寄存器 7 帧：TAR=DCRDR, DRW=val, TAR=DCRSR, DRW=WnR|sel, TAR=DHCSR, DRW(r), RDBUFF(dhcsr)
    let needed_frames = pairs.len() * 7;
    if !pairs.is_empty() && dp.max_frames_per_batch_with_idle(0) >= needed_frames {
        let dh = ap.read32(dp, DHCSR_ADDR, deadline)?;
        if (dh & DHCSR_S_HALT) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("写核心寄存器时目标未处于停机状态 (DHCSR={dh:#010x})"),
            ));
        }
        let select_bank0 = (ap.ap_sel() as u32) << 24;
        dp.write_select(select_bank0, deadline)?;

        let mut ops = Vec::with_capacity(needed_frames);
        for &(sel, val) in pairs {
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DCRDR_ADDR });
            ops.push(SwdOp::Write { ap: true, addr: AP_DRW, value: val });
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DCRSR_ADDR });
            ops.push(SwdOp::Write { ap: true, addr: AP_DRW, value: DCRSR_REGWNR | (sel & 0x1F) });
            ops.push(SwdOp::Write { ap: true, addr: AP_TAR, value: DHCSR_ADDR });
            ops.push(SwdOp::Read { ap: true, addr: AP_DRW });
            ops.push(SwdOp::Read { ap: false, addr: DP_RDBUFF });
        }
        if let Ok(batch) = dp.execute_batch(&ops, 0, deadline) {
            ap.invalidate_caches();
            if batch.first_error_index.is_none() {
                let all_ready = (0..pairs.len()).all(|i| {
                    let dh_val = batch.frames[i * 7 + 6].data;
                    (dh_val & (DHCSR_S_HALT | DHCSR_S_REGRDY)) == (DHCSR_S_HALT | DHCSR_S_REGRDY)
                });
                if all_ready {
                    return Ok(());
                }
            } else {
                let _ = dp.clear_sticky_after_error(deadline);
                ap.invalidate_caches();
            }
        } else {
            let _ = dp.clear_sticky_after_error(deadline);
            ap.invalidate_caches();
        }
    }

    for &(sel, val) in pairs {
        write_core_reg(dp, ap, sel, val, deadline)?;
    }
    Ok(())
}

/// 在目标 Cortex-M3 上执行受控 RAM Flashloader 事务（完整保存/恢复核心现场、校验预期 BKPT 停止点）。
///
/// - `expected_bkpt_addr`：若提供（例如当前 `flash_stub.bin` 的 `entry_addr + 6`），要求停止 PC 严格等于该地址；
///   同时均验证停机地址处指令确为 `0xBE00` (`BKPT #0`)、DFSR.BKPT 置位且无异常抢占。
#[allow(clippy::too_many_arguments)]
pub fn exec_ram_stub<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    entry_addr: u32,
    sp: u32,
    arg_addr: u32,
    expected_bkpt_addr: Option<u32>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<StubExecOutcome, StubExecError> {
    exec_ram_stub_with_overlap(
        dp,
        ap,
        entry_addr,
        sp,
        arg_addr,
        expected_bkpt_addr,
        None,
        timeout,
        cancel,
    )
}

/// 在目标 Cortex-M3 上执行受控 RAM Flashloader 事务，可选在目标 CPU 运行期间通过 AHB-AP
/// 并发执行互不重叠的后台 RAM 传输（乒乓双缓冲流水线）。
#[allow(clippy::too_many_arguments)]
pub fn exec_ram_stub_with_overlap<W: SwdWire>(
    dp: &mut SwdDp<W>,
    ap: &mut MemAp,
    entry_addr: u32,
    sp: u32,
    arg_addr: u32,
    expected_bkpt_addr: Option<u32>,
    overlap: Option<RamStubOverlap<'_>>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<StubExecOutcome, StubExecError> {
    let op_deadline = Instant::now() + timeout.max(Duration::from_secs(2));
    let prep_deadline = Instant::now() + Duration::from_secs(2);

    // 1. 前置检查：核已停机、未 Lockup
    let dhcsr = ap
        .read32(dp, DHCSR_ADDR, prep_deadline)
        .map_err(StubExecError::Failed)?;
    if (dhcsr & DHCSR_S_HALT) == 0 {
        return Err(StubExecError::UnsupportedBeforeTouch(format!(
            "目标核心未处于停机状态 (DHCSR={dhcsr:#010x})，拒绝启动 RAM stub"
        )));
    }
    if (dhcsr & DHCSR_S_LOCKUP) != 0 {
        return Err(StubExecError::UnsupportedBeforeTouch(format!(
            "目标核心处于 LOCKUP 状态 (DHCSR={dhcsr:#010x})，拒绝启动 RAM stub"
        )));
    }

    let aligned_sp = sp & !7;
    if aligned_sp == 0 {
        return Err(StubExecError::UnsupportedBeforeTouch(
            "RAM stub 栈指针 SP 不能为 0".into(),
        ));
    }

    // 2. 保存原核心现场（无论初始处于 Thread 还是 Handler 模式均完整保存）
    let saved = save_core_regs(dp, ap, prep_deadline).map_err(StubExecError::Failed)?;

    // 3. 清除旧 DFSR 证据并写入受控执行上下文（特权 MSP + PRIMASK=1 关中断 + Thumb Thread 模式）
    let setup_res = (|| -> Result<bool, TargetError> {
        let old_dfsr = ap.read32(dp, DFSR_ADDR, prep_deadline)?;
        if (old_dfsr & DFSR_ALL_MASK) != 0 {
            ap.write32(dp, DFSR_ADDR, old_dfsr & DFSR_ALL_MASK, prep_deadline)?;
        }
        // CONTROL=0 (特权 + MSP), FAULTMASK=0, BASEPRI=0, PRIMASK=1（在首条指令前即屏蔽可屏蔽中断）
        write_core_regs_fast(
            dp,
            ap,
            &[
                (REG_SPECIAL, 0x0000_0001),
                (REG_MSP, aligned_sp),
                (REG_SP, aligned_sp),
                (0, arg_addr),
                (REG_LR, 0xFFFF_FFFF),
                (REG_XPSR, 0x0100_0000), // T=1, Thread(IPSR=0), IT=0
                (REG_PC, entry_addr & !1),
            ],
            prep_deadline,
        )?;

        // 回读核验 xPSR 确已进入 Thumb Thread 模式且无异常号残留
        let rb_xpsr = read_core_reg(dp, ap, REG_XPSR, prep_deadline)?;
        if (rb_xpsr & 0x0100_01FF) != 0x0100_0000 {
            return Ok(false);
        }
        Ok(true)
    })();

    match setup_res {
        Ok(true) => {}
        Ok(false) => {
            let restore_dl = Instant::now() + Duration::from_secs(2);
            let _ = restore_core_regs(dp, ap, &saved, restore_dl);
            return Err(StubExecError::UnsupportedBeforeTouch(format!(
                "目标核心无法切换至 Thumb Thread 模式（原 xPSR={:#010x}），安全回退纯 MMIO",
                saved.xpsr
            )));
        }
        Err(e) => {
            let restore_dl = Instant::now() + Duration::from_secs(2);
            let _ = restore_core_regs(dp, ap, &saved, restore_dl);
            return Err(StubExecError::Failed(e));
        }
    }

    // 4. 启动执行（清 C_HALT 与 C_STEP，保持 C_DEBUGEN=1）
    if let Err(e) = ap.write32(dp, DHCSR_ADDR, DHCSR_DBGKEY | DHCSR_C_DEBUGEN, prep_deadline) {
        let restore_dl = Instant::now() + Duration::from_secs(2);
        let _ = restore_core_regs(dp, ap, &saved, restore_dl);
        return Err(StubExecError::Failed(e));
    }

    // 4.5 可选并发后台 RAM 传输（Cortex-M3 BusMatrix 允许 AHB-AP 与运行中的 CPU 并行访问独立 SRAM 区间）
    // 按 8 KiB 分块推进以便随时响应 cancel/timeout；若发生传输错误则进入步骤 5 停机并恢复现场后再报错。
    let mut overlap_err: Option<TargetError> = None;
    if let Some(ov) = overlap {
        const OVERLAP_CHUNK: usize = 8 * 1024;
        match ov {
            RamStubOverlap::WriteRam { addr, data } => {
                let mut off = 0usize;
                while off < data.len() {
                    if cancel.load(Ordering::Relaxed) || Instant::now() >= op_deadline {
                        break;
                    }
                    let chunk_len = (data.len() - off).min(OVERLAP_CHUNK);
                    let chunk_dl = op_deadline.min(Instant::now() + Duration::from_secs(4));
                    if let Err(e) = ap.write_mem(
                        dp,
                        addr.wrapping_add(off as u32),
                        &data[off..off + chunk_len],
                        AccessClass::Ram,
                        chunk_dl,
                    ) {
                        overlap_err = Some(e);
                        break;
                    }
                    off += chunk_len;
                }
            }
            RamStubOverlap::ReadRam { addr, len, out } => {
                out.clear();
                out.reserve(len);
                let mut off = 0usize;
                while off < len {
                    if cancel.load(Ordering::Relaxed) || Instant::now() >= op_deadline {
                        break;
                    }
                    let chunk_len = (len - off).min(OVERLAP_CHUNK);
                    let chunk_dl = op_deadline.min(Instant::now() + Duration::from_secs(4));
                    match ap.read_mem(
                        dp,
                        addr.wrapping_add(off as u32),
                        chunk_len,
                        AccessClass::Ram,
                        chunk_dl,
                    ) {
                        Ok(part) => out.extend_from_slice(&part),
                        Err(e) => {
                            overlap_err = Some(e);
                            break;
                        }
                    }
                    off += chunk_len;
                }
            }
        }
    }

    // 5. 有界轮询等待停机，支持及时取消与独立 2 秒中断截止时间
    let mut interrupt_reason: Option<&'static str> = None;
    let mut interrupt_deadline: Option<Instant> = None;
    let mut poll_sleep_ms = 2u64;

    if overlap_err.is_some() {
        // 并发传输失败：若链路已失联直接报错，否则主动发 C_HALT 停机并恢复现场
        if dp.health() == LinkHealth::Lost {
            return Err(StubExecError::Failed(overlap_err.unwrap()));
        }
        interrupt_reason = Some("并发传输失败");
        let now = Instant::now();
        interrupt_deadline = Some(now + Duration::from_secs(2));
        if let Err(e) = ap.write32(
            dp,
            DHCSR_ADDR,
            DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT,
            now + Duration::from_secs(2),
        ) {
            dp.mark_health(LinkHealth::OutcomeUnknown);
            return Err(StubExecError::Failed(TargetError::new(
                TargetErrorCode::OutcomeUnknown,
                format!("并发 RAM 传输失败 ({}) 且停机指令失败: {e}", overlap_err.unwrap()),
            )));
        }
    }

    loop {
        let poll_dl = Instant::now() + Duration::from_secs(2);
        let cur_dhcsr = match ap.read32(dp, DHCSR_ADDR, poll_dl) {
            Ok(v) => v,
            Err(e) => {
                dp.mark_health(LinkHealth::OutcomeUnknown);
                return Err(StubExecError::Failed(e));
            }
        };

        if (cur_dhcsr & DHCSR_S_HALT) != 0 {
            break;
        }

        let now = Instant::now();
        if interrupt_reason.is_none() {
            if cancel.load(Ordering::Relaxed) {
                interrupt_reason = Some("用户取消");
                interrupt_deadline = Some(now + Duration::from_secs(2));
                if let Err(e) = ap.write32(
                    dp,
                    DHCSR_ADDR,
                    DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT,
                    now + Duration::from_secs(2),
                ) {
                    dp.mark_health(LinkHealth::OutcomeUnknown);
                    return Err(StubExecError::Failed(TargetError::new(
                        TargetErrorCode::OutcomeUnknown,
                        format!("取消 RAM stub 时发送停机指令失败: {e}"),
                    )));
                }
            } else if now >= op_deadline {
                interrupt_reason = Some("执行超时");
                interrupt_deadline = Some(now + Duration::from_secs(2));
                if let Err(e) = ap.write32(
                    dp,
                    DHCSR_ADDR,
                    DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT,
                    now + Duration::from_secs(2),
                ) {
                    dp.mark_health(LinkHealth::OutcomeUnknown);
                    return Err(StubExecError::Failed(TargetError::new(
                        TargetErrorCode::OutcomeUnknown,
                        format!("RAM stub 超时后发送停机指令失败: {e}"),
                    )));
                }
            }
        } else if let Some(idl) = interrupt_deadline
            && now >= idl
        {
            dp.mark_health(LinkHealth::OutcomeUnknown);
            return Err(StubExecError::Failed(TargetError::new(
                TargetErrorCode::OutcomeUnknown,
                format!(
                    "RAM stub {}后发出 C_HALT 超过 2 秒仍未停机（CPU 可能仍占用 SSI，禁止继续访问）",
                    interrupt_reason.unwrap_or("中断")
                ),
            )));
        }

        std::thread::sleep(Duration::from_millis(poll_sleep_ms));
        poll_sleep_ms = (poll_sleep_ms + 2).min(8);
    }

    // 6. 已确认停机：先采样结果与诊断证据，再无条件恢复核心现场
    let post_dl = Instant::now() + Duration::from_secs(2);
    let dfsr = ap.read32(dp, DFSR_ADDR, post_dl).unwrap_or(0);
    let stop_regs = read_core_regs_fast(dp, ap, &[REG_PC, REG_XPSR, 0], post_dl)
        .map_err(StubExecError::Failed)?;
    let stop_pc = stop_regs[0];
    let stop_xpsr = stop_regs[1];
    let r0 = stop_regs[2];
    let stop_insn = ap
        .read_mem(dp, stop_pc & !1, 2, AccessClass::Ram, post_dl)
        .ok()
        .and_then(|b| (b.len() == 2).then(|| u16::from_le_bytes([b[0], b[1]])));

    // 清除本次消费的 DFSR 标志
    if (dfsr & DFSR_ALL_MASK) != 0 {
        let _ = ap.write32(dp, DFSR_ADDR, dfsr & DFSR_ALL_MASK, post_dl);
    }

    // 恢复原核心寄存器并核对仍处于停机状态
    if let Err(e) = restore_core_regs(dp, ap, &saved, post_dl) {
        dp.mark_health(LinkHealth::OutcomeUnknown);
        return Err(StubExecError::Failed(TargetError::new(
            TargetErrorCode::TargetDirty,
            format!("RAM stub 结束后恢复核心寄存器失败: {e}"),
        )));
    }
    match is_halted(dp, ap, post_dl) {
        Ok(true) => {}
        Ok(false) => {
            dp.mark_health(LinkHealth::OutcomeUnknown);
            return Err(StubExecError::Failed(TargetError::new(
                TargetErrorCode::TargetDirty,
                "RAM stub 恢复现场后检测到核心未处于停机状态",
            )));
        }
        Err(e) => {
            dp.mark_health(LinkHealth::OutcomeUnknown);
            return Err(StubExecError::Failed(e));
        }
    }

    // 7. 严格核验停止归因
    let bkpt_hit = (dfsr & DFSR_BKPT) != 0
        && (stop_xpsr & 0x1FF) == 0
        && stop_insn == Some(THUMB_BKPT0)
        && expected_bkpt_addr.is_none_or(|exp| (stop_pc & !1) == (exp & !1));

    if let Some(err) = overlap_err {
        return Err(StubExecError::Failed(err));
    }

    if let Some(reason) = interrupt_reason {
        if reason == "用户取消" {
            let suffix = if bkpt_hit {
                format!("（中断竞态期间 stub 已命中完成点 BKPT@{stop_pc:#010x}, r0={r0:#x}）")
            } else {
                format!("（停机于 pc={stop_pc:#010x}, dfsr={dfsr:#010x}, xpsr={stop_xpsr:#010x}）")
            };
            return Err(StubExecError::Cancelled(format!("RAM stub 执行被用户取消{suffix}")));
        }
        return Err(StubExecError::Failed(TargetError::new(
            TargetErrorCode::WaitTimeout,
            format!(
                "RAM stub {reason}（停机于 pc={stop_pc:#010x}, dfsr={dfsr:#010x}, xpsr={stop_xpsr:#010x}, r0={r0:#x}）"
            ),
        )));
    }

    if !bkpt_hit {
        return Err(StubExecError::Failed(TargetError::new(
            TargetErrorCode::StubUnexpectedStop,
            format!(
                "RAM stub 发生非预期停机: pc={stop_pc:#010x} (期望 {:?}), insn={stop_insn:#x?}, dfsr={dfsr:#010x}, xpsr={stop_xpsr:#010x}, r0={r0:#x}",
                expected_bkpt_addr
            ),
        )));
    }

    Ok(StubExecOutcome { r0, stop_pc, dfsr })
}

/// 将 GDB/DAP 寄存器名转换为 ARMv7-M DCRSR 编号（支持 `r0..r12`, `sp`, `lr`, `pc`, `xpsr`, `msp`, `psp`）。
pub fn reg_name_to_selector(name: &str) -> Result<u32, TargetError> {
    match name {
        "sp" => Ok(REG_SP),
        "lr" => Ok(REG_LR),
        "pc" => Ok(REG_PC),
        "xpsr" => Ok(REG_XPSR),
        "msp" => Ok(REG_MSP),
        "psp" => Ok(REG_PSP),
        _ => name
            .strip_prefix('r')
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&n| n < 13)
            .ok_or_else(|| {
                TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!("不支持的核心寄存器名: {name}"),
                )
            }),
    }
}

/// 计算 FPB 代码比较器槽数（ARMv7-M DDI 0403 C1.11.3: NUM_CODE1=[7:4], NUM_CODE2=[14:12]）。
pub const fn fpb_num_code(fp_ctrl: u32) -> u32 {
    ((fp_ctrl >> 4) & 0xF) | (((fp_ctrl >> 12) & 0x7) << 4)
}

/// 计算 FPB 比较器寄存器写入值（v1 仅覆盖 `< 0x2000_0000` 并校验不截断高位，v2 覆盖全 32 位）。
pub fn fpb_comparator_value(fp_ctrl: u32, addr: u32) -> Result<u32, TargetError> {
    if !addr.is_multiple_of(2) {
        return Err(TargetError::new(
            TargetErrorCode::UnsupportedAccess,
            format!("硬件断点地址未按 Thumb 半字对齐: {addr:#010x}"),
        ));
    }
    match fp_ctrl >> 28 {
        0 => {
            if addr >= 0x2000_0000 {
                return Err(TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!(
                        "FPB v1 硬件断点不支持 SRAM 地址 {addr:#010x}（仅支持 < 0x20000000），请显式启用 breakpointMode=\"softwareRam\" 与 allowSoftwareBreakpoints=true"
                    ),
                ));
            }
            let replace = if (addr & 2) == 0 { 1u32 << 30 } else { 2u32 << 30 };
            Ok((addr & 0x1FFF_FFFC) | 1 | replace)
        }
        1 => Ok(addr | 1),
        rev => Err(TargetError::new(
            TargetErrorCode::UnsupportedAccess,
            format!("未知 FPB 版本 rev={rev}，拒绝安装硬件断点"),
        )),
    }
}

/// 本次调试会话已安装的物理断点/观察点资源记录（跟踪所有权用于精确清理）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledPoint {
    /// eSRAM 软件断点：保存被替换前的原始首半字。
    SoftwareRam([u8; 2]),
    /// FPB 硬件代码比较器槽：(COMP 寄存器地址, 写入值)。
    Fpb { slot_addr: u32, value: u32 },
    /// DWT 观察点槽：保存槽基址及安装前的原 COMP/MASK/FUNCTION 值。
    Dwt {
        slot_addr: u32,
        orig_comp: u32,
        orig_mask: u32,
        orig_func: u32,
    },
}

/// Cortex-M3 调试会话核心状态（管理 FPB/DWT/软件断点所有权、逻辑读叠加、单步/运行与退出清理）。
pub struct DebugCore {
    points: BTreeMap<(u8, u32, u32), InstalledPoint>,
    fp_enabled_by_us: bool,
    trace_enabled_by_us: bool,
    paused: bool,
    running: bool,
}

impl DebugCore {
    pub fn new() -> Self {
        Self {
            points: BTreeMap::new(),
            fp_enabled_by_us: false,
            trace_enabled_by_us: false,
            paused: false,
            running: false,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// 检查给定写入区间是否与任何已安装软件断点重叠（防止误覆盖补丁）。
    pub fn ensure_write_no_swbp_overlap(&self, addr: u32, len: usize) -> Result<(), TargetError> {
        let end = u64::from(addr).saturating_add(len as u64);
        for (&(_, p, _), pt) in &self.points {
            if matches!(pt, InstalledPoint::SoftwareRam(_))
                && u64::from(addr) < u64::from(p) + 2
                && u64::from(p) < end
            {
                return Err(TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!("写入区间 [{addr:#010x}..{end:#010x}) 与已安装软件断点 {p:#010x} 重叠"),
                ));
            }
        }
        Ok(())
    }

    /// 逻辑指令读视图叠加：若物理字节仍等于 `0xBE00`，还原为安装前的原始半字；若已被外部修改则报冲突。
    pub fn overlay_code(&self, base_addr: u32, buf: &mut [u8]) -> Result<(), TargetError> {
        for (&(_, p, _), pt) in &self.points {
            if let InstalledPoint::SoftwareRam(orig) = pt
                && let Some(off) = p.checked_sub(base_addr)
                && let Some(pair) = buf.get_mut(off as usize..off as usize + 2)
            {
                if pair != THUMB_BKPT0_BYTES {
                    return Err(TargetError::new(
                        TargetErrorCode::TargetDirty,
                        format!(
                            "软件断点 {p:#010x} 处指令已被目标或外部修改（实际 {:02x?}，期望 {:02x?}）",
                            pair, THUMB_BKPT0_BYTES
                        ),
                    ));
                }
                pair.copy_from_slice(orig);
            }
        }
        Ok(())
    }

    pub fn read_reg<W: SwdWire>(
        &self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        name: &str,
        deadline: Instant,
    ) -> Result<u32, TargetError> {
        let sel = reg_name_to_selector(name)?;
        read_core_reg(dp, ap, sel, deadline)
    }

    pub fn write_reg<W: SwdWire>(
        &self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        name: &str,
        value: u32,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        let sel = reg_name_to_selector(name)?;
        write_core_reg(dp, ap, sel, value, deadline)
    }

    pub fn read_all_regs<W: SwdWire>(
        &self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        deadline: Instant,
    ) -> Result<BTreeMap<String, u32>, TargetError> {
        const NAMES: [&str; 19] = [
            "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp",
            "lr", "pc", "xpsr", "msp", "psp",
        ];
        const SELS: [u32; 19] = [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, REG_SP, REG_LR, REG_PC, REG_XPSR, REG_MSP,
            REG_PSP,
        ];
        let vals = read_core_regs_fast(dp, ap, &SELS, deadline)?;
        let mut regs = BTreeMap::new();
        for (&name, val) in NAMES.iter().zip(vals) {
            regs.insert(name.to_string(), val);
        }
        Ok(regs)
    }

    /// 恢复运行或单步执行一条指令（先清旧 DFSR 证据；单步保持掩码独立变更规范）。
    pub fn run<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        step: bool,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        let dhcsr = ap.read32(dp, DHCSR_ADDR, deadline)?;
        if (dhcsr & DHCSR_S_HALT) == 0 {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                "目标核心已在运行状态，拒绝重复启动",
            ));
        }
        ap.write32(dp, DFSR_ADDR, DFSR_ALL_MASK, deadline)?;
        self.paused = false;
        // 保留当前 C_MASKINTS 状态，不擅自同时修改掩码与解除停机
        let maskints = dhcsr & DHCSR_C_MASKINTS;
        let ctrl = DHCSR_DBGKEY | DHCSR_C_DEBUGEN | maskints | if step { DHCSR_C_STEP } else { 0 };
        ap.write32(dp, DHCSR_ADDR, ctrl, deadline)?;
        self.running = true;
        Ok(())
    }

    /// 请求目标核心停机并等待 `S_HALT == 1`。
    pub fn interrupt<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        let cur = ap.read32(dp, DHCSR_ADDR, deadline)?;
        let maskints = cur & DHCSR_C_MASKINTS;
        ap.write32(
            dp,
            DHCSR_ADDR,
            DHCSR_DBGKEY | DHCSR_C_DEBUGEN | DHCSR_C_HALT | maskints,
            deadline,
        )?;
        while Instant::now() < deadline {
            let st = ap.read32(dp, DHCSR_ADDR, deadline)?;
            if (st & DHCSR_S_HALT) != 0 {
                self.paused = true;
                self.running = false;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(TargetError::new(
            TargetErrorCode::WaitTimeout,
            "暂停目标核心超时（未观察到 S_HALT）",
        ))
    }

    /// 轮询运行中目标是否停机，返回兼容 Session 停止分发器的原因字符串。
    pub fn poll_stop<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        deadline: Instant,
    ) -> Result<Option<String>, TargetError> {
        let state = ap.read32(dp, DHCSR_ADDR, deadline)?;
        if (state & DHCSR_S_LOCKUP) != 0 {
            self.running = false;
            return Err(TargetError::new(
                TargetErrorCode::StubUnexpectedStop,
                format!("目标 Cortex-M3 进入 LOCKUP 状态 (DHCSR={state:#010x})"),
            ));
        }
        if (state & DHCSR_S_HALT) == 0 {
            return Ok(None);
        }
        self.running = false;
        let dfsr = ap.read32(dp, DFSR_ADDR, deadline)?;
        if (dfsr & DFSR_ALL_MASK) != 0 {
            let _ = ap.write32(dp, DFSR_ADDR, dfsr & DFSR_ALL_MASK, deadline);
        }
        let reason = if (dfsr & DFSR_VCATCH) != 0 {
            "S0b"
        } else if (dfsr & DFSR_DWTTRAP) != 0 {
            "T05watch:0;"
        } else if (dfsr & DFSR_BKPT) != 0 {
            "T05break:;"
        } else if self.paused {
            "S02"
        } else {
            "S05"
        };
        Ok(Some(reason.to_string()))
    }

    /// 安装或移除断点/观察点（type: `0`=RAM 软件断点, `1`=FPB 硬件断点, `2/3/4`=DWT 写/读/读写观察点）。
    pub fn set_point<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        add: bool,
        kind: u8,
        addr: u32,
        len: u32,
        allow_sw_writes: bool,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if !is_halted(dp, ap, deadline)? {
            return Err(TargetError::new(
                TargetErrorCode::ProtocolError,
                "修改断点/观察点前目标核心必须处于停机状态",
            ));
        }
        let key = (kind, addr, len);
        if !add {
            let Some(&pt) = self.points.get(&key) else {
                return Err(TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!("试图移除非本会话拥有的断点/观察点 {key:?}"),
                ));
            };
            match pt {
                InstalledPoint::SoftwareRam(orig) => {
                    let cur = ap.read_mem(dp, addr, 2, AccessClass::Ram, deadline)?;
                    if cur.as_slice() != THUMB_BKPT0_BYTES {
                        return Err(TargetError::new(
                            TargetErrorCode::TargetDirty,
                            format!(
                                "软件断点 {addr:#010x} 处物理字节已被修改（实际 {cur:02x?}），拒绝盲目覆盖写回原指令"
                            ),
                        ));
                    }
                    ap.write_mem(dp, addr, &orig, AccessClass::Ram, deadline)?;
                    let verify = ap.read_mem(dp, addr, 2, AccessClass::Ram, deadline)?;
                    if verify.as_slice() != orig {
                        return Err(TargetError::new(
                            TargetErrorCode::TargetDirty,
                            format!("恢复软件断点 {addr:#010x} 原指令后回读不一致"),
                        ));
                    }
                }
                InstalledPoint::Fpb { slot_addr, value } => {
                    let cur = ap.read32(dp, slot_addr, deadline)?;
                    if cur != value {
                        return Err(TargetError::new(
                            TargetErrorCode::TargetDirty,
                            format!(
                                "FPB 槽 {slot_addr:#010x} 内容已被外部改变（期望 {value:#010x}，实际 {cur:#010x}）"
                            ),
                        ));
                    }
                    ap.write32(dp, slot_addr, 0, deadline)?;
                }
                InstalledPoint::Dwt {
                    slot_addr,
                    orig_comp,
                    orig_mask,
                    orig_func,
                } => {
                    ap.write32(dp, slot_addr + 8, 0, deadline)?;
                    ap.write32(dp, slot_addr, orig_comp, deadline)?;
                    ap.write32(dp, slot_addr + 4, orig_mask, deadline)?;
                    ap.write32(dp, slot_addr + 8, orig_func, deadline)?;
                }
            }
            self.points.remove(&key);
            return self.restore_global_enables(dp, ap, deadline);
        }

        if self.points.contains_key(&key) {
            return Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("断点/观察点 {key:?} 已安装"),
            ));
        }

        match kind {
            0 => {
                if !allow_sw_writes || !addr.is_multiple_of(2) {
                    return Err(TargetError::new(
                        TargetErrorCode::UnsupportedAccess,
                        format!("软件断点 @{addr:#010x} 未获写入授权或未半字对齐"),
                    ));
                }
                let orig = ap.read_mem(dp, addr, 2, AccessClass::Ram, deadline)?;
                if orig.len() != 2 {
                    return Err(TargetError::new(
                        TargetErrorCode::ProtocolError,
                        "读取软件断点原指令长度异常",
                    ));
                }
                // 原本就是 BKPT 指令（0xBExx）时不冒认所有权
                if orig[1] == 0xBE {
                    return Err(TargetError::new(
                        TargetErrorCode::UnsupportedAccess,
                        format!("地址 {addr:#010x} 原指令已为 BKPT ({orig:02x?})，拒绝重复植入"),
                    ));
                }
                ap.write_mem(dp, addr, &THUMB_BKPT0_BYTES, AccessClass::Ram, deadline)?;
                let rb = ap.read_mem(dp, addr, 2, AccessClass::Ram, deadline)?;
                if rb.as_slice() != THUMB_BKPT0_BYTES {
                    return Err(TargetError::new(
                        TargetErrorCode::TargetDirty,
                        format!("写入软件断点 {addr:#010x} 后回读不符: {rb:02x?}"),
                    ));
                }
                self.points
                    .insert(key, InstalledPoint::SoftwareRam([orig[0], orig[1]]));
                Ok(())
            }
            1 => {
                let ctrl = ap.read32(dp, FP_CTRL_ADDR, deadline)?;
                let value = fpb_comparator_value(ctrl, addr)?;
                let num_code = fpb_num_code(ctrl);
                for i in 0..num_code {
                    let slot_addr = FP_CTRL_ADDR + 8 + 4 * i;
                    if ap.read32(dp, slot_addr, deadline)? != 0 {
                        continue;
                    }
                    ap.write32(dp, slot_addr, value, deadline)?;
                    if (ctrl & FP_CTRL_ENABLE) == 0 {
                        ap.write32(dp, FP_CTRL_ADDR, FP_CTRL_KEY | FP_CTRL_ENABLE, deadline)?;
                        self.fp_enabled_by_us = true;
                    }
                    let rb = ap.read32(dp, slot_addr, deadline)?;
                    if rb != value {
                        let _ = ap.write32(dp, slot_addr, 0, deadline);
                        let _ = self.restore_global_enables(dp, ap, deadline);
                        return Err(TargetError::new(
                            TargetErrorCode::TargetDirty,
                            format!("FPB 比较器槽 {slot_addr:#010x} 写后回读不符: 期望 {value:#010x}，实际 {rb:#010x}"),
                        ));
                    }
                    self.points.insert(key, InstalledPoint::Fpb { slot_addr, value });
                    return Ok(());
                }
                Err(TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!("无空闲 FPB 代码比较器槽（共 {num_code} 个）"),
                ))
            }
            2..=4 => {
                if !matches!(len, 1 | 2 | 4) || !addr.is_multiple_of(len) {
                    return Err(TargetError::new(
                        TargetErrorCode::UnsupportedAccess,
                        format!("DWT 数据观察点仅支持对齐的 1/2/4 字节范围: addr={addr:#010x}, len={len}"),
                    ));
                }
                let demcr = ap.read32(dp, DEMCR_ADDR, deadline)?;
                if (demcr & DEMCR_TRCENA) == 0 {
                    ap.write32(dp, DEMCR_ADDR, demcr | DEMCR_TRCENA, deadline)?;
                    self.trace_enabled_by_us = true;
                }
                let num_comp = ap.read32(dp, DWT_CTRL_ADDR, deadline)? >> 28;
                // DWT FUNCTION: 5=Read, 6=Write, 7=Read/Write (对应 RSP type 3, 2, 4)
                let want_func = [6u32, 5u32, 7u32][(kind - 2) as usize];
                let want_mask = len.trailing_zeros();
                for i in 0..num_comp {
                    let slot_addr = DWT_CTRL_ADDR + 0x20 + 16 * i;
                    let orig_func = ap.read32(dp, slot_addr + 8, deadline)?;
                    if (orig_func & 0xF) != 0 {
                        continue;
                    }
                    let orig_comp = ap.read32(dp, slot_addr, deadline)?;
                    let orig_mask = ap.read32(dp, slot_addr + 4, deadline)?;
                    ap.write32(dp, slot_addr + 8, 0, deadline)?;
                    ap.write32(dp, slot_addr, addr, deadline)?;
                    ap.write32(dp, slot_addr + 4, want_mask, deadline)?;
                    ap.write32(dp, slot_addr + 8, want_func, deadline)?;
                    let rb_mask = ap.read32(dp, slot_addr + 4, deadline)? & 0x1F;
                    let rb_func = ap.read32(dp, slot_addr + 8, deadline)? & 0xF;
                    if rb_mask != want_mask || rb_func != want_func {
                        let _ = ap.write32(dp, slot_addr + 8, 0, deadline);
                        let _ = ap.write32(dp, slot_addr, orig_comp, deadline);
                        let _ = ap.write32(dp, slot_addr + 4, orig_mask, deadline);
                        let _ = ap.write32(dp, slot_addr + 8, orig_func, deadline);
                        let _ = self.restore_global_enables(dp, ap, deadline);
                        return Err(TargetError::new(
                            TargetErrorCode::UnsupportedAccess,
                            format!("DWT 槽 {i} 不支持所请求的观察点模式/掩码"),
                        ));
                    }
                    self.points.insert(
                        key,
                        InstalledPoint::Dwt {
                            slot_addr,
                            orig_comp,
                            orig_mask,
                            orig_func,
                        },
                    );
                    return Ok(());
                }
                let _ = self.restore_global_enables(dp, ap, deadline);
                Err(TargetError::new(
                    TargetErrorCode::UnsupportedAccess,
                    format!("无空闲 DWT 数据观察点槽（共 {num_comp} 个）"),
                ))
            }
            _ => Err(TargetError::new(
                TargetErrorCode::UnsupportedAccess,
                format!("不支持的断点/观察点类型: {kind}"),
            )),
        }
    }

    /// 退出清理：停核、逐一撤除本会话安装的全部软件/硬件断点与观察点，恢复自有 FPB/DEMCR 位。
    pub fn close_and_cleanup<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if self.running {
            self.interrupt(dp, ap, deadline)?;
        }
        let keys: Vec<(u8, u32, u32)> = self.points.keys().copied().collect();
        let mut first_err: Option<TargetError> = None;
        for (kind, addr, len) in keys {
            if let Err(e) = self.set_point(dp, ap, false, kind, addr, len, true, deadline)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }
        if let Err(e) = self.restore_global_enables(dp, ap, deadline)
            && first_err.is_none()
        {
            first_err = Some(e);
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn restore_global_enables<W: SwdWire>(
        &mut self,
        dp: &mut SwdDp<W>,
        ap: &mut MemAp,
        deadline: Instant,
    ) -> Result<(), TargetError> {
        if self.fp_enabled_by_us
            && !self
                .points
                .values()
                .any(|p| matches!(p, InstalledPoint::Fpb { .. }))
        {
            ap.write32(dp, FP_CTRL_ADDR, FP_CTRL_KEY, deadline)?;
            self.fp_enabled_by_us = false;
        }
        if self.trace_enabled_by_us
            && !self
                .points
                .values()
                .any(|p| matches!(p, InstalledPoint::Dwt { .. }))
        {
            let demcr = ap.read32(dp, DEMCR_ADDR, deadline)?;
            ap.write32(dp, DEMCR_ADDR, demcr & !DEMCR_TRCENA, deadline)?;
            self.trace_enabled_by_us = false;
        }
        Ok(())
    }
}

impl Default for DebugCore {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpb_v1_and_v2_comparator_and_slot_count() {
        // v1 (rev=0): NUM_CODE1=6 (bits 7:4), NUM_CODE2=0 -> 6 slots
        assert_eq!(fpb_num_code(0x0000_0060), 6);
        // NUM_CODE1=2, NUM_CODE2=1 -> 18 slots
        assert_eq!(fpb_num_code(0x0000_1020), 18);
        // v1 覆盖 0x0800_0002 (高半字 -> REPLACE=2)
        assert_eq!(fpb_comparator_value(0, 0x0800_0002).unwrap(), 0x8800_0001);
        // v1 覆盖 0x0800_0000 (低半字 -> REPLACE=1)
        assert_eq!(fpb_comparator_value(0, 0x0800_0000).unwrap(), 0x4800_0001);
        // v1 拒绝 SRAM >= 0x2000_0000（绝不截断高位）
        assert!(fpb_comparator_value(0, 0x2000_0000).is_err());
        // v2 (rev=1) 允许 0x2000_0000
        assert_eq!(fpb_comparator_value(1 << 28, 0x2000_0000).unwrap(), 0x2000_0001);
        // 未半字对齐拒绝
        assert!(fpb_comparator_value(1 << 28, 0x2000_0001).is_err());
    }

    #[test]
    fn debug_core_overlay_and_write_overlap_guards() {
        let mut core = DebugCore::new();
        // 手动登记一条 RAM 软件断点，验证逻辑视图叠加、冲突检测与写入重叠拒绝
        core.points
            .insert((0, 0x2000_0102, 2), InstalledPoint::SoftwareRam([0x12, 0x34]));

        // 重叠写入拒绝
        assert!(core.ensure_write_no_swbp_overlap(0x2000_0100, 4).is_err());
        assert!(core.ensure_write_no_swbp_overlap(0x2000_0103, 1).is_err());
        assert!(core.ensure_write_no_swbp_overlap(0x2000_0104, 4).is_ok());

        // 逻辑视图还原原指令半字
        let mut buf = [0xAA, 0xBB, 0x00, 0xBE, 0xCC, 0xDD];
        core.overlay_code(0x2000_0100, &mut buf).unwrap();
        assert_eq!(buf, [0xAA, 0xBB, 0x12, 0x34, 0xCC, 0xDD]);

        // 物理补丁被外部修改时，overlay_code 必须报 TargetDirty 冲突
        let mut modified = [0xAA, 0xBB, 0x99, 0x88, 0xCC, 0xDD];
        let err = core.overlay_code(0x2000_0100, &mut modified).unwrap_err();
        assert_eq!(err.code, TargetErrorCode::TargetDirty);
    }

    #[test]
    fn fast_core_reg_batch_and_fallback_when_regrdy_unset() {
        use crate::{
            arm::swd::{SWD_FRAME_BITS, SwdAck, parity_u32},
            jlink::stream::SwdBitStream,
        };
        use std::collections::VecDeque;

        fn synth(bits: usize, frames: &[(usize, SwdAck, u32)]) -> Vec<u8> {
            let mut buf = vec![0u8; bits.div_ceil(8)];
            let mut set_bit = |pos: usize, v: bool| {
                if v {
                    buf[pos >> 3] |= 1u8 << (pos & 7);
                }
            };
            for &(start, ack, data) in frames {
                let ab = match ack {
                    SwdAck::Ok => 0b001u8,
                    SwdAck::Wait => 0b010u8,
                    SwdAck::Fault => 0b100u8,
                    SwdAck::ProtocolError(v) => v & 0x7,
                };
                for i in 0..3 {
                    set_bit(start + 8 + i, ((ab >> i) & 1) != 0);
                }
                for i in 0..32 {
                    set_bit(start + 11 + i, ((data >> i) & 1) != 0);
                }
                set_bit(start + 43, parity_u32(data));
            }
            buf
        }

        struct MockWire(VecDeque<Vec<u8>>);
        impl SwdWire for MockWire {
            fn max_swd_bits(&self) -> usize {
                4080
            }
            fn swd_io(&mut self, _s: &SwdBitStream, _d: Instant) -> Result<Vec<u8>, TargetError> {
                Ok(self.0.pop_front().expect("mock wire exhausted"))
            }
            fn is_desynced(&self) -> bool {
                false
            }
        }

        let dl = Instant::now() + Duration::from_secs(2);
        let ok1 = |v: u32| synth(SWD_FRAME_BITS + 8, &[(0, SwdAck::Ok, v)]);
        let s4 = SWD_FRAME_BITS + 4;
        let read32_resp = |v: u32| {
            synth(
                s4 * 3 + 8,
                &[(0, SwdAck::Ok, 0), (s4, SwdAck::Ok, 0), (s4 * 2, SwdAck::Ok, v)],
            )
        };
        let write32_resp = || {
            synth(
                s4 * 4 + 8,
                &[
                    (0, SwdAck::Ok, 0),
                    (s4, SwdAck::Ok, 0),
                    (s4 * 2, SwdAck::Ok, 0),
                    (s4 * 3, SwdAck::Ok, 0xF000_0001),
                ],
            )
        };
        let ready_dh = DHCSR_S_HALT | DHCSR_S_REGRDY | DHCSR_C_DEBUGEN;

        // 构造通过 discover_cortex_m3 识别出的 AHB-AP（仅扫描 AP0）
        let init_wire = MockWire(VecDeque::from(vec![
            ok1(0),           // SELECT bank F
            ok1(0),           // AP_IDR read
            ok1(0x2477_0011), // RDBUFF -> AHB-AP
            ok1(0),           // SELECT bank 0
            ok1(0),           // AP_CSW read
            ok1(0x2300_0052), // RDBUFF -> orig CSW
            ok1(0),           // byte probe write CSW
            ok1(0),           // byte probe read CSW
            ok1(0x2300_0010), // RDBUFF -> byte ok
            ok1(0),           // half probe write CSW
            ok1(0),           // half probe read CSW
            ok1(0x2300_0011), // RDBUFF -> half ok
            ok1(0xF000_0001), // clear_sticky CTRL/STAT
            ok1(0),           // clear_sticky ABORT
            ok1(0),           // read32(CPUID): set_csw -> CSW
            read32_resp(0x412F_C230),
            // --- 测试 1：read_core_regs_fast 批量 2 个寄存器全部 S_REGRDY=1 ---
            read32_resp(ready_dh), // 前置检查 DHCSR
            synth(
                SWD_FRAME_BITS * 16 + 8,
                &[
                    (0, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 2, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 3, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 4, SwdAck::Ok, ready_dh),    // reg0 DHCSR ok
                    (SWD_FRAME_BITS * 5, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 6, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 7, SwdAck::Ok, 0xAAAA_0001), // reg0 val
                    (SWD_FRAME_BITS * 8, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 9, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 10, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 11, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 12, SwdAck::Ok, ready_dh),    // reg1 DHCSR ok
                    (SWD_FRAME_BITS * 13, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 14, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 15, SwdAck::Ok, 0xBBBB_0002), // reg1 val
                ],
            ),
            // --- 测试 2：read_core_regs_fast 批读遇到 S_REGRDY=0 自动回退逐笔轮询 ---
            ok1(0),                // set_csw (cache invalidated)
            read32_resp(ready_dh), // 前置检查 DHCSR
            synth(
                SWD_FRAME_BITS * 8 + 8,
                &[
                    (0, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 2, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 3, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 4, SwdAck::Ok, DHCSR_S_HALT), // S_REGRDY=0 -> 触发回退!
                    (SWD_FRAME_BITS * 5, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 6, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 7, SwdAck::Ok, 0),
                ],
            ),
            // 回退逐笔 read_core_reg(REG_PC):
            ok1(0),                // set_csw
            write32_resp(),        // write DCRSR
            read32_resp(ready_dh), // wait_regrdy
            read32_resp(0x2000_1234), // read DCRDR
            // --- 测试 3：write_core_regs_fast 批写成功 ---
            read32_resp(ready_dh), // 前置检查 DHCSR
            synth(
                SWD_FRAME_BITS * 7 + 8,
                &[
                    (0, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 2, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 3, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 4, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 5, SwdAck::Ok, 0),
                    (SWD_FRAME_BITS * 6, SwdAck::Ok, ready_dh),
                ],
            ),
        ]));

        let mut dp = SwdDp::new(init_wire);
        let mut ap = MemAp::discover_cortex_m3(&mut dp, Some(0), dl).unwrap();

        let vals = read_core_regs_fast(&mut dp, &mut ap, &[0, 1], dl).unwrap();
        assert_eq!(vals, vec![0xAAAA_0001, 0xBBBB_0002]);

        let fallback_vals = read_core_regs_fast(&mut dp, &mut ap, &[REG_PC], dl).unwrap();
        assert_eq!(fallback_vals, vec![0x2000_1234]);

        write_core_regs_fast(&mut dp, &mut ap, &[(0, 0x1357_2468)], dl).unwrap();
        assert!(dp.wire().0.is_empty());
    }
}
