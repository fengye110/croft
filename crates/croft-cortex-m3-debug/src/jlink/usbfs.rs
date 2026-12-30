//! Linux `usbfs` (`/dev/bus/usb/BBB/DDD`) 隔离 ABI 封装。
//!
//! 本模块是 J-Link USB 后端中唯一包含 `unsafe` 的 USB 系统调用边界：
//! - 仅打开目标设备节点、核对字符设备主次设备号与 sysfs 身份、claim 精确接口；
//! - 禁止整机 `SETCONFIGURATION`、禁止主动断开其他驱动（如 CDC ACM）；
//! - 每次 Bulk 传输强制使用基于单调 `deadline` 的非零毫秒超时，杜绝 `timeout=0` 无限阻塞。

use std::{
    ffi::{CString, c_void},
    mem::size_of,
    os::unix::io::RawFd,
    time::Instant,
};

use super::enumerate::verify_sysfs_identity;
use crate::target::{JlinkProbeInfo, TargetError, TargetErrorCode};

// Linux UAPI <linux/usbdevice_fs.h> 结构体与 ioctl 编号
#[repr(C)]
struct UsbDevFsBulkTransfer {
    ep: u32,
    len: u32,
    timeout: u32, // 毫秒
    data: *mut c_void,
}

// 编译期 ABI 尺寸断言（x86_64/aarch64 Linux 为 24 字节，32 位为 16 字节）
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<UsbDevFsBulkTransfer>() == 24);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(size_of::<UsbDevFsBulkTransfer>() == 16);

#[cfg(target_env = "musl")]
type IoctlReq = libc::c_int;
#[cfg(not(target_env = "musl"))]
type IoctlReq = libc::c_ulong;

