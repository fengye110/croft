//! 连接规格、探针快照身份模型、访问类别与机器错误码定义。

use std::{fmt, net::SocketAddr};

use serde_json::{Value, json};

/// 默认 SWD 初始/目标频率（kHz）。
pub const DEFAULT_SWD_SPEED_KHZ: u16 = 1_000;
/// 允许配置的最小 SWD 频率（kHz）。
pub const MIN_SWD_SPEED_KHZ: u16 = 100;
/// 允许配置的最大 SWD 频率（kHz）。
pub const MAX_SWD_SPEED_KHZ: u16 = 50_000;

/// 稳定的机器错误码（供 CLI / UI / 自动化精确分支与诊断）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetErrorCode {
    MissingTransport,
    ConflictingOptions,
    FeatureDisabled,
    ProbeNotFound,
    AmbiguousProbe,
    ProbeChanged,
    Busy,
    AccessDenied,
    UnsupportedInterface,
    InvalidCaps,
    VrefOutOfRange,
    WrongCore,
    WaitTimeout,
    SwdFault,
    BadParity,
    UnsupportedAccess,
    StubUnexpectedStop,
    TargetDirty,
    OutcomeUnknown,
    Cancelled,
    ProbeLost,
    ProtocolError,
}

impl TargetErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingTransport => "MissingTransport",
            Self::ConflictingOptions => "ConflictingOptions",
            Self::FeatureDisabled => "FeatureDisabled",
            Self::ProbeNotFound => "ProbeNotFound",
            Self::AmbiguousProbe => "AmbiguousProbe",
            Self::ProbeChanged => "ProbeChanged",
            Self::Busy => "Busy",
            Self::AccessDenied => "AccessDenied",
            Self::UnsupportedInterface => "UnsupportedInterface",
            Self::InvalidCaps => "InvalidCaps",
            Self::VrefOutOfRange => "VrefOutOfRange",
            Self::WrongCore => "WrongCore",
            Self::WaitTimeout => "WaitTimeout",
            Self::SwdFault => "SwdFault",
            Self::BadParity => "BadParity",
            Self::UnsupportedAccess => "UnsupportedAccess",
            Self::StubUnexpectedStop => "StubUnexpectedStop",
            Self::TargetDirty => "TargetDirty",
            Self::OutcomeUnknown => "OutcomeUnknown",
            Self::Cancelled => "Cancelled",
            Self::ProbeLost => "ProbeLost",
            Self::ProtocolError => "ProtocolError",
        }
    }
}

impl fmt::Display for TargetErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 带稳定机器错误码的目标层错误。
#[derive(Debug, Clone)]
pub struct TargetError {
    pub code: TargetErrorCode,
    pub message: String,
}

impl TargetError {
    pub fn new(code: TargetErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for TargetError {}

/// USB J-Link 设备选择器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JlinkSelector {
    /// 自动探测：仅在枚举到唯一合法候选时连接，多台报错不盲选。
    Auto,
    /// 按本次快照排序后的 0-based 序号选择。
    Index(usize),
    /// 按完整原始序列号字符串精确匹配（保留前导零）。
    Serial(String),
    /// 按 Linux USB 物理端口路径精确匹配（如 `1-2.4`）。
    PortPath(String),
}

impl fmt::Display for JlinkSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Index(i) => write!(f, "index={i}"),
            Self::Serial(sn) => write!(f, "serial={sn}"),
            Self::PortPath(p) => write!(f, "port={p}"),
        }
    }
}

/// 目标连接规格（解耦于 Clap 和 DAP）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetSpec {
    GdbServer {
        addr: String,
    },
    JlinkUsb {
        selector: JlinkSelector,
        speed_khz: u16,
        /// 可选显式指定的 AHB-AP 编号（`None` 表示有界自动扫描 AP 0..=7 查找唯一 Cortex-M3）。
        ap_sel: Option<u8>,
        /// 可选一致性断言：不参与选择，仅在选中后核验 SN。
        expect_serial: Option<String>,
        /// 可选快照一致性断言：不参与选择，仅核验本次快照 ID。
        expect_snapshot: Option<String>,
    },
}

