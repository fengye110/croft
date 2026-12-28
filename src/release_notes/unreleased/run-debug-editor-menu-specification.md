feature: 调试暂停时，编辑器正文右键菜单提供 Add to Watch（鼠标下的变量或 `channels[1].status`、`p->head` 等成员/下标访问路径，单行选区优先）与当前行的 Add Breakpoint / Remove Breakpoint，`Alt`+`M` / `Shift+F10` / Menu 键打开同一菜单；这些调试项只在暂停时出现。
fix: Cortex-M3 调试索引通过 `DW_AT_specification` / `DW_AT_abstract_origin` 回填变量定义的名字和类型，修复 `g_ports` 等全局变量在 Globals / Statics 与 Add Watch 补全中缺失，并按定义顺序展示。
