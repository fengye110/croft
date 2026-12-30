//! SEGGER J-Link USB 设备枚举、PID 校验、配置描述符解析与身份复核。
//!
//! 枚举阶段只读取 Linux `/sys/bus/usb/devices` 描述符与检查设备节点权限，
//! 绝不 `claim` 接口、不设置速度、不触碰目标芯片。

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
use crate::target::{JlinkAccessStatus, JlinkProbeInfo};
use crate::target::{JlinkSnapshot, TargetError, TargetErrorCode};

/// SEGGER 官方 USB Vendor ID。
pub const SEGGER_VID: u16 = 0x1366;

/// 判断给定的 SEGGER PID 是否为支持的 J-Link 调试探针（参照 probe-rs 0.32.0 规则）。
///
/// - 旧 PID 白名单：`0101 / 0102 / 0103 / 0104 / 0105 / 0107 / 0108`（排除 `0106` 等非调试 PID）。
/// - 新 PID 掩码：`(pid & 0x1000) != 0 && (pid & 0x0030) != 0`（明确排除 `0x1008` CMSIS-DAP，
///   接受 `0x1059` 等具备 J-Link Bulk 接口的复合型号）。
pub const fn is_supported_jlink_pid(pid: u16) -> bool {
    match pid {
        0x0101 | 0x0102 | 0x0103 | 0x0104 | 0x0105 | 0x0107 | 0x0108 => true,
        _ => (pid & 0x1000) != 0 && (pid & 0x0030) != 0,
    }
}

/// 从二进制 USB 配置描述符中解析出的 J-Link Vendor Bulk 接口信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedJlinkInterface {
    pub interface: u8,
    pub ep_in: u8,
    pub ep_out: u8,
    pub max_packet_in: u16,
    pub max_packet_out: u16,
}

/// 描述符解析结果分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DescriptorMatch {
    /// 恰好找到唯一合法的 Vendor-Specific (0xff/0xff/0xff) 双 Bulk 端点接口。
    Unique(ParsedJlinkInterface),
    /// 找到多个候选接口，拒绝擅自挑选。
    Ambiguous(Vec<u8>),
    /// 未找到合法接口或描述符损坏。
    None(String),
}