impl TargetSpec {
    pub fn is_usb(&self) -> bool {
        matches!(self, Self::JlinkUsb { .. })
    }

    /// 校验 SWD 频率范围（100..=50000 kHz）。
    pub fn validate_swd_speed_khz(speed_khz: u32) -> Result<u16, TargetError> {
        if !(MIN_SWD_SPEED_KHZ as u32..=MAX_SWD_SPEED_KHZ as u32).contains(&speed_khz) {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                format!(
                    "SWD 频率 {speed_khz} kHz 超出允许范围 [{MIN_SWD_SPEED_KHZ}..={MAX_SWD_SPEED_KHZ}] kHz"
                ),
            ));
        }
        Ok(speed_khz as u16)
    }

    /// 从 DAP `attach` 参数解析可选的 J-Link USB 连接规格（不触碰硬件）。
    ///
    /// - 返回 `Ok(None)` 表示用户未指定任何 USB 字段，继续走既有 TCP `target` 路径；
    /// - 返回 `Ok(Some(TargetSpec::JlinkUsb { .. }))` 表示已验证的 USB 规格；
    /// - 字段类型错误、TCP+USB 混用、重复选择器或仅传速度/AP 时返回明确错误。
    pub fn parse_dap_usb(a: &Value) -> Result<Option<Self>, TargetError> {
        let parse_opt_bool = |k: &str| -> Result<Option<bool>, TargetError> {
            match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Bool(b)) => Ok(Some(*b)),
                Some(_) => Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    format!("{k} 必须为布尔值"),
                )),
            }
        };
        let parse_opt_usize = |k: &str| -> Result<Option<usize>, TargetError> {
            match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .map(Some)
                    .ok_or_else(|| {
                        TargetError::new(
                            TargetErrorCode::ConflictingOptions,
                            format!("{k} 必须为非负整数"),
                        )
                    }),
                Some(_) => Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    format!("{k} 必须为非负整数"),
                )),
            }
        };
        let parse_opt_str = |k: &str| -> Result<Option<String>, TargetError> {
            match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => {
                    if s.trim().is_empty() {
                        return Err(TargetError::new(
                            TargetErrorCode::ConflictingOptions,
                            format!("{k} 不能为空字符串"),
                        ));
                    }
                    Ok(Some(s.clone()))
                }
                Some(_) => Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    format!("{k} 必须为字符串"),
                )),
            }
        };

        let jlink = parse_opt_bool("jlink")?;
        let index = parse_opt_usize("jlinkIndex")?;
        let serial = parse_opt_str("jlinkSerial")?;
        let port = parse_opt_str("jlinkPort")?;
        let has_speed = a.get("swdSpeedKhz").is_some_and(|v| !v.is_null());
        let has_ap = a.get("swdAp").is_some_and(|v| !v.is_null());

        let specific_count =
            u8::from(index.is_some()) + u8::from(serial.is_some()) + u8::from(port.is_some());
        if jlink == Some(false) && (specific_count > 0 || has_speed || has_ap) {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                "jlink=false 不能与 jlinkIndex / jlinkSerial / jlinkPort / swdSpeedKhz / swdAp 同时使用",
            ));
        }

        let is_usb = jlink == Some(true) || specific_count > 0;
        if !is_usb {
            if has_speed || has_ap {
                return Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    "swdSpeedKhz / swdAp 必须搭配 jlink / jlinkIndex / jlinkSerial / jlinkPort 使用",
                ));
            }
            return Ok(None);
        }

        if specific_count > 1 {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                "jlinkIndex / jlinkSerial / jlinkPort 互斥，最多只能指定其中一个",
            ));
        }
        if a.get("target").is_some_and(|v| !v.is_null())
            || a.get("registerProfile").is_some_and(|v| !v.is_null())
        {
            return Err(TargetError::new(
                TargetErrorCode::ConflictingOptions,
                "USB 模式不能与 target 或 registerProfile 同时配置，请移除这两个字段",
            ));
        }

        let selector = if let Some(i) = index {
            JlinkSelector::Index(i)
        } else if let Some(sn) = serial {
            JlinkSelector::Serial(sn)
        } else if let Some(p) = port {
            JlinkSelector::PortPath(p.trim().to_string())
        } else {
            JlinkSelector::Auto
        };

        let speed_khz = match a.get("swdSpeedKhz") {
            None | Some(Value::Null) => DEFAULT_SWD_SPEED_KHZ,
            Some(Value::Number(n)) => {
                let raw = n.as_u64().and_then(|v| u32::try_from(v).ok()).ok_or_else(|| {
                    TargetError::new(
                        TargetErrorCode::ConflictingOptions,
                        "swdSpeedKhz 必须为正整数",
                    )
                })?;
                Self::validate_swd_speed_khz(raw)?
            }
            Some(_) => {
                return Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    "swdSpeedKhz 必须为整数",
                ));
            }
        };

        let ap_sel = match a.get("swdAp") {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) => {
                let ap = n.as_u64().and_then(|v| u8::try_from(v).ok()).ok_or_else(|| {
                    TargetError::new(
                        TargetErrorCode::ConflictingOptions,
                        "swdAp 必须为 0..=255 的整数",
                    )
                })?;
                Some(ap)
            }
            Some(_) => {
                return Err(TargetError::new(
                    TargetErrorCode::ConflictingOptions,
                    "swdAp 必须为整数",
                ));
            }
        };

        Ok(Some(Self::JlinkUsb {
            selector,
            speed_khz,
            ap_sel,
            expect_serial: None,
            expect_snapshot: None,
        }))
    }

    /// 用户配置侧的可读描述。
    pub fn describe(&self) -> String {
        match self {
            Self::GdbServer { addr } => format!("tcp:{addr}"),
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
}

/// 实际已建立连接的目标对端身份信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetPeer {
    Tcp {
        configured: String,
        connected: SocketAddr,
    },
    Usb {
        serial: Option<String>,
        product: String,
        vid: u16,
        pid: u16,
        bus: u8,
        address: u8,
        port_path: String,
        interface: u8,
        requested_speed_khz: u16,
        configured_speed_khz: u16,
        firmware_version: Option<String>,
        vtref_mv: Option<u16>,
    },
}

