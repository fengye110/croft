mod breakpoints;
pub(crate) mod ehabi;
mod expr;
mod frames;
mod gdb;
mod svd;
mod values;
mod views;
use super::*;
use base64::Engine;
use gimli::{CfaRule, Register, RegisterRule, UnwindSection};
use image::Image;
use link::Client;
use rsp::Regs;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub fn number(s: &str) -> Result<u32> {
    // 允许 Rust/Verilog 风格的数字分隔：0x2000_0000、1_000。
    let s = s.replace('_', "");
    if let Some(x) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Ok(u32::from_str_radix(x, 16)?)
    } else {
        Ok(s.parse()?)
    }
}
fn field<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a[k].as_str().with_context(|| format!("missing string {k}"))
}
fn address(a: &Value, key: &str) -> Result<u32> {
    Ok((i64::from(number(field(a, key)?)?))
        .checked_add(a["offset"].as_i64().unwrap_or(0))
        .context("offset overflow")?
        .try_into()?)
}
/// 解析内存长度。除整数和 `0x` 十六进制外，支持不区分大小写的二进制单位后缀：
/// `256k`、`256K`、`256KB`、`1M`、`1MB`、`1G`、`1GB`（1K = 1024 字节）。
fn length(s: &str) -> Result<u32> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return number(&format!("0x{hex}"));
    }
    let lower = s.to_ascii_lowercase();
    let (digits, mul) = if let Some(v) = lower.strip_suffix("kb") {
        (v, 1024u32)
    } else if let Some(v) = lower.strip_suffix('k') {
        (v, 1024)
    } else if let Some(v) = lower.strip_suffix("mb") {
        (v, 1024 * 1024)
    } else if let Some(v) = lower.strip_suffix('m') {
        (v, 1024 * 1024)
    } else if let Some(v) = lower.strip_suffix("gb") {
        (v, 1024 * 1024 * 1024)
    } else if let Some(v) = lower.strip_suffix('g') {
        (v, 1024 * 1024 * 1024)
    } else if let Some(v) = lower.strip_suffix('b') {
        (v, 1)
    } else {
        (lower.as_str(), 1)
    };
    let n = number(digits.trim())?;
    n.checked_mul(mul).context("memory length overflow")
}
struct Region {
    start: u32,
    end: u64,
    ram: bool,
    exec: bool,
}
const DEFAULT_MEMORY_END: u64 = 0x2800_0000 + 0x0010_0000;

fn default_regions() -> Vec<Region> {
    vec![Region {
        start: 0,
        end: DEFAULT_MEMORY_END,
        ram: true,
        exec: true,
    }]
}
/// DAP attach 的布尔选项缺省值：不区分传输后端，TCP 与 J-Link USB 共用。
fn attach_bool(a: &Value, key: &str) -> Result<bool> {
    match a.get(key) {
        None => Ok(true),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => bail!("{key} must be a boolean"),
    }
}

/// 解析内存区域图：缺省区间同样不区分传输后端。
fn memory_region_map(a: &Value) -> Result<Vec<Region>> {
    if a["memoryRegions"].is_null() {
        Ok(default_regions())
    } else {
        regions(&a["memoryRegions"])
    }
}