/// 解析原始 USB `descriptors` 字节流（Device + Configuration 描述符序列），
/// 在指定的当前激活配置 `active_cfg` 下查找唯一的 J-Link Vendor Bulk 接口。
///
/// 严格执行长度与边界检查，拒绝零长度描述符、越界或非法端点。
pub fn parse_jlink_descriptors(raw: &[u8], active_cfg: u8) -> DescriptorMatch {
    const DESC_CONFIG: u8 = 2;
    const DESC_INTERFACE: u8 = 4;
    const DESC_ENDPOINT: u8 = 5;

    let mut pos = 0usize;
    let mut found_active_cfg = false;
    let mut candidates: Vec<ParsedJlinkInterface> = Vec::new();

    while pos < raw.len() {
        if pos + 2 > raw.len() {
            return DescriptorMatch::None("USB 描述符尾部截断".into());
        }
        let b_len = raw[pos] as usize;
        let b_type = raw[pos + 1];
        if b_len < 2 || pos + b_len > raw.len() {
            return DescriptorMatch::None(format!(
                "USB 描述符长度非法: offset={pos}, bLength={b_len}, total={}",
                raw.len()
            ));
        }

        if b_type == DESC_CONFIG {
            if b_len < 9 {
                return DescriptorMatch::None("Configuration 描述符长度不足 9 字节".into());
            }
            let total_len = u16::from_le_bytes([raw[pos + 2], raw[pos + 3]]) as usize;
            let cfg_val = raw[pos + 5];
            if total_len < b_len || pos + total_len > raw.len() {
                return DescriptorMatch::None(format!(
                    "Configuration wTotalLength 非法: offset={pos}, wTotalLength={total_len}, total={}",
                    raw.len()
                ));
            }
            if cfg_val == active_cfg {
                found_active_cfg = true;
                let cfg_end = pos + total_len;
                let mut cur = pos + b_len;

                // 当前正在扫描的接口状态
                let mut cur_if: Option<(u8, u8, u8, u8, u8)> = None; // (if_num, alt, class, sub, proto)
                let mut ep_in: Option<(u8, u16)> = None;
                let mut ep_out: Option<(u8, u16)> = None;
                let mut extra_ep_invalid = false;

                let flush_iface = |cur_if: Option<(u8, u8, u8, u8, u8)>,
                                   ep_in: Option<(u8, u16)>,
                                   ep_out: Option<(u8, u16)>,
                                   extra_ep_invalid: bool,
                                   candidates: &mut Vec<ParsedJlinkInterface>| {
                    if let Some((if_num, alt, class, sub, proto)) = cur_if
                        && alt == 0
                        && class == 0xFF
                        && sub == 0xFF
                        && proto == 0xFF
                        && !extra_ep_invalid
                        && let (Some((in_addr, in_mps)), Some((out_addr, out_mps))) =
                            (ep_in, ep_out)
                    {
                        candidates.push(ParsedJlinkInterface {
                            interface: if_num,
                            ep_in: in_addr,
                            ep_out: out_addr,
                            max_packet_in: in_mps,
                            max_packet_out: out_mps,
                        });
                    }
                };

                while cur < cfg_end {
                    if cur + 2 > cfg_end {
                        return DescriptorMatch::None("配置内部描述符截断".into());
                    }
                    let sub_len = raw[cur] as usize;
                    let sub_type = raw[cur + 1];
                    if sub_len < 2 || cur + sub_len > cfg_end {
                        return DescriptorMatch::None(format!(
                            "配置内部描述符长度非法: offset={cur}, bLength={sub_len}"
                        ));
                    }

                    match sub_type {
                        DESC_INTERFACE => {
                            flush_iface(cur_if, ep_in, ep_out, extra_ep_invalid, &mut candidates);
                            ep_in = None;
                            ep_out = None;
                            extra_ep_invalid = false;
                            if sub_len < 9 {
                                return DescriptorMatch::None(
                                    "Interface 描述符长度不足 9 字节".into(),
                                );
                            }
                            cur_if = Some((
                                raw[cur + 2],
                                raw[cur + 3],
                                raw[cur + 5],
                                raw[cur + 6],
                                raw[cur + 7],
                            ));
                        }
                        DESC_ENDPOINT => {
                            if sub_len < 7 {
                                return DescriptorMatch::None(
                                    "Endpoint 描述符长度不足 7 字节".into(),
                                );
                            }
                            if let Some((_, 0, 0xFF, 0xFF, 0xFF)) = cur_if {
                                let addr = raw[cur + 2];
                                let attr = raw[cur + 3];
                                let mps = u16::from_le_bytes([raw[cur + 4], raw[cur + 5]]) & 0x07FF;
                                // 仅接受 Bulk (bmAttributes & 0x03 == 0x02) 且 MPS > 0
                                if (attr & 0x03) == 0x02 && mps > 0 {
                                    if (addr & 0x80) != 0 {
                                        if ep_in.is_some() {
                                            extra_ep_invalid = true;
                                        } else {
                                            ep_in = Some((addr, mps));
                                        }
                                    } else if ep_out.is_some() {
                                        extra_ep_invalid = true;
                                    } else {
                                        ep_out = Some((addr, mps));
                                    }
                                } else {
                                    extra_ep_invalid = true;
                                }
                            }
                        }
                        _ => {}
                    }
                    cur += sub_len;
                }

                flush_iface(cur_if, ep_in, ep_out, extra_ep_invalid, &mut candidates);
            }
            pos += total_len;
        } else {
            pos += b_len;
        }
    }

    if !found_active_cfg {
        return DescriptorMatch::None(format!("未找到激活配置 bConfigurationValue={active_cfg}"));
    }

    match candidates.len() {
        0 => DescriptorMatch::None("当前激活配置中未发现 Vendor(0xff/0xff/0xff) 双 Bulk 端点接口".into()),
        1 => DescriptorMatch::Unique(candidates[0]),
        _ => DescriptorMatch::Ambiguous(candidates.iter().map(|c| c.interface).collect()),
    }
}

