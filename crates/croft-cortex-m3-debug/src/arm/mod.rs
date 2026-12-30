//! 单核 ARM ADIv5 SWD、DP、MEM-AP 与 Cortex-M3 核调试控制层。

pub mod cm3;
pub mod dp;
pub mod mem_ap;
pub mod swd;

pub use cm3::{
    CoreRegSnapshot, CoreStateSnapshot, DebugCore, InstalledPoint, RamStubOverlap, StubExecError,
    StubExecOutcome, fpb_comparator_value, fpb_num_code, reg_name_to_selector,
};
pub use dp::{SwdDp, SwdWire};
pub use mem_ap::MemAp;
pub use swd::{SwdAck, build_swd_request, parity_u32};