fn regions(a: &Value) -> Result<Vec<Region>> {
    let mut out = vec![];
    for r in a.as_array().context("expected memoryRegions array")? {
        let start = number(field(r, "start")?)?;
        let n = length(field(r, "length")?)?;
        let end = start as u64 + n as u64;
        ensure!(n != 0 && end <= 1 << 32, "invalid memory range");
        let kind = field(r, "kind")?;
        ensure!(
            matches!(kind, "deny" | "mmio" | "flash" | "ram"),
            "unknown region"
        );
        if matches!(kind, "deny" | "mmio") {
            out.push(Region {
                start,
                end,
                ram: false,
                exec: false,
            });
            continue;
        }
        out.push(Region {
            start,
            end,
            ram: kind == "ram",
            exec: r["executable"] == true || kind == "flash",
        });
    }
    out.sort_by_key(|r| r.start);
    ensure!(
        out.windows(2).all(|w| w[0].end <= w[1].start as u64),
        "overlapping regions"
    );
    Ok(out)
}
fn load_image(c: &mut Client, img: &Image, map: &[Region], logs: &mut Vec<String>) -> Result<()> {
    ensure!(!img.load.is_empty(), "ELF has no loadable segments");
    for segment in &img.load {
        let end = segment.addr as u64 + segment.size;
        ensure!(
            map.iter()
                .any(|r| r.ram && r.start <= segment.addr && end <= r.end),
            "load segment {:#x}..{:#x} is outside RAM memoryRegions",
            segment.addr,
            end
        );
    }
    if c.is_usb() {
        let pc = img.entry & !1;
        let size = img
            .code
            .get(&pc)
            .context("USB entry is not a Thumb instruction boundary")?
            .len() as u64;
        ensure!(
            map.iter()
                .any(|r| r.ram && r.exec && pc >= r.start && u64::from(pc) + size <= r.end)
                && img.load.iter().any(|s| pc >= s.addr
                    && u64::from(pc) + size <= u64::from(s.addr) + s.data.len() as u64),
            "entry outside loaded executable RAM"
        );
        if let Some(sp) = img.initial_sp {
            ensure!(
                sp % 4 == 0
                    && map
                        .iter()
                        .any(|r| r.ram && sp > r.start && u64::from(sp) <= r.end),
                "bad initial SP {sp:#x}"
            );
        }
        let psr = c.read_reg("xpsr")?;
        ensure!(
            psr & 0x0100_01ff == 0x0100_0000 && psr & 0x0600_fc00 == 0,
            "RAM download needs Thumb Thread mode outside IT block (xPSR={psr:#010x})"
        );
    }
    let total_data: usize = img.load.iter().map(|s| s.data.len()).sum();
    logs.push(format!(
        "[load] writing {} segment(s), {} bytes into target RAM",
        img.load.len(),
        total_data
    ));
    for segment in &img.load {
        if segment.data.is_empty() {
            logs.push(format!(
                "[load] segment {:#010x}..{:#010x} has no file data; skipped",
                segment.addr,
                segment.addr as u64 + segment.size
            ));
            continue;
        }
        let end = segment.addr as u64 + segment.data.len() as u64;
        logs.push(format!(
            "[load] writing {:#010x}..{:#010x} ({} bytes)",
            segment.addr,
            end,
            segment.data.len()
        ));
        c.write_mem(segment.addr, &segment.data)
            .with_context(|| format!("load segment {:#x}..{:#x}", segment.addr, end))?;
    }
    // 大固件逐块回读会把加载时间翻倍；每个段校验首尾即可确认地址与传输。
    for segment in &img.load {
        let data = &segment.data;
        if data.is_empty() {
            continue;
        }
        if c.is_usb() {
            // USB 首发执行 1 KiB 分块全量回读验证
            for (i, chunk) in data.chunks(1024).enumerate() {
                let addr = segment
                    .addr
                    .checked_add((i * 1024).try_into()?)
                    .context("verify overflow")?;
                let got = c.mem(addr, chunk.len())?;
                if let Some(j) = chunk.iter().zip(got).position(|(x, y)| *x != y) {
                    bail!("USB RAM verify mismatch at {:#010x}", addr + j as u32);
                }
            }
            continue;
        }
        let n = data.len().min(16);
        ensure!(
            c.mem(segment.addr, n)? == data[..n],
            "load readback mismatch at {:#x}",
            segment.addr
        );
        if data.len() > n {
            let tail = segment
                .addr
                .checked_add((data.len() - n) as u32)
                .context("load tail address overflow")?;
            ensure!(
                c.mem(tail, n)? == data[data.len() - n..],
                "load readback mismatch at {:#x}",
                tail
            );
        }
    }
    logs.push(format!(
        "[load] readback verified ({} segment(s), {} bytes)",
        img.load.iter().filter(|s| !s.data.is_empty()).count(),
        total_data
    ));
    if let Some(sp) = img.initial_sp {
        ensure!(
            sp % 4 == 0
                && map
                    .iter()
                    .any(|r| r.ram && r.start <= sp && sp as u64 <= r.end),
            "initial SP {sp:#010x} is outside RAM memoryRegions"
        );
        c.write_reg("sp", sp)?;
        logs.push(format!("[load] set SP = {sp:#010x}"));
    } else {
        logs.push(String::from(
            "[load] no initial SP in ELF vector table; SP unchanged",
        ));
    }
    // 加载完成后停在 ELF 入口；这里只写寄存器，不发送继续或单步。
    let pc = img.entry & !1;
    c.write_reg("pc", pc)?;
    logs.push(format!(
        "[load] set PC = {pc:#010x} (ELF entry {:#010x})",
        img.entry
    ));
    Ok(())
}
// A bounded run plan. Each intermediate stop is checked before another step.
struct Plan {
    start: u32,
    until: Option<u32>,
    over: bool,
    left: u32,
    end: Instant,
    /// 指令级单步（`nexti`）：只走一条，不按源码行继续过滤。
    single: bool,
}
pub struct Session {
    svd: String,
    on_fault: bool,
    rules: BTreeMap<String, Vec<breakpoints::Rule>>,
    serial: u32,
    deferred: BTreeMap<String, (String, Value)>,
    pub events: Vec<(&'static str, Value)>,
    pub hit_ids: Vec<u32>,
    auto_hits: u32,
    blocked: bool,
    suspended: Option<(u32, u8, bool)>,
    temp: Option<(u32, u8)>,
    expected_sp: Option<u32>,
    frames: Vec<(u32, Regs)>,
    stack_end: String,
    previous: Regs,
    max_frames: u32,
    /// 可展开变量：子项数据及其从根变量开始的表达式路径（供 `evaluateName`）。
    children: BTreeMap<u32, (values::Item, Option<String>)>,
    next_ref: u32,
    bp_type: u8,
    monitor: bool,
    plan: Option<Plan>,
    step_end: Option<Instant>,
    write_ram: bool,
    write_regs: bool,
    watch: BTreeSet<(u8, u32, u32)>,
    max_steps: u32,
    /// `p` 命令的 `$1`、`$2`… 值历史（只有数字值可再次参与表达式）。
    history: Vec<Option<u64>>,
    /// 控制台 `frame` 选择的求值帧；前端切换选中帧时失效。
    cli_frame: Option<usize>,
    last_request_frame: Option<usize>,
    cli_watches: Vec<breakpoints::CliWatch>,
    dap_watch: BTreeSet<(u8, u32, u32)>,
    pending_watch_delete: Vec<u32>,
    list_cursor: Option<(std::path::PathBuf, u64)>,
    next_type_id: usize,
    program: String,

    pub c: Client,
    img: Image,
    map: Vec<Region>,
    regs: Regs,
    epoch: u32,
    installed: BTreeSet<(u32, u8)>,
    pub running: bool,
    resume_on_config_done: bool,
    step: bool,
    interrupt_at: Option<Instant>,
    deadline: Option<Instant>,
    pause_ms: u64,
    close_only: bool,
}
pub fn writes_enabled() -> bool {
    // 默认允许写目标 RAM；仅显式 CROFT_M3_ALLOW_WRITES=0 时禁用。
    std::env::var("CROFT_M3_ALLOW_WRITES").as_deref() != Ok("0")
}
impl Session {
    fn invalidate(&mut self) -> Result<()> {
        self.frames.clear();
        self.children.clear();
        self.cli_frame = None;
        self.last_request_frame = None;
        self.list_cursor = None;
        self.epoch = self
            .epoch
            .checked_add(1024)
            .filter(|n| *n < (1 << 29) - 1024)
            .context("handle limit")?;
        Ok(())
    }
    fn safe_ram(&self, p: u32, n: usize) -> bool {
        n > 0
            && n <= 256
            && p as u64 + n as u64 <= 0xe0000000
            && self
                .map
                .iter()
                .any(|r| r.ram && !r.exec && r.start <= p && p as u64 + n as u64 <= r.end)
    }
    /// watchpoint 只观察不写目标，可执行 SRAM 也应允许设置观察点；
    /// 写路径的 `safe_ram`（排除可执行区）不适用于 watch。
    fn watch_ram(&self, p: u32, n: usize) -> bool {
        n > 0
            && n <= 4
            && p as u64 + n as u64 <= 0xe0000000
            && self
                .map
                .iter()
                .any(|r| r.ram && r.start <= p && p as u64 + n as u64 <= r.end)
    }
    fn watch_id(&self, name: &str) -> Result<(u32, u32)> {
        let &[(p, n)] = self
            .img
            .data
            .get(name)
            .context("expected ELF data symbol")?
            .as_slice()
        else {
            bail!("ambiguous data symbol")
        };
        ensure!(
            matches!(n, 1 | 2 | 4) && p % n as u32 == 0 && self.watch_ram(p, n as usize),
            "need aligned 1/2/4 byte RAM object"
        );
        Ok((p, n as u32))
    }
    fn temp_type(&self) -> u8 {
        if self.c.is_usb() { self.bp_type } else { 1 }
    }
    fn release_temp(&mut self) -> Result<()> {
        if let Some((addr, k)) = self.temp {
            self.c.point(false, self.temp_type(), addr, k.into())?;
            self.temp = None
        }
        Ok(())
    }
    // RSP servers can immediately trap again when resuming on a live breakpoint.
    // Remove exactly our point for one instruction, then put it back before resuming.
    fn resume(&mut self, step: bool) -> Result<()> {
        let pc = self.pc();
        if let Some(&(addr, kind)) = self.installed.iter().find(|v| v.0 == pc) {
            self.c.point(false, self.bp_type, addr, kind.into())?;
            self.suspended = Some((addr, kind, !step));
            self.step_end
                .get_or_insert(Instant::now() + Duration::from_secs(5));
            self.c.run(true)
        } else {
            self.c.run(step)
        }
    }
    fn start_plan(&mut self, cmd: &str) -> Result<()> {
        self.expected_sp = None;
        let mut target = self.plan.as_ref().and_then(|p| p.until);
        if cmd == "stepOut" {
            self.expected_sp = self.frames.get(1).and_then(|(_, r)| r.get("sp").copied());
            ensure!(
                self.expected_sp.is_some() && self.regs["xpsr"] & 511 == 0,
                "no trusted caller frame"
            );
        }
        if cmd == "next" && self.regs["xpsr"] & 511 == 0 {
            let pc = self.pc();
            let bytes = self.instruction(pc)?;
            let first = u16::from_le_bytes([bytes[0], bytes[1]]);
            let call = first & 0xff87 == 0x4780
                || (bytes.len() == 4 && first & 0xf800 == 0xf000 && bytes[3] & 0xd0 == 0xd0);
            if call && self.regs["xpsr"] & 0x0600fc00 == 0 {
                target = pc.checked_add(bytes.len() as u32);
                self.expected_sp = self.regs.get("sp").copied();
                if let Some(plan) = self.plan.as_mut() {
                    plan.until = target
                }
            }
        }
        if let Some(addr) = target
            && self.expected_sp.is_some()
            && addr != self.pc()
            && !self.installed.iter().any(|p| p.0 == addr)
        {
            let kind = if self.instruction(addr)?.len() == 4 {
                3
            } else {
                2
            };
            if self.temp_type() == 0
                && !self
                    .map
                    .iter()
                    .any(|r| r.ram && r.exec && addr >= r.start && u64::from(addr) + 4 <= r.end)
            {
                return self.resume(self.step);
            }
            match self.c.point(true, self.temp_type(), addr, kind.into()) {
                Ok(()) => {
                    self.temp = Some((addr, kind));
                    return self.resume(false);
                }
                Err(e) if self.c.lost => return Err(e),
                Err(_) => self
                    .notice("temporary hardware breakpoint unavailable, using bounded single-step"),
            }
        }
        self.resume(self.step)
    }
    fn plan(&mut self, cmd: &str, args: &Value) -> Result<Option<Plan>> {
        let nexti = cmd == "next" && args["granularity"] == "instruction";
        if cmd == "continue" || cmd == "stepIn" && args["granularity"] == "instruction" {
            return Ok(None);
        }
        let start = self.pc();
        let mut until = None;
        if nexti {
            // 指令级 next：只走一条；start_plan 若识别到 bl 会改用临时断点跳过调用。
        } else if cmd == "stepOut" {
            let stack = self.stack()?;
            let frames = stack["stackFrames"].as_array().context("stack")?;
            ensure!(
                frames.len() >= 2,
                "no caller frame (finish from outermost frame)"
            );
            until = Some(number(field(&frames[1], "instructionPointerReference")?)?);
        } else if self.img.line(start).is_none() {
            return Ok(None);
        }
        self.instruction(start)?;
        Ok(Some(Plan {
            start,
            until,
            over: cmd == "next" && !nexti,
            left: if nexti { 1 } else { self.max_steps },
            end: Instant::now() + Duration::from_secs(5),
            single: nexti,
        }))
    }
    fn keep_stepping(&mut self, stop: &str) -> bool {
        let pc = self.pc();
        let Some(plan) = self.plan.as_mut() else {
            return false;
        };
        if plan.single {
            return false;
        }
        if self.deadline.is_some()
            || self.regs["xpsr"] & 511 != 0
            || self.installed.iter().any(|v| v.0 == pc)
            || !self.img.code.contains_key(&pc)
            || !matches!(stop.get(..3), Some("T05" | "S05"))
            || stop.contains("watch:")
            || stop.contains("break:")
            || Instant::now() >= plan.end
            || plan.left <= 1
            || plan.start == pc
        {
            return false;
        }
        plan.left -= 1;
        if let Some(goal) = plan.until {
            return pc != goal
                || self
                    .expected_sp
                    .is_some_and(|sp| self.regs.get("sp") != Some(&sp));
        }
        let in_callee = plan.over
            && self.img.function(pc) != self.img.function(plan.start)
            && self.regs.get("lr").is_some_and(|lr| {
                self.img.function((lr & !1).saturating_sub(1)) == self.img.function(plan.start)
            });
        in_callee || self.img.line(pc) == self.img.line(plan.start)
    }

