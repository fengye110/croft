fix: Run and Debug 空状态的主按钮和 `F5` 现在默认指向本工作区 `.croft/launch.json` 的第一个可见配置（如 `Debug N20 Cortex-M3`），显式切回 “Debug active file — no configuration” 后保持活动文件目标；带 `+x` 权限位的 C/C++ 等源码按 `Debug` 处理，不再误显示为 `Run`。
feature: Run and Debug 空状态直接列出工作区可见的 `launch.json` 配置与 compound 条目（与配置选择器同样的过滤、排序和标签），点击条目即选中并启动，不必先打开配置选择器。