const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> IoctlReq {
    let val = (dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | (nr as u32);
    val as IoctlReq
}

const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

const USBDEVFS_BULK: IoctlReq = ioc(
    IOC_READ | IOC_WRITE,
    b'U',
    2,
    size_of::<UsbDevFsBulkTransfer>(),
);
const USBDEVFS_CLAIMINTERFACE: IoctlReq = ioc(IOC_READ, b'U', 15, size_of::<u32>());
const USBDEVFS_RELEASEINTERFACE: IoctlReq = ioc(IOC_READ, b'U', 16, size_of::<u32>());
const USBDEVFS_CLEAR_HALT: IoctlReq = ioc(IOC_READ, b'U', 21, size_of::<u32>());

/// Linux USB 字符设备主设备号（`USB_DEVICE_MAJOR = 189`）。
const USB_DEVICE_MAJOR: u64 = 189;

/// 已打开且已独占 `claim` 精确接口的 Linux `usbfs` 设备句柄。
pub struct UsbfsHandle {
    fd: RawFd,
    interface: u32,
    ep_in: u8,
    ep_out: u8,
    max_packet_in: u16,
    max_packet_out: u16,
    claimed: bool,
    closed: bool,
}

impl UsbfsHandle {
    /// 打开指定探针的设备节点，核验身份并独占 `claim` 精确接口。
    pub fn open(probe: &JlinkProbeInfo) -> Result<Self, TargetError> {
        verify_sysfs_identity(probe)?;

        let dev_node = probe.dev_node_path();
        let c_path = CString::new(dev_node.as_str()).map_err(|_| {
            TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("非法设备节点路径: {dev_node}"),
            )
        })?;

        let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            let code = match err.raw_os_error() {
                Some(libc::EACCES | libc::EPERM) => TargetErrorCode::AccessDenied,
                Some(libc::ENOENT | libc::ENODEV) => TargetErrorCode::ProbeChanged,
                Some(libc::EBUSY) => TargetErrorCode::Busy,
                _ => TargetErrorCode::ProtocolError,
            };
            return Err(TargetError::new(
                code,
                format!("打开 USB 设备节点 {dev_node} 失败: {err}"),
            ));
        }

        // 核验已打开 fd 确为预期的 USB 字符设备（major=189, minor=(bus-1)*128+(dev-1)）
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } != 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(TargetError::new(
                TargetErrorCode::ProbeChanged,
                format!("fstat({dev_node}) 失败: {err}"),
            ));
        }
        let is_char = (st.st_mode & libc::S_IFMT) == libc::S_IFCHR;
        let major = libc::major(st.st_rdev) as u64;
        let minor = libc::minor(st.st_rdev) as u64;
        let expected_minor = ((probe.bus as u64).saturating_sub(1)) * 128
            + ((probe.address as u64).saturating_sub(1));
        if !is_char || major != USB_DEVICE_MAJOR || minor != expected_minor {
            unsafe { libc::close(fd) };
            return Err(TargetError::new(
                TargetErrorCode::ProbeChanged,
                format!(
                    "{dev_node} 设备号核验失败: is_char={is_char} major={major} minor={minor}（期望 {USB_DEVICE_MAJOR}:{expected_minor}）"
                ),
            ));
        }

        // 打开后二次复核 sysfs 身份，防止 open 竞态期间热插拔换设备
        if let Err(e) = verify_sysfs_identity(probe) {
            unsafe { libc::close(fd) };
            return Err(e);
        }

        let mut iface = probe.interface as u32;
        let rc = unsafe { libc::ioctl(fd, USBDEVFS_CLAIMINTERFACE, &mut iface as *mut u32) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            let code = match err.raw_os_error() {
                Some(libc::EBUSY) => TargetErrorCode::Busy,
                Some(libc::EACCES | libc::EPERM) => TargetErrorCode::AccessDenied,
                Some(libc::ENODEV | libc::ENOENT) => TargetErrorCode::ProbeChanged,
                _ => TargetErrorCode::ProtocolError,
            };
            return Err(TargetError::new(
                code,
                format!(
                    "独占 J-Link 接口 {} ({dev_node}) 失败: {err}（若有 JLinkGDBServer/JLinkExe 或其他调试进程正在占用，请先关闭）",
                    probe.interface
                ),
            ));
        }

        Ok(Self {
            fd,
            interface: probe.interface as u32,
            ep_in: probe.ep_in,
            ep_out: probe.ep_out,
            max_packet_in: probe.max_packet_in,
            max_packet_out: probe.max_packet_out,
            claimed: true,
            closed: false,
        })
    }

    pub const fn max_packet_in(&self) -> u16 {
        self.max_packet_in
    }

    pub const fn max_packet_out(&self) -> u16 {
        self.max_packet_out
    }

    /// 执行一次 Bulk OUT 传输（返回实际写出字节数）。
    pub fn bulk_write(&mut self, data: &[u8], deadline: Instant) -> Result<usize, TargetError> {
        if self.closed {
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                "USB 设备句柄已关闭",
            ));
        }
        if data.is_empty() {
            return Ok(0);
        }
        self.bulk_xfer(self.ep_out, data.as_ptr() as *mut c_void, data.len(), deadline)
    }

    /// 执行一次 Bulk IN 传输（返回实际读入字节数）。
    pub fn bulk_read(&mut self, buf: &mut [u8], deadline: Instant) -> Result<usize, TargetError> {
        if self.closed {
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                "USB 设备句柄已关闭",
            ));
        }
        if buf.is_empty() {
            return Ok(0);
        }
        self.bulk_xfer(self.ep_in, buf.as_mut_ptr() as *mut c_void, buf.len(), deadline)
    }

    /// 尝试清除端点 halt 状态（仅恢复端点状态，不表示在途事务可重放）。
    pub fn clear_halt(&mut self, ep: u8) -> Result<(), TargetError> {
        if self.closed {
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                "USB 设备句柄已关闭",
            ));
        }
        let mut ep_u32 = ep as u32;
        let rc = unsafe { libc::ioctl(self.fd, USBDEVFS_CLEAR_HALT, &mut ep_u32 as *mut u32) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            return Err(TargetError::new(
                TargetErrorCode::ProbeLost,
                format!("清除 USB 端点 {ep:#04x} halt 失败: {err}"),
            ));
        }
        Ok(())
    }

    /// 显式释放 USB 接口并关闭 fd。
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        if self.claimed {
            let mut iface = self.interface;
            unsafe {
                libc::ioctl(self.fd, USBDEVFS_RELEASEINTERFACE, &mut iface as *mut u32);
            }
            self.claimed = false;
        }
        unsafe {
            libc::close(self.fd);
        }
        self.closed = true;
    }

    fn bulk_xfer(
        &mut self,
        ep: u8,
        data_ptr: *mut c_void,
        len: usize,
        deadline: Instant,
    ) -> Result<usize, TargetError> {
        let len_u32 = u32::try_from(len).map_err(|_| {
            TargetError::new(
                TargetErrorCode::ProtocolError,
                format!("USB Bulk 长度 {len} 超出 u32 上限"),
            )
        })?;

        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(TargetError::new(
                    TargetErrorCode::WaitTimeout,
                    format!("USB Bulk 传输（ep={ep:#04x}, len={len}）超过截止时间"),
                ));
            }
            // 非零剩余时间向上取整至少 1 ms，禁止传 0（部分内核将 0 视作无限阻塞）
            let rem = deadline.saturating_duration_since(now);
            let timeout_ms = ((rem.as_nanos().div_ceil(1_000_000)) as u64)
                .clamp(1, u32::MAX as u64) as u32;

            let mut xfer = UsbDevFsBulkTransfer {
                ep: ep as u32,
                len: len_u32,
                timeout: timeout_ms,
                data: data_ptr,
            };
            let rc = unsafe { libc::ioctl(self.fd, USBDEVFS_BULK, &mut xfer as *mut _) };
            if rc >= 0 {
                return Ok(rc as usize);
            }
            let err = std::io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::ETIMEDOUT) => {
                    return Err(TargetError::new(
                        TargetErrorCode::WaitTimeout,
                        format!("USB Bulk 传输超时（ep={ep:#04x}, len={len}）"),
                    ));
                }
                Some(libc::ENODEV | libc::ESHUTDOWN | libc::EPROTO | libc::EILSEQ) => {
                    return Err(TargetError::new(
                        TargetErrorCode::ProbeLost,
                        format!("J-Link USB 连接断开或热拔（ep={ep:#04x}）: {err}"),
                    ));
                }
                Some(libc::EPIPE) => {
                    let _ = self.clear_halt(ep);
                    return Err(TargetError::new(
                        TargetErrorCode::OutcomeUnknown,
                        format!("USB 端点 {ep:#04x} STALL/EPIPE（已尝试清 halt，当前事务状态未知）"),
                    ));
                }
                _ => {
                    return Err(TargetError::new(
                        TargetErrorCode::ProtocolError,
                        format!("USB Bulk 传输失败（ep={ep:#04x}, len={len}）: {err}"),
                    ));
                }
            }
        }
    }
}

impl Drop for UsbfsHandle {
    fn drop(&mut self) {
        self.close();
    }
}
