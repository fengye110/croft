fix: Cortex-M3 J-Link USB 后端与 TCP 共用同一组缺省值：`loadOnAttach`/`stopAtEntry` 默认 `true`、`allowMemoryWrite` 默认允许、`memoryRegions` 默认 `[0, 0x28100000)`；Croft 默认特性启用 `jlink-usb`，常规构建即可直接使用 USB SWD 调试。
