# 第三方协议参考声明

`crates/croft-cortex-m3-debug` 中的 Linux USB 与 J-Link SWD 协议实现参考了 [probe-rs 0.32.0](https://docs.rs/crate/probe-rs/0.32.0/source/src/probe/jlink/)（提交 `48f5e4d53c690a1d40c2454033c6f785b4f4f95c`，许可 `MIT OR Apache-2.0`）的 SEGGER J-Link 命令号、PID 过滤规则、能力位定义、SWD 接口选择与 `0xCF` 位流格式。

本实现直接通过 Linux `sysfs` 与 `usbfs` 独立编写，不链接 `probe-rs` 或任何 SEGGER 专有库/固件。
