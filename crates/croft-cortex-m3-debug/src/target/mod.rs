//! 目标连接规格、设备身份快照与跨进程设备租约。

pub mod lease;
pub mod spec;

pub use lease::ProbeLease;
pub use spec::{
    AccessClass, DEFAULT_SWD_SPEED_KHZ, JlinkAccessStatus, JlinkProbeInfo, JlinkSelector,
    JlinkSnapshot, LinkHealth, MAX_SWD_SPEED_KHZ, MIN_SWD_SPEED_KHZ, TargetError, TargetErrorCode,
    TargetPeer, TargetSpec,
};