impl TargetPeer {
    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        match self {
            Self::Tcp { connected, .. } => Some(*connected),
            Self::Usb { .. } => None,
        }
    }

    pub fn is_usb(&self) -> bool {
        matches!(self, Self::Usb { .. })
    }
}

impl fmt::Display for TargetPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tcp { connected, .. } => write!(f, "{connected}"),
            Self::Usb {
                serial,
                pid,
                port_path,
                interface,
                configured_speed_khz,
                vtref_mv,
                ..
            } => {
                let sn = serial.as_deref().unwrap_or("<none>");
                write!(
                    f,
                    "usb:{port_path}(sn={sn},pid={pid:#06x},if={interface},swd={configured_speed_khz}kHz"
                )?;
                if let Some(mv) = vtref_mv {
                    write!(f, ",vtref={mv}mV")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// 链路健康状态（区分正常、需重同步、结果未知与已断线）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkHealth {
    Healthy,
    NeedsResync,
    OutcomeUnknown,
    Lost,
}

/// 总线访问类别：区分普通 RAM 与有副作用的外设窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessClass {
    Ram,
    Code,
    CoreDebug,
    SsiDr,
    UartShadow,
    SfcWindow,
    Mmio,
}

impl AccessClass {
    /// 是否允许按普通无副作用内存做 1 KiB 批处理或比对恢复。
    pub const fn is_side_effect_free_ram(self) -> bool {
        matches!(self, Self::Ram)
    }
}

/// 枚举阶段对单个设备节点的访问状态判断（不触发 claim）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JlinkAccessStatus {
    /// 节点可读可写且接口描述符唯一可确认（尚未尝试 claim，不承诺空闲）。
    Unclaimed,
    /// 当前进程缺少读写 `/dev/bus/usb/BBB/DDD` 的权限。
    AccessDenied,
    /// 检测到多个符合条件的 Vendor Bulk 接口，拒绝猜测。
    AmbiguousInterface,
    /// 未找到有效的 Vendor Bulk 接口或设备节点缺失。
    Unavailable,
}

