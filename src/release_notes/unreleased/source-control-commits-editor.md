feature: Source Control 侧栏 COMMITS 标题行的 `?` 左侧新增 `↗` 按钮，把 COMMITS 像打开文件一样作为编辑器标签页打开（编辑区以完整宽度显示提交图与 `▾ COMMITS ¥ $ All Branches ... ? *` 标题行）；也可按 `Ctrl+Alt+G`（macOS `Cmd+Opt+G`）或运行命令面板的 `Git: Open COMMITS in Editor`，并可在 `keybindings.json` 中重新配置。该标签页活动时侧栏隐藏 COMMITS，关闭后恢复；编辑器内保留点击、滚轮、滚动条、右键与 j/k 分支导航、查找/过滤/设置等全部操作，`Tab` 不离开图，`Alt+J`/`Alt+K` 仍切标签，Vim 模式用 `Ctrl+W` 窗口前缀在分栏间导航并用 `Alt+W` 关闭标签（非 Vim 模式用 `Ctrl+W` 关闭）。

fix: xterm `modifyOtherKeys` 模式下的可打印修饰字母序列（例如 `Ctrl+Alt+G` 的 `CSI 27;7;103~`）现在会解码为对应字符与修饰键，不再被丢弃。

fix: 打开或切换到 COMMITS 标签页时会关闭文本标签遗留的内联查找栏、补全/参数提示与 Vim 插入/可视临态；编辑器 COMMITS 里的 Ctrl+点击比较不再被文本编辑器的 Go to Definition 分支拦截，右键 Select for Compare / Compare with Selected 也会正常更新侧栏 COMMIT/CHANGES。macOS iTerm2/Ghostty 转发 `Cmd+Opt+G` 打开 COMMITS（iTerm2 的 Find Next 重定位到 `Cmd+Opt+Ctrl+N`）。

fix: 查找栏打开时 `Alt+J`/`Alt+K` 仍切换编辑器标签，切到 COMMITS 时清理查找栏而不是把快捷键写成查询字符；关闭标签使 COMMITS 成为活动标签（关闭当前标签、Close Others、Close to the Right、Close All、Close Saved）时同样清理查找栏、补全/参数提示、片段与 Vim Insert 临态；编辑器 COMMITS 里 `Ctrl+Shift+点击` 保留 Go Back 鼠标手势；右键菜单绘制在编辑器/终端查找栏之上，不再被查找栏遮挡。

fix: Filter Branches 与 COMMITS `j`/`k` 分支选择弹窗登记为居中 popup（图片避让、鼠标不穿透且点击外部关闭），Filter Branches 查询框支持粘贴；其它标签已固定时 `Close Others` 即使没有关闭标签、仅把活动页切到 COMMITS 也同步状态并清理；统一清理 COMMITS 接管时的全部 Vim 临态（含 `:s///c` 交互确认与 Visual Block 多光标 Insert），结束打开的 Vim 撤销组，避免切回后单光标输入变成多行修改或非 Vim 粘贴并入旧的 Insert 撤销步。

fix: 分屏焦点切换（Focus Group、`Ctrl+W` 分组切换、鼠标点击其它分屏）与 COMMITS 图按键都会先收口离开标签的 Vim 临态：块插入多光标、`vim_block_insert` 与撤销组不会留在旧分屏；切回文本标签时立即清理块多光标，同时不误清后台文本标签里用户有意保留的普通选区/多光标。
