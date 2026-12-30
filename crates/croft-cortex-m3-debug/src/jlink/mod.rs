//! SEGGER J-Link USB 直连协议层（枚举、Linux usbfs、命令与 SWD 位流）。

pub mod command;
pub mod enumerate;
pub mod stream;
#[cfg(all(feature = "jlink-usb", target_os = "linux"))]
pub mod usbfs;

pub use command::{JlinkCapabilities, JlinkDevice, JlinkProbeSession, JlinkSpeedInfo};
pub use enumerate::{enumerate_jlink_probes, is_supported_jlink_pid, parse_jlink_descriptors};
pub use stream::{SwdBitStream, decode_swd_io_response, encode_swd_io_request, max_swd_bits_for_out_budget};