    pub fn attach(a: &Value, logs: &mut Vec<String>) -> Result<Self> {
        let usb_spec = target::TargetSpec::parse_dap_usb(a)?;
        let direct_usb = usb_spec.is_some();
        let load_on_attach = attach_bool(a, "loadOnAttach")?;
        let stop_at_entry = attach_bool(a, "stopAtEntry")?;
        if load_on_attach {
            ensure!(
                writes_enabled(),
                "loadOnAttach requires target writes; CROFT_M3_ALLOW_WRITES=0 disables them"
            );
            ensure!(
                a["allowMemoryWrite"] != false,
                "loadOnAttach requires allowMemoryWrite"
            );
        }
        for (k, v) in a.as_object().context("invalid attach")? {
            match k.as_str() {
                "allowMonitor" if v == true => (),
                "breakpointMode"
                    if v == "softwareRam"
                        && a["allowSoftwareBreakpoints"] == true
                        && writes_enabled() => {}
                "allowSoftwareBreakpoints" | "allowMemoryWrite" | "allowRegisterWrite"
                    if v == true && writes_enabled() => {}
                "allowSoftwareBreakpoints" | "allowMemoryWrite" | "allowRegisterWrite"
                    if v == true =>
                {
                    bail!("{k} requires target writes; CROFT_M3_ALLOW_WRITES=0 disables them")
                }
                "breakpointMode" if v == "softwareRam" => {
                    ensure!(
                        a["allowSoftwareBreakpoints"] == true,
                        "softwareRam requires allowSoftwareBreakpoints"
                    );
                    bail!(
                        "softwareRam requires target writes; CROFT_M3_ALLOW_WRITES=0 disables them"
                    )
                }
                "svdFile"
                | "loadOnAttach"
                | "stopAtEntry"
                | "maxFrames"
                | "maxStepInstructions"
                | "program"
                | "target"
                | "jlink"
                | "jlinkSerial"
                | "jlinkIndex"
                | "jlinkPort"
                | "swdSpeedKhz"
                | "swdAp"
                | "sourceFileMap"
                | "memoryRegions"
                | "registerProfile"
                | "connectTimeoutMs"
                | "requestTimeoutMs"
                | "pauseTimeoutMs"
                | "type"
                | "name"
                | "request" => (),
                "allowSoftwareBreakpoints"
                | "allowMemoryWrite"
                | "allowRegisterWrite"
                | "allowMonitor"
                    if v == false => {}
                "breakpointMode" if v == "hardware" => (),
                "faultRead" if v == "onDemand" || v == "onFault" => (),
                "detachMode" if v == "protocol" || v == "closeOnly" => (),
                _ => bail!("unsupported attach option {k}"),
            }
        }
        let svd = if let Some(path) = a["svdFile"].as_str() {
            let meta = std::fs::metadata(path)?;
            ensure!(meta.is_file() && meta.len() <= 16 << 20, "invalid SVD");
            let text = std::fs::read_to_string(path)?;
            svd::inspect(&text, None, None)?;
            text
        } else {
            String::new()
        };
        let program = field(a, "program")?;
        logs.push(format!("[elf] loading {program}"));
        let img = Image::load(program, &a["sourceFileMap"]).map_err(|e| {
            logs.push(format!("[elf] load failed: {e:#}"));
            e
        })?;
        logs.push(format!(
            "[elf] entry={:#010x} initial_sp={} segments={} ({} bytes)",
            img.entry,
            img.initial_sp
                .map(|sp| format!("{sp:#010x}"))
                .unwrap_or_else(|| String::from("none")),
            img.load.len(),
            img.load.iter().map(|s| s.size).sum::<u64>(),
        ));
        logs.push(format!(
            "[elf] segments: {}",
            img.load
                .iter()
                .map(|s| format!(
                    "{:#010x}..{:#010x} ({} bytes)",
                    s.addr,
                    s.addr as u64 + s.size,
                    s.size
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let source_files = img
            .lines
            .values()
            .filter_map(|v| v.as_ref().map(|(p, _)| p))
            .collect::<BTreeSet<_>>()
            .len();
        let source_lines = img.lines.values().filter(|v| v.is_some()).count();
        logs.push(format!(
            "[elf] code={} instructions, functions={}, source={} files/{} lines, data_symbols={}, unwind_entries={}",
            img.code.len(),
            img.funcs.len(),
            source_files,
            source_lines,
            img.data.len(),
            img.ehabi.len()
        ));
        let map = memory_region_map(a)?;
        logs.push(format!(
            "[m3] memory regions: {}",
            map.iter()
                .map(|r| format!(
                    "{:#010x}..{:#010x} {}{}",
                    r.start,
                    r.end,
                    if r.ram { "ram" } else { "rom/protected" },
                    if r.exec { " exec" } else { "" }
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let ms = |key: &str, default: u64| -> Result<u64> {
            let n = a[key].as_u64().unwrap_or(default);
            ensure!((100..=60000).contains(&n), "bad timeout");
            Ok(n)
        };
        let pause_ms = ms("pauseTimeoutMs", 3000)?;
        let connect_ms = ms("connectTimeoutMs", 5000)?;
        let request_ms = ms("requestTimeoutMs", 2000)?;
        if direct_usb && load_on_attach && !stop_at_entry {
            ensure!(
                img.initial_sp.is_some(),
                "USB 自动运行 (stopAtEntry=false) 要求 ELF 包含有效向量表初始 SP"
            );
        }
        let mut c = if let Some(spec) = usb_spec {
            logs.push(format!(
                "[usb] connecting to {} (timeout {connect_ms} ms)",
                spec.describe()
            ));
            let mut link = Client::connect_usb(&spec, connect_ms, request_ms).map_err(|e| {
                logs.push(format!("[usb] connection failed: {e:#}"));
                e
            })?;
            logs.push(format!(
                "[usb] connected {} ({})",
                link.peer_string(),
                link.version().unwrap_or_default()
            ));
            link
        } else {
            let target = field(a, "target")?;
            logs.push(format!(
                "[gdb] connecting to {target} (timeout {connect_ms} ms)"
            ));
            let mut c = Client::connect(target, connect_ms, request_ms).map_err(|e| {
                logs.push(format!("[gdb] connection to {target} failed: {e:#}"));
                e
            })?;
            let peer = c.peer_string();
            if peer == target.trim() {
                logs.push(format!("[gdb] connected to {peer}"));
            } else {
                logs.push(format!("[gdb] connected to {peer} (target {target})"));
            }
            c.init(a["registerProfile"].as_str()).map_err(|e| {
                logs.push(format!("[gdb] RSP initialization failed: {e:#}"));
                e
            })?;
            logs.push(String::from(
                "[gdb] RSP initialized (Cortex-M3 target verified)",
            ));
            c
        };
        if load_on_attach {
            load_image(&mut c, &img, &map, logs).map_err(|e| {
                logs.push(format!("[load] failed: {e:#}"));
                e
            })?;
        } else {
            logs.push(String::from(
                "[load] loadOnAttach=false: skipping ELF load and PC/SP setup",
            ));
        }
        let regs = c.regs().map_err(|e| {
            logs.push(format!("[m3] register read failed: {e:#}"));
            e
        })?;
        logs.push(format!(
            "[m3] target halted: PC={:#010x} SP={:#010x} xPSR={:#010x}",
            regs.get("pc").copied().unwrap_or(0),
            regs.get("sp").copied().unwrap_or(0),
            regs.get("xpsr").copied().unwrap_or(0)
        ));
        if direct_usb && load_on_attach {
            ensure!(
                regs.get("xpsr").copied().unwrap_or(0) & 0x0100_01ff == 0x0100_0000,
                "unexpected xPSR after USB ELF load"
            );
        }
        if load_on_attach {
            let pc = *regs.get("pc").context("missing pc")?;
            if (pc & !1) != (img.entry & !1) {
                logs.push(format!(
                    "[m3] PC mismatch: target PC={pc:#010x}, ELF entry={:#010x}",
                    img.entry & !1
                ));
                bail!(
                    "target PC {pc:#010x} differs from ELF entry {:#010x} after load",
                    img.entry & !1
                );
            }
            if let Some(sp) = img.initial_sp
                && regs.get("sp") != Some(&sp)
            {
                logs.push(format!(
                    "[m3] SP mismatch: target SP={:#010x}, ELF initial SP={sp:#010x}",
                    regs.get("sp").copied().unwrap_or(0)
                ));
                bail!(
                    "target SP {:#010x} differs from ELF initial SP {sp:#010x} after load",
                    regs.get("sp").copied().unwrap_or(0)
                );
            }
        }
        let next_type_id = img
            .locals
            .types
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .saturating_add(1);
        let program = program.to_string();
        Ok(Self {
            plan: None,
            step_end: None,
            watch: BTreeSet::new(),
            rules: BTreeMap::new(),
            serial: 0,
            deferred: BTreeMap::new(),
            events: vec![],
            hit_ids: vec![],
            auto_hits: 0,
            blocked: false,
            suspended: None,
            temp: None,
            expected_sp: None,
            frames: vec![],
            previous: Regs::new(),
            stack_end: String::new(),
            svd,
            on_fault: a["faultRead"] == "onFault",
            max_frames: a["maxFrames"].as_u64().unwrap_or(64).clamp(1, 256) as u32,
            children: BTreeMap::new(),
            next_ref: 1 << 29,
            bp_type: if a["breakpointMode"] == "softwareRam" {
                0
            } else {
                1
            },
            monitor: a["allowMonitor"] == true,
            write_ram: a["allowMemoryWrite"] != false && writes_enabled(),
            write_regs: a["allowRegisterWrite"] == true,
            max_steps: a["maxStepInstructions"]
                .as_u64()
                .unwrap_or(4096)
                .clamp(1, 65536) as u32,
            history: Vec::new(),
            cli_frame: None,
            last_request_frame: None,
            cli_watches: Vec::new(),
            dap_watch: BTreeSet::new(),
            pending_watch_delete: Vec::new(),
            list_cursor: None,
            next_type_id,
            program,
            c,
            img,
            map,
            regs,
            epoch: 100,
            installed: BTreeSet::new(),
            running: false,
            resume_on_config_done: load_on_attach && !stop_at_entry,
            step: false,
            interrupt_at: None,
            deadline: None,
            pause_ms,
            close_only: a["detachMode"] == "closeOnly",
        })
    }
    /// `stopAtEntry: false`：加载完成且客户端 configurationDone 后从入口继续运行。
    pub fn start_after_configuration_done(&mut self) -> Result<bool> {
        if !self.resume_on_config_done {
            return Ok(false);
        }
        self.resume_on_config_done = false;
        self.handle("continue", &json!({}))?;
        Ok(true)
    }
    fn read(&mut self, a: u32, n: usize, code: bool, stack: bool) -> Result<Vec<u8>> {
        ensure!(
            n > 0
                && n <= 4096
                && (a as u64 + n as u64) <= 0xe0000000
                && self.map.iter().any(|r| r.start <= a
                    && a as u64 + n as u64 <= r.end
                    && (r.ram || r.exec)
                    && (!code || r.exec)
                    && (!stack || r.ram)),
            "memory denied {a:#x}, check memoryRegions"
        );
        let mut b = self.c.mem(a, n)?;
        if code {
            self.c.overlay_code(a, &mut b)?;
        }
        Ok(b)
    }
    fn pc(&self) -> u32 {
        self.regs["pc"] & !1
    }
    fn instruction(&mut self, a: u32) -> Result<Vec<u8>> {
        let b = self
            .img
            .code
            .get(&a)
            .context("not an ELF instruction boundary")?
            .clone();
        ensure!(
            self.read(a, b.len(), true, false)? == b,
            "ELF mismatch at {a:#x}"
        );
        Ok(b)
    }
    fn prune(&mut self) -> Result<()> {
        let needed: BTreeSet<u32> = self
            .rules
            .values()
            .flatten()
            .flat_map(|r| r.points.iter().copied())
            .collect();
        for (p, k) in self.installed.clone() {
            if !needed.contains(&p) {
                self.c
                    .point(false, self.bp_type, p, k.into())
                    .with_context(|| format!("breakpoint may remain at {p:#x}"))?;
                self.installed.remove(&(p, k));
            }
        }
        Ok(())
    }
    fn disasm(&mut self, a: u32, offset: i64, count: usize) -> Result<Value> {
        ensure!(
            (1..=256).contains(&count) && offset.unsigned_abs() <= 4096,
            "instruction range"
        );
        let mut pc = a;
        for _ in 0..offset.unsigned_abs() {
            pc = if offset < 0 {
                let (&p, b) = self
                    .img
                    .code
                    .range(..pc)
                    .next_back()
                    .context("before code")?;
                ensure!(p.checked_add(b.len() as u32) == Some(pc), "code gap");
                p
            } else {
                pc.checked_add(self.img.code.get(&pc).context("boundary")?.len() as u32)
                    .context("overflow")?
            }
        }
        let mut v = vec![];
        for _ in 0..count {
            let Some(b) = self.img.code.get(&pc).cloned() else {
                v.push(json!({"address":format!("{pc:#010x}"),"instruction":"<unavailable>","presentationHint":"invalid"}));
                continue;
            };
            let bytes = self.read(pc, b.len(), true, false)?;
            ensure!(bytes == b, "target differs from ELF at {pc:#x}");
            let mut i = json!({"address":format!("{pc:#010x}"),"instructionBytes":hex::encode(&bytes),"instruction":image::dis(&bytes)});
            if let Some((path, line)) = self.img.line(pc) {
                i["location"] = json!({"path":path});
                i["line"] = json!(line)
            }
            v.push(i);
            pc = pc.checked_add(b.len() as u32).context("overflow")?;
        }
        Ok(json!({"instructions":v}))
    }
    fn stack_word(&mut self, a: u32) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.read(a, 4, false, true)?.try_into().unwrap(),
        ))
    }
    fn fault(&mut self) -> Result<String> {
        let ipsr = self.regs["xpsr"] & 511;
        ensure!((3..=6).contains(&ipsr), "not in Fault handler");
        let c = self.c.word(0xe000ed28)?;
        let h = self.c.word(0xe000ed2c)?;
        let mut s = format!("IPSR={ipsr} CFSR={c:#010x} HFSR={h:#010x}");
        for (bit, name) in [
            (0, "IACCVIOL"),
            (1, "DACCVIOL"),
            (3, "MUNSTKERR"),
            (4, "MSTKERR"),
            (8, "IBUSERR"),
            (9, "PRECISERR"),
            (10, "IMPRECISERR (PC may be unrelated)"),
            (11, "UNSTKERR"),
            (12, "STKERR"),
            (16, "UNDEFINSTR"),
            (17, "INVSTATE"),
            (18, "INVPC"),
            (19, "NOCP"),
            (24, "UNALIGNED"),
            (25, "DIVBYZERO"),
        ] {
            if c & (1 << bit) != 0 {
                s.push(' ');
                s.push_str(name)
            }
        }
        if h & 0x40000000 != 0 {
            s.push_str(" FORCED")
        }
        for (bit, k, a) in [(15, "BFAR", 0xe000ed38), (7, "MMFAR", 0xe000ed34)] {
            if c & (1 << bit) != 0 {
                s += &format!(" {k}={:#010x}", self.c.word(a)?)
            }
        }
        if h & 2 != 0 {
            s.push_str(" VECTTBL");
        }
        if h & (1 << 31) != 0 {
            s.push_str(" DEBUGEVT");
        }
        if c & 0x1818 == 0
            && self.regs.get("lr") == Some(&0xfffffffd)
            && let Some(&psp) = self.regs.get("psp")
            && psp % 4 == 0
            && let Ok(b) = self.read(psp, 32, false, true)
        {
            let pc = u32::from_le_bytes(b[24..28].try_into()?);
            let x = u32::from_le_bytes(b[28..].try_into()?);
            if x & 0x010001ff == 0x01000000 {
                s += &format!(
                    " candidate only: PSP frame PC={pc:#010x} prior SP={:#010x}",
                    psp + 32 + ((x >> 9) & 1) * 4
                )
            }
        }
        Ok(s)
    }
    pub fn handle(&mut self, cmd: &str, a: &Value) -> Result<Value> {
        // 按源文件生成反汇编只读取 ELF，不依赖目标停机，运行中也可打开。
        if cmd == "croft/disassembleSource" {
            let path = field(a, "path")?;
            return Ok(json!({"text": self.source_disasm_text(path)?}));
        }
        if cmd == "croft/disassembleAddress" {
            let addr = match &a["address"] {
                Value::String(s) => number(s)?,
                v => u32::try_from(v.as_u64().context("missing address")?)
                    .context("address overflow")?,
            };
            let (text, function, start, source) = self.address_disasm_text(addr)?;
            let mut body = json!({"text": text, "function": function, "start": start});
            if let Some((path, line)) = source {
                body["source"] = json!({"path": path.to_string_lossy(), "line": line});
            }
            return Ok(body);
        }
        if cmd == "threads" {
            return Ok(json!({"threads":[{"id":1,"name":"Cortex-M3"}]}));
        }
        if cmd == "pause" {
            ensure!(self.running, "already stopped");
            if self.deadline.is_none() {
                // Let an in-flight breakpoint step complete before sending Ctrl-C.
                // Two stop replies would desynchronize the next register request.
                if self.suspended.is_some() {
                    self.interrupt_at =
                        Some(Instant::now() + Duration::from_millis((self.pause_ms / 2).min(150)));
                } else {
                    self.c.interrupt()?;
                }
                self.deadline = Some(Instant::now() + Duration::from_millis(self.pause_ms));
            }
            return Ok(json!({}));
        }
        if self.running
            && matches!(
                cmd,
                "setBreakpoints" | "setInstructionBreakpoints" | "setFunctionBreakpoints"
            )
        {
            return self.queue_bp(cmd, a);
        }
        // 前端从 WATCH 删除/编辑表达式时同步删除控制台创建的 watchpoint；
        // 目标运行中先记下编号，等下次停机再卸载 RSP watchpoint。
        if cmd == "croft/deleteBreakpoints" {
            let ids: Vec<u32> = a["numbers"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|x| x.as_u64().and_then(|n| u32::try_from(n).ok()))
                        .collect()
                })
                .unwrap_or_default();
            if self.running {
                self.pending_watch_delete.extend(ids);
            } else {
                self.remove_cli_watches_silent(&ids)?;
            }
            return Ok(json!({}));
        }
        ensure!(!self.running, "target running, pause first");
        match cmd {
            "setFunctionBreakpoints" | "setBreakpoints" | "setInstructionBreakpoints" => {
                self.replace(a, cmd)
            }
            "setExceptionBreakpoints" if a["filters"].as_array().is_none_or(Vec::is_empty) => {
                Ok(json!({}))
            }
            "writeMemory" => {
                ensure!(self.write_ram, "memory writes disabled");
                let p = address(a, "memoryReference")?;
                let b = base64::engine::general_purpose::STANDARD.decode(field(a, "data")?)?;
                ensure!(
                    self.safe_ram(p, b.len()) && b.len() <= 64,
                    "only 1..64 bytes of non-executable RAM"
                );
                self.c.write_dap(p, &b)?;
                self.invalidate()?;
                ensure!(self.c.mem(p, b.len())? == b, "RAM readback mismatch");
                Ok(json!({"bytesWritten":b.len()}))
            }
            "setVariable" => {
                ensure!(
                    self.write_regs && a["variablesReference"] == self.epoch,
                    "register writes disabled or stale"
                );
                let k = field(a, "name")?;
                // Registers 面板的值含 `0x... (dec, bin)` 显示后缀；写回时
                // 取第一个数值 token，用户直接确认预填值或输入纯数值都可。
                let raw = field(a, "value")?;
                let v = number(
                    raw.split_whitespace()
                        .next()
                        .context("missing register value")?,
                )?;
                ensure!((0..13).any(|i| format!("r{i}") == k), "only r0-r12");
                self.c.write_reg(k, v)?;
                self.invalidate()?;
                self.regs = self.c.regs().inspect_err(|_| self.c.lost = true)?;
                ensure!(self.regs.get(k) == Some(&v), "register readback mismatch");
                Ok(json!({"value":format!("{v:#010x}"),"variablesReference":0}))
            }
            "dataBreakpointInfo" => {
                let name = field(a, "name")?;
                self.watch_id(name)?;
                Ok(
                    json!({"dataId":name,"description":name,"accessTypes":["write","read","readWrite"],"canPersist":false}),
                )
            }
            "setDataBreakpoints" => self.watches(a),
            "continue" | "stepIn" | "next" | "stepOut" => {
                ensure!(self.regs["xpsr"] & 0x1000000 != 0, "invalid Thumb state");
                ensure!(!self.blocked, "reconnect after breakpoint restore failure");
                self.prune()?;
                self.step = cmd != "continue";
                self.plan = self.plan(cmd, a)?;
                self.step_end = self.step.then(|| Instant::now() + Duration::from_secs(5));
                self.auto_hits = 0;
                self.hit_ids.clear();
                self.release_temp()?;
                self.start_plan(cmd)?;
                self.running = true;
                Ok(json!({"allThreadsContinued":true}))
            }
            "stackTrace" => self.stack_page(a),
            "scopes" => self.scopes(a),
            "variables" => self.variables(a),
            "evaluate" => self.evaluate_value(a),
            "exceptionInfo" => Ok(
                json!({"exceptionId":format!("IPSR {}",self.regs["xpsr"]&511),"description":self.fault()?,"breakMode":"always"}),
            ),
            "disassemble" => self.disasm(
                address(a, "memoryReference")?,
                a["instructionOffset"].as_i64().unwrap_or(0),
                a["instructionCount"].as_u64().context("count")? as usize,
            ),
            "readMemory" => {
                let p = address(a, "memoryReference")?;
                let b = self.read(
                    p,
                    a["count"].as_u64().context("count")? as usize,
                    false,
                    false,
                )?;
                Ok(
                    json!({"address":format!("{p:#010x}"),"data":base64::engine::general_purpose::STANDARD.encode(b)}),
                )
            }
            _ => bail!("unsupported request {cmd}"),
        }
    }
    pub fn poll(&mut self) -> Result<Option<&'static str>> {
        if !self.running {
            return Ok(None);
        }
        let Some(stop) = self.c.poll()? else {
            if self.interrupt_at.is_some_and(|d| Instant::now() >= d) {
                self.interrupt_at = None;
                self.c.interrupt()?;
            }
            if self.step_end.is_some_and(|t| Instant::now() >= t) && self.deadline.is_none() {
                self.handle("pause", &Value::Null)?;
            }
            ensure!(
                self.deadline.is_none_or(|d| Instant::now() < d),
                "pause timeout"
            );
            return Ok(None);
        };
        ensure!(
            rsp::stopped(&stop),
            "target exited or unexpected stop: {stop}"
        );
        self.interrupt_at = None;
        self.running = false;
        self.invalidate()?;
        self.previous = self.regs.clone();
        self.regs = self.c.regs()?;
        let transient = self.temp;
        let mut resume_after = false;
        if let Some((addr, kind, go)) = self.suspended.take() {
            if let Err(e) = self.c.point(true, self.bp_type, addr, kind.into()) {
                self.installed.remove(&(addr, kind));
                self.release_temp()?;
                self.notice(&format!(
                    "breakpoint restore failed at {addr:#x}: {e}. Reconnect before continuing"
                ));
                self.blocked = true;
                return Ok(Some("pause"));
            }
            resume_after = go;
        }
        self.hit_ids.clear();
        let pc = self.pc();
        let breakpoint = self.installed.iter().any(|x| x.0 == pc);
        let safe = self.deadline.is_none()
            && self.regs["xpsr"] & 511 == 0
            && !stop.contains("watch:")
            && matches!(stop.get(..3), Some("S05" | "T05"));
        if resume_after
            && safe
            && !breakpoint
            && transient.is_none_or(|v| v.0 != pc)
            && self.deferred.is_empty()
            && !stop.contains("break:")
        {
            if !self.step {
                self.step_end = None
            }
            self.c.run(false)?;
            self.running = true;
            return Ok(None);
        }
        self.release_temp()?;
        if breakpoint && safe {
            match self.hit() {
                Ok(false) if !self.step && self.auto_hits < 4096 && self.deferred.is_empty() => {
                    self.auto_hits += 1;
                    self.resume(false)?;
                    self.running = true;
                    return Ok(None);
                }
                Err(e) => self.notice(&format!("condition failed, staying stopped: {e}")),
                _ => (),
            }
        }
        let queued = !self.deferred.is_empty();
        self.flush_bp();
        if !self.pending_watch_delete.is_empty() {
            let ids = std::mem::take(&mut self.pending_watch_delete);
            if let Err(e) = self.remove_cli_watches_silent(&ids) {
                self.notice(&format!("watchpoint delete failed: {e}"));
            }
        }
        if !queued
            && transient.is_none()
            && !breakpoint
            && self.keep_stepping(&stop)
            && self.instruction(self.pc()).is_ok()
        {
            self.c.run(true)?;
            self.running = true;
            return Ok(None);
        }
        if let Some((goal, _)) = transient
            && pc == goal
            && self
                .expected_sp
                .is_some_and(|sp| self.regs.get("sp") != Some(&sp))
        {
            self.notice("return address hit in another frame, check recursion");
        }
        if self
            .plan
            .as_ref()
            .is_some_and(|p| (!p.single && p.left <= 1) || p.end <= Instant::now())
        {
            self.notice("step budget reached");
        }
        if self.on_fault && (3..=6).contains(&(self.regs["xpsr"] & 511)) {
            let text = self
                .fault()
                .unwrap_or_else(|e| format!("Fault diagnostics unavailable {e}"));
            self.notice(&text);
        }
        self.plan = None;
        self.step_end = None;
        let paused = self.deadline.take().is_some();
        Ok(Some(
            if stop == "S0b" || (3..=6).contains(&(self.regs["xpsr"] & 511)) {
                "exception"
            } else if stop.contains("watch:") {
                "data breakpoint"
            } else if breakpoint {
                "breakpoint"
            } else if paused {
                "pause"
            } else if self.step {
                "step"
            } else {
                "breakpoint"
            },
        ))
    }
    pub fn close(&mut self) -> Result<()> {
        if self.running {
            self.handle("pause", &Value::Null)?;
            while self.poll()?.is_none() {}
        }
        self.release_temp()?;
        self.clear_watches()?;
        self.rules.clear();
        self.prune()?;
        if !self.close_only || self.c.is_usb() {
            self.c.detach()?
        }
        Ok(())
    }
}
#[test]
fn ranges() {
    assert!(regions(&json!([{"kind":"ram","start":"0xfffffffe","length":"4"}])).is_err());
}

#[test]
fn memory_length_units_and_default_regions() {
    for value in [
        "256k", "256K", "256KB", "256kB", "256Kb", "256 KB", "262144",
    ] {
        assert_eq!(length(value).unwrap(), 256 * 1024, "{value}");
    }
    assert_eq!(length("0x40000").unwrap(), 256 * 1024);
    assert_eq!(length("0X40000").unwrap(), 256 * 1024);
    assert_eq!(length("0x0004_0000").unwrap(), 256 * 1024);
    assert_eq!(length("1_024KB").unwrap(), 1024 * 1024);
    assert_eq!(length("1M").unwrap(), 1024 * 1024);
    assert_eq!(length("1MB").unwrap(), 1024 * 1024);
    assert_eq!(length("1G").unwrap(), 1024 * 1024 * 1024);
    assert_eq!(number("0x2000_0000").unwrap(), 0x2000_0000);
    assert_eq!(number("0X2000_0000").unwrap(), 0x2000_0000);
    assert_eq!(number("1_000").unwrap(), 1000);
    let parsed = regions(&json!([
        {"kind": "ram", "start": "0x2000_0000", "length": "508KB"}
    ]))
    .unwrap();
    assert_eq!(parsed[0].start, 0x2000_0000);
    assert_eq!(parsed[0].end, 0x2000_0000u64 + 508 * 1024);
    for bad in ["", "K", "12XB", "4G", "-1K"] {
        assert!(length(bad).is_err(), "{bad}");
    }

    let default = default_regions();
    assert_eq!(default.len(), 1);
    assert_eq!(default[0].start, 0);
    assert_eq!(default[0].end, 0x2800_0000u64 + (1 << 20));
    assert_eq!(default[0].end, 0x2810_0000);
    assert!(default[0].ram && default[0].exec);
}

#[test]
fn usb_and_tcp_share_attach_defaults() {
    for a in [
        json!({}),
        json!({"target": "127.0.0.1:2331"}),
        json!({"jlink": true}),
        json!({"jlinkIndex": 0}),
        json!({"jlinkSerial": "004294967295"}),
    ] {
        assert!(attach_bool(&a, "loadOnAttach").unwrap(), "{a}");
        assert!(attach_bool(&a, "stopAtEntry").unwrap(), "{a}");
        let map = memory_region_map(&a).unwrap();
        assert_eq!(map.len(), 1, "{a}");
        assert_eq!(map[0].start, 0);
        assert_eq!(map[0].end, 0x2810_0000);
        assert!(map[0].ram && map[0].exec);
        assert_ne!(a["allowMemoryWrite"], json!(false), "{a}");
    }
    assert!(!attach_bool(&json!({"loadOnAttach": false}), "loadOnAttach").unwrap());
    assert!(attach_bool(&json!({"stopAtEntry": "yes"}), "stopAtEntry").is_err());
    let explicit = memory_region_map(&json!({
        "memoryRegions": [{"kind": "ram", "start": "0x20000000", "length": "508KB"}]
    }))
    .unwrap();
    assert_eq!(explicit.len(), 1);
    assert_eq!(explicit[0].start, 0x2000_0000);
}