/// 将 Linux USB 物理端口链（如 `1-2.4.1`）拆为数值分段用于确定性排序。
pub fn parse_port_sort_key(port_path: &str) -> Option<(u8, Vec<u32>)> {
    let (bus_str, chain_str) = port_path.split_once('-')?;
    let bus = bus_str.parse::<u8>().ok()?;
    let mut segs = Vec::new();
    for part in chain_str.split('.') {
        segs.push(part.parse::<u32>().ok()?);
    }
    if segs.is_empty() {
        return None;
    }
    Some((bus, segs))
}

/// 枚举本机所有 SEGGER J-Link USB 探针并生成确定性快照。
///
/// 不执行 `claim`、不停止目标、不修改任何设备状态。
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
pub fn enumerate_jlink_probes() -> Result<JlinkSnapshot, TargetError> {
    use std::{fs, path::Path};

    let sys_root = Path::new("/sys/bus/usb/devices");
    let entries = fs::read_dir(sys_root).map_err(|e| {
        TargetError::new(
            TargetErrorCode::AccessDenied,
            format!("无法读取 {}: {e}", sys_root.display()),
        )
    })?;

    let mut probes = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else { continue };
        // 跳过接口节点（如 1-1:1.0）与根集线器（usb1）
        if name_str.contains(':') || name_str.starts_with("usb") {
            continue;
        }
        let dev_path = entry.path();
        if let Some(probe) = inspect_sysfs_usb_device(&dev_path, name_str) {
            probes.push(probe);
        }
    }

    // 确定性排序：总线号 -> 物理端口链数值分段 -> 接口号 -> 设备地址
    probes.sort_by(|a, b| {
        let ka = parse_port_sort_key(&a.port_path);
        let kb = parse_port_sort_key(&b.port_path);
        (a.bus, ka, a.interface, a.address, &a.port_path).cmp(&(
            b.bus,
            kb,
            b.interface,
            b.address,
            &b.port_path,
        ))
    });

    Ok(JlinkSnapshot::from_devices(probes))
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
fn inspect_sysfs_usb_device(dev_path: &std::path::Path, port_name: &str) -> Option<JlinkProbeInfo> {
    use std::{ffi::CString, fs};

    // 验证符号链接最终落于 /sys/devices/ 树内
    let canonical = fs::canonicalize(dev_path).ok()?;
    if !canonical.starts_with("/sys/devices/") {
        return None;
    }

    let vid_str = fs::read_to_string(dev_path.join("idVendor")).ok()?;
    let pid_str = fs::read_to_string(dev_path.join("idProduct")).ok()?;
    let vid = u16::from_str_radix(vid_str.trim(), 16).ok()?;
    if vid != SEGGER_VID {
        return None;
    }
    let pid = u16::from_str_radix(pid_str.trim(), 16).ok()?;
    if !is_supported_jlink_pid(pid) {
        return None;
    }

    let bus = fs::read_to_string(dev_path.join("busnum"))
        .ok()?
        .trim()
        .parse::<u8>()
        .ok()?;
    let address = fs::read_to_string(dev_path.join("devnum"))
        .ok()?
        .trim()
        .parse::<u8>()
        .ok()?;
    let active_cfg = fs::read_to_string(dev_path.join("bConfigurationValue"))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or(1);

    let serial = fs::read_to_string(dev_path.join("serial"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let product = fs::read_to_string(dev_path.join("product"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "J-Link".to_string());

    let desc_bytes = fs::read(dev_path.join("descriptors")).ok();
    let (interface, ep_in, ep_out, max_packet_in, max_packet_out, mut access, mut access_reason) =
        match desc_bytes {
            Some(ref raw) => match parse_jlink_descriptors(raw, active_cfg) {
                DescriptorMatch::Unique(info) => (
                    info.interface,
                    info.ep_in,
                    info.ep_out,
                    info.max_packet_in,
                    info.max_packet_out,
                    JlinkAccessStatus::Unclaimed,
                    None,
                ),
                DescriptorMatch::Ambiguous(ifs) => (
                    ifs[0],
                    0,
                    0,
                    0,
                    0,
                    JlinkAccessStatus::AmbiguousInterface,
                    Some(format!("发现多个候选 Vendor Bulk 接口: {ifs:?}")),
                ),
                DescriptorMatch::None(reason) => (
                    0,
                    0,
                    0,
                    0,
                    0,
                    JlinkAccessStatus::Unavailable,
                    Some(reason),
                ),
            },
            None => (
                0,
                0,
                0,
                0,
                0,
                JlinkAccessStatus::Unavailable,
                Some("无法读取 sysfs descriptors 文件".into()),
            ),
        };

    // 检查 /dev/bus/usb/BBB/DDD 的存在性与读写权限（绝不 claim）
    if access == JlinkAccessStatus::Unclaimed {
        let dev_node = format!("/dev/bus/usb/{bus:03}/{address:03}");
        if let Ok(c_path) = CString::new(dev_node.as_str()) {
            let exists = unsafe { libc::access(c_path.as_ptr(), libc::F_OK) } == 0;
            if !exists {
                access = JlinkAccessStatus::Unavailable;
                access_reason = Some(format!("设备节点 {dev_node} 不存在"));
            } else {
                let rw_ok = unsafe { libc::access(c_path.as_ptr(), libc::R_OK | libc::W_OK) } == 0;
                if !rw_ok {
                    let err = std::io::Error::last_os_error();
                    access = JlinkAccessStatus::AccessDenied;
                    access_reason = Some(format!("{dev_node}: {err}"));
                }
            }
        }
    }

    Some(JlinkProbeInfo {
        index: 0,
        serial,
        product,
        vid,
        pid,
        bus,
        address,
        port_path: port_name.to_string(),
        interface,
        ep_in,
        ep_out,
        max_packet_in,
        max_packet_out,
        access,
        access_reason,
    })
}

/// 打开设备节点前后复核 sysfs 身份，防止热插拔导致设备节点复用连错探针。
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
pub fn verify_sysfs_identity(expected: &JlinkProbeInfo) -> Result<(), TargetError> {
    let dev_path = std::path::Path::new("/sys/bus/usb/devices").join(&expected.port_path);
    let Some(current) = inspect_sysfs_usb_device(&dev_path, &expected.port_path) else {
        return Err(TargetError::new(
            TargetErrorCode::ProbeChanged,
            format!(
                "J-Link 探针 {}（bus {:03} dev {:03}）已拔出或描述符不可用",
                expected.port_path, expected.bus, expected.address
            ),
        ));
    };

    if current.vid != expected.vid
        || current.pid != expected.pid
        || current.bus != expected.bus
        || current.address != expected.address
        || current.serial != expected.serial
        || current.interface != expected.interface
        || current.ep_in != expected.ep_in
        || current.ep_out != expected.ep_out
    {
        return Err(TargetError::new(
            TargetErrorCode::ProbeChanged,
            format!(
                "J-Link 探针 {} 身份已发生变化（期望 {:04x}:{:04x} bus={}/dev={} sn={:?} if={}，当前 {:04x}:{:04x} bus={}/dev={} sn={:?} if={}）",
                expected.port_path,
                expected.vid,
                expected.pid,
                expected.bus,
                expected.address,
                expected.serial,
                expected.interface,
                current.vid,
                current.pid,
                current.bus,
                current.address,
                current.serial,
                current.interface
            ),
        ));
    }

    Ok(())
}

/// 非 Linux 或未启用 `jlink-usb` 特性时的明确报错桩（绝不回退 TCP）。
#[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
pub fn enumerate_jlink_probes() -> Result<JlinkSnapshot, TargetError> {
    Err(TargetError::new(
        TargetErrorCode::FeatureDisabled,
        "当前构建未启用 Linux jlink-usb 特性（请使用 --features jlink-usb 在 Linux 上构建）",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_filter_matches_probe_rs_and_excludes_cmsis_dap() {
        for pid in [0x0101, 0x0102, 0x0103, 0x0104, 0x0105, 0x0107, 0x0108, 0x1059, 0x1010] {
            assert!(is_supported_jlink_pid(pid), "expected supported pid {pid:#06x}");
        }
        for pid in [0x0100, 0x0106, 0x0109, 0x1008, 0x1001, 0x2059] {
            assert!(!is_supported_jlink_pid(pid), "expected rejected pid {pid:#06x}");
        }
    }

    fn make_cfg_desc(active_cfg: u8, body: &[u8]) -> Vec<u8> {
        let mut raw = vec![18, 1];
        raw.resize(18, 0);
        let total = (9 + body.len()) as u16;
        raw.extend_from_slice(&[
            9,
            2,
            (total & 0xFF) as u8,
            (total >> 8) as u8,
            1,
            active_cfg,
            0,
            0x80,
            50,
        ]);
        raw.extend_from_slice(body);
        raw
    }

    #[test]
    fn parse_composite_cdc_plus_vendor_bulk_and_swapped_endpoints() {
        // 模拟实机 PID 0x0105：Interface 0/1 为 CDC，Interface 2 为 Vendor 0xff/0xff/0xff，EP 0x84 IN / 0x05 OUT
        let mut body = Vec::new();
        // Interface 0 (CDC)
        body.extend_from_slice(&[9, 4, 0, 0, 1, 2, 2, 1, 0]);
        body.extend_from_slice(&[7, 5, 0x83, 0x03, 64, 0, 8]);
        // Interface 2 (Vendor Bulk, OUT 在前 IN 在后测试顺序无关)
        body.extend_from_slice(&[9, 4, 2, 0, 2, 0xFF, 0xFF, 0xFF, 0]);
        body.extend_from_slice(&[7, 5, 0x05, 0x02, 64, 0, 1]);
        body.extend_from_slice(&[7, 5, 0x84, 0x02, 64, 0, 1]);

        let raw = make_cfg_desc(1, &body);
        assert_eq!(
            parse_jlink_descriptors(&raw, 1),
            DescriptorMatch::Unique(ParsedJlinkInterface {
                interface: 2,
                ep_in: 0x84,
                ep_out: 0x05,
                max_packet_in: 64,
                max_packet_out: 64,
            })
        );
    }

    #[test]
    fn parse_descriptors_rejects_duplicate_in_or_ambiguous_interfaces() {
        // 双 IN 端点拒绝
        let mut dup_in = Vec::new();
        dup_in.extend_from_slice(&[9, 4, 0, 0, 2, 0xFF, 0xFF, 0xFF, 0]);
        dup_in.extend_from_slice(&[7, 5, 0x81, 0x02, 64, 0, 1]);
        dup_in.extend_from_slice(&[7, 5, 0x82, 0x02, 64, 0, 1]);
        assert!(matches!(
            parse_jlink_descriptors(&make_cfg_desc(1, &dup_in), 1),
            DescriptorMatch::None(_)
        ));

        // 两个候选 Vendor Bulk 接口报 Ambiguous
        let mut two_if = Vec::new();
        for ifn in [0u8, 1u8] {
            two_if.extend_from_slice(&[9, 4, ifn, 0, 2, 0xFF, 0xFF, 0xFF, 0]);
            two_if.extend_from_slice(&[7, 5, 0x81 + ifn, 0x02, 64, 0, 1]);
            two_if.extend_from_slice(&[7, 5, 0x01 + ifn, 0x02, 64, 0, 1]);
        }
        assert_eq!(
            parse_jlink_descriptors(&make_cfg_desc(1, &two_if), 1),
            DescriptorMatch::Ambiguous(vec![0, 1])
        );

        // 零长度描述符拒绝
        assert!(matches!(
            parse_jlink_descriptors(&[0, 1, 2], 1),
            DescriptorMatch::None(_)
        ));
    }

    #[test]
    fn port_sort_key_orders_numerically() {
        let k2 = parse_port_sort_key("1-2.2").unwrap();
        let k10 = parse_port_sort_key("1-2.10").unwrap();
        assert!(k2 < k10);
    }
}
