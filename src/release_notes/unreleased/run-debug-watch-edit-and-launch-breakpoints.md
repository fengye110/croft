feature: WATCH 行右键菜单新增 Edit Expression，打开预填并可补全原表达式的输入框，提交后原地替换并重新求值，Esc 取消保留原表达式。
fix: 编辑器右键数组声明（如 `g_ports[2]`）Add to Watch 只加入变量名 `g_ports`，不再把声明中的数组维度 `[2]` 当作下标访问。
feature: `launch.json` 的 `"breakpoints"` 支持 `"fun1:11"` 这种不带括号的函数内相对行写法；`board.c:1777`、`src/board:1777` 等含扩展名或路径分隔符的写法仍按文件:行解析。
fix: BREAKPOINTS 列表也会列出函数断点（含 `launch.json` 配置的 `rt_hw_board_init` 等）：点击跳转到函数定义，`✕` 或 `Delete` 移除；重启调试时配置断点保留并重新下发。
fix: `launch.json` 的 `"breakpoints"` 成功应用的条目会记录到调试控制台；适配器标记未验证或拒绝的函数断点会点名原因，不再静默失败。
fix: 切换标签页，或调试器命中后自动打开另一个文件时，BREAKPOINTS 列表、gutter 与启动收集保持全局断点（含条件、日志、命中次数和未验证标记），同一文件多标签编辑重映射行号后只按权威副本下发；从列表或 F9 删除断点会同步到所有标签并清理条件、日志、命中次数与未验证标记。
fix: Cortex-M3 目标运行中新增函数断点采用下次停机绑定的延迟语义（`binding on next halt`），不再被误报为无法绑定；停机后适配器补绑并下发 `Z1`，无法绑定的函数会点名提示原因。