impl JlinkAccessStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unclaimed => "unclaimed",
            Self::AccessDenied => "access_denied",
            Self::AmbiguousInterface => "ambiguous_interface",
            Self::Unavailable => "unavailable",
        }
    }
}

/// 单台 J-Link USB 探针的枚举快照记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JlinkProbeInfo {
    pub index: usize,
    pub serial: Option<String>,
    pub product: String,
    pub vid: u16,
    pub pid: u16,
    pub bus: u8,
    pub address: u8,
    pub port_path: String,
    pub interface: u8,
    pub ep_in: u8,
    pub ep_out: u8,
    pub max_packet_in: u16,
    pub max_packet_out: u16,
    pub access: JlinkAccessStatus,
    pub access_reason: Option<String>,
}

impl JlinkProbeInfo {
    /// 构造设备节点路径 `/dev/bus/usb/BBB/DDD`。
    pub fn dev_node_path(&self) -> String {
        format!("/dev/bus/usb/{:03}/{:03}", self.bus, self.address)
    }

    /// 判断序列号是否可作为跨会话唯一身份的候选（非空、非全零、非全 F 占位值）。
    pub fn has_meaningful_serial(&self) -> bool {
        let Some(sn) = self.serial.as_deref() else {
            return false;
        };
        if sn.is_empty() {
            return false;
        }
        if sn.bytes().all(|b| b == b'0') {
            return false;
        }
        // 部分 J-Link OB / 克隆探针未烧录 SN，表现为十进制 u32::MAX（如 004294967295）
        let trimmed = sn.trim_start_matches('0');
        if trimmed == "4294967295" {
            return false;
        }
        true
    }

    /// 序列化为稳定 JSON 结构（供 `--list-jlink --json` 与 Croft UI 消费）。
    pub fn to_json_value(&self) -> Value {
        let mut obj = json!({
            "index": self.index,
            "serial": self.serial,
            "product": self.product,
            "vid": format!("{:04x}", self.vid),
            "pid": format!("{:04x}", self.pid),
            "bus": self.bus,
            "address": self.address,
            "portPath": self.port_path,
            "interface": self.interface,
            "access": self.access.as_str(),
        });
        if let Some(reason) = &self.access_reason {
            obj["accessReason"] = json!(reason);
        }
        obj
    }

    /// 单行可读摘要（用于提示候选设备列表）。
    pub fn display_line(&self) -> String {
        let sn = self.serial.as_deref().unwrap_or("<无序列号>");
        let reason = self
            .access_reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        format!(
            "[{}] {} VID:PID={:04x}:{:04x} SN={} USB={} (bus {:03} dev {:03} if={}) status={}{}",
            self.index,
            self.product,
            self.vid,
            self.pid,
            sn,
            self.port_path,
            self.bus,
            self.address,
            self.interface,
            self.access.as_str(),
            reason
        )
    }
}

/// 一次完整的本机 J-Link USB 枚举快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JlinkSnapshot {
    pub snapshot_id: String,
    pub devices: Vec<JlinkProbeInfo>,
}

impl JlinkSnapshot {
    /// 根据已排序的设备列表生成确定性快照 ID。
    pub fn from_devices(mut devices: Vec<JlinkProbeInfo>) -> Self {
        for (i, d) in devices.iter_mut().enumerate() {
            d.index = i;
        }
        // 使用简单稳定的 FNV-1a 64-bit 摘要，确保相同枚举结果得到相同 snapshotId
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= b as u64;
                *h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for d in &devices {
            mix(&mut h, &d.vid.to_le_bytes());
            mix(&mut h, &d.pid.to_le_bytes());
            mix(&mut h, &[d.bus, d.address, d.interface]);
            mix(&mut h, d.port_path.as_bytes());
            mix(&mut h, b"|");
            if let Some(sn) = &d.serial {
                mix(&mut h, sn.as_bytes());
            }
            mix(&mut h, b"\n");
        }
        Self {
            snapshot_id: format!("snap-{h:016x}"),
            devices,
        }
    }

