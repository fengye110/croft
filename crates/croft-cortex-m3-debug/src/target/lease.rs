//! 跨进程 J-Link 设备独占租约锁（基于 Linux `flock`）。
//!
//! 锁获取遵循严格全局顺序：先锁规范化物理端口路径，若探针拥有在当前快照中唯一且
//! 有意义的序列号，再追加锁定序列号文件，防止同一设备被 `--jlink-index` 与
//! `--jlink-serial` 并发绕过互斥。

use std::fs::File;

use super::spec::{JlinkProbeInfo, TargetError, TargetErrorCode};

/// 已持有的物理探针跨进程独占锁（Drop 时自动关闭文件描述符并由内核释放锁）。
pub struct ProbeLease {
    _port_lock: File,
    _serial_lock: Option<File>,
}

impl ProbeLease {
    /// 获取目标探针的跨进程非阻塞独占锁。
    #[cfg(all(feature = "jlink-usb", target_os = "linux"))]
    pub fn acquire(probe: &JlinkProbeInfo, lock_serial: bool) -> Result<Self, TargetError> {
        use std::{
            fs::{self, OpenOptions},
            io::{Read, Seek, SeekFrom, Write},
            os::unix::{
                fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
                io::AsRawFd,
            },
            path::{Path, PathBuf},
        };

        let uid = unsafe { libc::geteuid() };
        let lock_dir = choose_lock_dir(uid)?;

        let port_key = sanitize_key(&format!("port-{}-if{}", probe.port_path, probe.interface));
        let port_path = lock_dir.join(format!("{port_key}.lock"));
        let port_lock = acquire_flock(&port_path, &format!("USB 端口 {}", probe.port_path))?;

        let serial_lock = if lock_serial {
            if let Some(sn) = probe.serial.as_deref() {
                let sn_key = sanitize_key(&format!("sn-{sn}"));
                let sn_path = lock_dir.join(format!("{sn_key}.lock"));
                Some(acquire_flock(&sn_path, &format!("J-Link SN {sn}"))?)
            } else {
                None
            }
        } else {
            None
        };

        return Ok(Self {
            _port_lock: port_lock,
            _serial_lock: serial_lock,
        });

        fn choose_lock_dir(uid: u32) -> Result<PathBuf, TargetError> {
            let candidates = [
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(|d| PathBuf::from(d).join("croft-jlink")),
                Some(PathBuf::from(format!("/run/user/{uid}/croft-jlink"))),
                Some(PathBuf::from(format!("/tmp/croft-jlink-{uid}"))),
            ];
            for cand in candidates.into_iter().flatten() {
                if ensure_safe_dir(&cand, uid).is_ok() {
                    return Ok(cand);
                }
            }
            Err(TargetError::new(
                TargetErrorCode::AccessDenied,
                "无法创建或验证 J-Link 进程锁目录",
            ))
        }

        fn ensure_safe_dir(dir: &Path, expected_uid: u32) -> std::io::Result<()> {
            if let Ok(meta) = fs::symlink_metadata(dir) {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "lock dir is symlink or non-directory",
                    ));
                }
                if meta.uid() != expected_uid {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "lock dir owner mismatch",
                    ));
                }
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
                return Ok(());
            }
            // 父目录必须存在（例如 /run/user/0 可能不存在，此时回退 /tmp）
            if let Some(parent) = dir.parent()
                && !parent.exists()
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "parent missing",
                ));
            }
            fs::create_dir(dir)?;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            Ok(())
        }

        fn acquire_flock(path: &Path, desc: &str) -> Result<File, TargetError> {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(path)
                .map_err(|e| {
                    TargetError::new(
                        TargetErrorCode::AccessDenied,
                        format!("无法打开锁文件 {}: {e}", path.display()),
                    )
                })?;

            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    let mut owner = String::new();
                    let _ = file.seek(SeekFrom::Start(0));
                    let _ = file.read_to_string(&mut owner);
                    let owner = owner.trim();
                    let detail = if owner.is_empty() {
                        String::new()
                    } else {
                        format!("（当前持有者：{owner}）")
                    };
                    return Err(TargetError::new(
                        TargetErrorCode::Busy,
                        format!("{desc} 正被其他进程独占使用{detail}，请先关闭占用者"),
                    ));
                }
                return Err(TargetError::new(
                    TargetErrorCode::AccessDenied,
                    format!("锁定 {desc} 失败: {err}"),
                ));
            }

            let pid = std::process::id();
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            let _ = writeln!(file, "pid={pid}");
            let _ = file.flush();
            Ok(file)
        }
    }

    #[cfg(not(all(feature = "jlink-usb", target_os = "linux")))]
    pub fn acquire(_probe: &JlinkProbeInfo, _lock_serial: bool) -> Result<Self, TargetError> {
        Err(TargetError::new(
            TargetErrorCode::FeatureDisabled,
            "当前构建未启用 Linux jlink-usb 特性",
        ))
    }
}

#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
fn sanitize_key(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}