    pub fn to_json_value(&self) -> Value {
        json!({
            "snapshotId": self.snapshot_id,
            "devices": self.devices.iter().map(JlinkProbeInfo::to_json_value).collect::<Vec<_>>(),
        })
    }

    /// 检查给定探针的 SN 在本次快照中是否唯一且有意义。
    pub fn is_serial_unique_in_snapshot(&self, probe: &JlinkProbeInfo) -> bool {
        if !probe.has_meaningful_serial() {
            return false;
        }
        let Some(sn) = probe.serial.as_deref() else {
            return false;
        };
        self.devices
            .iter()
            .filter(|d| d.serial.as_deref() == Some(sn))
            .count()
            == 1
    }

    /// 按选择器与一致性断言从本次快照选出唯一设备，绝不在多台或歧义时静默盲选。
    pub fn select(
        &self,
        selector: &JlinkSelector,
        expect_serial: Option<&str>,
        expect_snapshot: Option<&str>,
    ) -> Result<&JlinkProbeInfo, TargetError> {
        if let Some(exp_snap) = expect_snapshot
            && exp_snap != self.snapshot_id
        {
            return Err(TargetError::new(
                TargetErrorCode::ProbeChanged,
                format!(
                    "J-Link 枚举快照已变化: 期望 {exp_snap}，实际 {}（请重新执行 --list-jlink 确认）",
                    self.snapshot_id
                ),
            ));
        }

        if self.devices.is_empty() {
            return Err(TargetError::new(
                TargetErrorCode::ProbeNotFound,
                "未发现任何 SEGGER J-Link USB 探针（VID=0x1366）",
            ));
        }

        let candidates_text = || {
            self.devices
                .iter()
                .map(JlinkProbeInfo::display_line)
                .collect::<Vec<_>>()
                .join("\n  ")
        };

        let chosen = match selector {
            JlinkSelector::Auto => {
                // 不静默滤掉无权限或异常设备，避免误选另一台
                if self.devices.len() > 1 {
                    return Err(TargetError::new(
                        TargetErrorCode::AmbiguousProbe,
                        format!(
                            "检测到 {} 台 J-Link 探针，自动探测拒绝盲选。请使用 --jlink-serial / --jlink-index / --jlink-port 显式指定：\n  {}",
                            self.devices.len(),
                            candidates_text()
                        ),
                    ));
                }
                &self.devices[0]
            }
            JlinkSelector::Index(idx) => self.devices.get(*idx).ok_or_else(|| {
                TargetError::new(
                    TargetErrorCode::ProbeNotFound,
                    format!(
                        "J-Link 索引 {idx} 越界（共 {} 台，有效范围 0..{}）：\n  {}",
                        self.devices.len(),
                        self.devices.len(),
                        candidates_text()
                    ),
                )
            })?,
            JlinkSelector::Serial(sn) => {
                if sn.is_empty() {
                    return Err(TargetError::new(
                        TargetErrorCode::ConflictingOptions,
                        "J-Link 序列号不能为空",
                    ));
                }
                let matches: Vec<&JlinkProbeInfo> = self
                    .devices
                    .iter()
                    .filter(|d| d.serial.as_deref() == Some(sn.as_str()))
                    .collect();
                match matches.len() {
                    0 => {
                        return Err(TargetError::new(
                            TargetErrorCode::ProbeNotFound,
                            format!(
                                "未找到序列号为 \"{sn}\" 的 J-Link 探针（注意精确匹配保留前导零）。当前列表：\n  {}",
                                candidates_text()
                            ),
                        ));
                    }
                    1 => matches[0],
                    n => {
                        return Err(TargetError::new(
                            TargetErrorCode::AmbiguousProbe,
                            format!(
                                "检测到 {n} 台 J-Link 探针共享相同序列号 \"{sn}\"，请改用 --jlink-port 或 --jlink-index 指定：\n  {}",
                                candidates_text()
                            ),
                        ));
                    }
                }
            }
            JlinkSelector::PortPath(port) => {
                let matches: Vec<&JlinkProbeInfo> = self
                    .devices
                    .iter()
                    .filter(|d| d.port_path == port.as_str())
                    .collect();
                match matches.len() {
                    0 => {
                        return Err(TargetError::new(
                            TargetErrorCode::ProbeNotFound,
                            format!(
                                "未找到物理端口路径为 \"{port}\" 的 J-Link 探针。当前列表：\n  {}",
                                candidates_text()
                            ),
                        ));
                    }
                    1 => matches[0],
                    n => {
                        return Err(TargetError::new(
                            TargetErrorCode::AmbiguousProbe,
                            format!(
                                "物理端口路径 \"{port}\" 下存在 {n} 个候选接口，拒绝盲选：\n  {}",
                                candidates_text()
                            ),
                        ));
                    }
                }
            }
        };

        if let Some(exp_sn) = expect_serial {
            let actual = chosen.serial.as_deref().unwrap_or("");
            if actual != exp_sn {
                return Err(TargetError::new(
                    TargetErrorCode::ProbeChanged,
                    format!(
                        "探针序列号一致性核验失败: 期望 \"{exp_sn}\"，实际 \"{}\"",
                        if actual.is_empty() {
                            "<无序列号>"
                        } else {
                            actual
                        }
                    ),
                ));
            }
        }

        match chosen.access {
            JlinkAccessStatus::Unclaimed => Ok(chosen),
            JlinkAccessStatus::AccessDenied => Err(TargetError::new(
                TargetErrorCode::AccessDenied,
                format!(
                    "无权访问 J-Link 设备节点 {}（{}）。请配置 udev 规则将当前用户加入授权调试组（例如 GROUP=\"croft-debug\", MODE=\"0660\"）",
                    chosen.dev_node_path(),
                    chosen.access_reason.as_deref().unwrap_or("permission denied")
                ),
            )),
            JlinkAccessStatus::AmbiguousInterface => Err(TargetError::new(
                TargetErrorCode::UnsupportedInterface,
                format!(
                    "J-Link {} 存在多个匹配的 Vendor Bulk 接口，拒绝擅自选择",
                    chosen.port_path
                ),
            )),
            JlinkAccessStatus::Unavailable => Err(TargetError::new(
                TargetErrorCode::UnsupportedInterface,
                format!(
                    "J-Link {} 不可用: {}",
                    chosen.port_path,
                    chosen.access_reason.as_deref().unwrap_or("接口或设备节点缺失")
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_probe(
        port: &str,
        sn: Option<&str>,
        access: JlinkAccessStatus,
    ) -> JlinkProbeInfo {
        JlinkProbeInfo {
            index: 0,
            serial: sn.map(str::to_string),
            product: "J-Link".into(),
            vid: 0x1366,
            pid: 0x0105,
            bus: 1,
            address: 4,
            port_path: port.into(),
            interface: 2,
            ep_in: 0x84,
            ep_out: 0x05,
            max_packet_in: 64,
            max_packet_out: 64,
            access,
            access_reason: None,
        }
    }

    #[test]
    fn snapshot_select_covers_single_multi_serial_and_assertions() {
        // 0 台 -> ProbeNotFound
        let empty = JlinkSnapshot::from_devices(vec![]);
        assert_eq!(
            empty.select(&JlinkSelector::Auto, None, None).unwrap_err().code,
            TargetErrorCode::ProbeNotFound
        );

        // 2 台（即使其中一台无权限，Auto 也必须拒绝盲选）
        let two = JlinkSnapshot::from_devices(vec![
            mk_probe("1-1", Some("000059601234"), JlinkAccessStatus::Unclaimed),
            mk_probe("1-2", Some("000059601235"), JlinkAccessStatus::AccessDenied),
        ]);
        assert_eq!(
            two.select(&JlinkSelector::Auto, None, None).unwrap_err().code,
            TargetErrorCode::AmbiguousProbe
        );
        // index 0 可选，index 1 因无权限报 AccessDenied
        assert_eq!(
            two.select(&JlinkSelector::Index(0), Some("000059601234"), Some(&two.snapshot_id))
                .unwrap()
                .port_path,
            "1-1"
        );
        assert_eq!(
            two.select(&JlinkSelector::Index(1), None, None).unwrap_err().code,
            TargetErrorCode::AccessDenied
        );
        // 去掉前导零无法匹配
        assert_eq!(
            two.select(&JlinkSelector::Serial("59601234".into()), None, None)
                .unwrap_err()
                .code,
            TargetErrorCode::ProbeNotFound
        );
        // 快照不匹配报 ProbeChanged
        assert_eq!(
            two.select(&JlinkSelector::Index(0), None, Some("snap-stale"))
                .unwrap_err()
                .code,
            TargetErrorCode::ProbeChanged
        );

        // 重复 SN 报 AmbiguousProbe
        let dup_sn = JlinkSnapshot::from_devices(vec![
            mk_probe("1-1", Some("004294967295"), JlinkAccessStatus::Unclaimed),
            mk_probe("1-2", Some("004294967295"), JlinkAccessStatus::Unclaimed),
        ]);
        assert_eq!(
            dup_sn.select(&JlinkSelector::Serial("004294967295".into()), None, None)
                .unwrap_err()
                .code,
            TargetErrorCode::AmbiguousProbe
        );
        assert!(!dup_sn.devices[0].has_meaningful_serial());
        assert!(!mk_probe("1-1", Some("00000000"), JlinkAccessStatus::Unclaimed).has_meaningful_serial());
        assert!(two.devices[0].has_meaningful_serial());
    }

    #[test]
    fn dap_usb_parse_matrix() {
        // 无 USB 字段返回 None（走既有 TCP）
        assert_eq!(
            TargetSpec::parse_dap_usb(&json!({"target": "127.0.0.1:2331"})).unwrap(),
            None
        );

        // 合法 USB 组合
        assert_eq!(
            TargetSpec::parse_dap_usb(&json!({"jlink": true})).unwrap(),
            Some(TargetSpec::JlinkUsb {
                selector: JlinkSelector::Auto,
                speed_khz: DEFAULT_SWD_SPEED_KHZ,
                ap_sel: None,
                expect_serial: None,
                expect_snapshot: None,
            })
        );
        assert_eq!(
            TargetSpec::parse_dap_usb(&json!({
                "jlinkIndex": 1,
                "swdSpeedKhz": 4000,
                "swdAp": 0
            }))
            .unwrap(),
            Some(TargetSpec::JlinkUsb {
                selector: JlinkSelector::Index(1),
                speed_khz: 4000,
                ap_sel: Some(0),
                expect_serial: None,
                expect_snapshot: None,
            })
        );
        assert_eq!(
            TargetSpec::parse_dap_usb(&json!({"jlinkSerial": "000123456"})).unwrap(),
            Some(TargetSpec::JlinkUsb {
                selector: JlinkSelector::Serial("000123456".into()),
                speed_khz: DEFAULT_SWD_SPEED_KHZ,
                ap_sel: None,
                expect_serial: None,
                expect_snapshot: None,
            })
        );

        // 冲突/非法配置必须全部拒绝
        for bad in [
            json!({"jlink": true, "target": "127.0.0.1:2331"}),
            json!({"jlink": true, "registerProfile": "m3-lab-v1"}),
            json!({"jlink": false, "jlinkIndex": 0}),
            json!({"jlinkIndex": 0, "jlinkSerial": "0001"}),
            json!({"swdSpeedKhz": 2000}),
            json!({"swdAp": 0}),
            json!({"jlink": true, "swdSpeedKhz": 50}),
            json!({"jlink": "yes"}),
            json!({"jlinkSerial": 12345}),
            json!({"jlinkSerial": "   "}),
        ] {
            assert!(
                TargetSpec::parse_dap_usb(&bad).is_err(),
                "expected error for {bad}"
            );
        }
    }
}
