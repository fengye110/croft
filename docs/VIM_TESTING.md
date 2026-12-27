# Vim 模式真实 PTY 回归测试指南

本文记录 Croft Vim 模式的真实终端（PTY）端到端测试思路、套件覆盖、运行方式与维护约定。测试脚本为 [`docs/vim_pty_test.py`](./vim_pty_test.py)，实现与历史缺陷记录见 [`docs/vim优化.md`](./vim优化.md) 第 6.8～6.10 节；编辑器右键菜单的 `Find in Files` 见 [`docs/EDITOR_CONTEXT_MENU.md`](./EDITOR_CONTEXT_MENU.md)。

## 1. 测试目标与原则

- **只测真实运行路径**：启动编译出的真实 `croft` 二进制，在 Linux PTY 中用真实终端字节流驱动，不使用 `TestBackend`、不直接调用内部函数，也不以单元测试替代集成验收。
- **屏幕 + 落盘双重校验**：
  - 屏幕校验用于交互反馈：模式栏（`NORMAL`/`INSERT`/...）、`showcmd` 回显（如 `2d`）、光标形态 DECSCUSR（块/下划线/竖线）、状态文本、标签页等。
  - 文件落盘校验用于最终事实：通过 `:w` 或 `ZZ` 保存后读取磁盘内容，断言每个命令的最终效果。
- **隔离、可重复**：每个套件使用独立的临时工作区、临时 `HOME`、临时 `XDG_CONFIG_HOME`/`XDG_STATE_HOME` 与自己的配置文件，互不污染，也不会读写开发者的真实配置。
- **以标准 Vim 为语义基准**：不确定的语义先用本机真实 Vim 验证（例如 `vim -Nu NONE -n -es`），再写断言，避免凭记忆写出错误期望。

## 2. 运行方式

在仓库根目录执行（长命令建议按项目规范使用 `script -qefc` 保留实时输出与日志）：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --bin croft
python3 docs/vim_pty_test.py
```

成功时退出码为 0，并输出：

```text
ALL 12 REAL-ENVIRONMENT PTY VIM SUITES PASSED!
```

- 可通过环境变量 `CROFT_BIN=/path/to/croft` 指定被测二进制；否则自动从仓库根目录的 `cargo metadata` 解析 `target_directory`，使用其中的 `debug/croft`。
- 脚本会自行从自身位置推导仓库根目录，因此从任意当前目录运行 `python3 /path/to/croft/docs/vim_pty_test.py` 都可以。
- 辅助回归（实现层快速检查，不替代本脚本）：

```bash
cargo test --bin croft -- --test-threads=4 vim
```

- 复用同一 `RealCroftPty` 工具的其他真实 PTY 脚本（各自有独立入口，不改变这里的 12 个 Vim 套件）：
  - `docs/vim_vsplit_pty_test.py`：Vim Ex `:vs[plit]`（含 `:vsp` 等缩写）与 `:sp[lit]` 缩写分屏，见 `docs/VIM_VSPLIT.md`；
  - `docs/settings_menu_help_pty_test.py`：齿轮菜单 `Help` 行（与 F1 同效），见 `docs/SETTINGS_MENU.md`；
  - `docs/activity_bar_zoom_pty_test.py`：活动栏 4 格宽与竖线紧贴、字号放大后图标按新 cell 像素重烘且间隙保持 chrome 背景、Sixel 终端无 TIOCGWINSZ 像素尺寸时仍显示图标而不误报不支持（无 XTWINOPS 回复用 8×16 保守画布，有 `CSI 16 t` 回复则随字号缩放按真实 cell 像素重烘），见 `docs/LAYOUT.md`；
  - `docs/commit_detail_pty_test.py`：Source Control 历史详情态——点击单 commit 在面板内只读显示 COMMIT message（展开时 COMMIT 标题区域显示提交人与详细北京时间 `YYYY-MM-DD HH:MM:SS (+08:00)`，折叠时隐藏时间并保持标题贴底）与 CHANGES 改动文件（A/M/D/R 徽章、增删统计），点击或 `Enter` 打开左右标题分别为 `<旧文件名?> @ <父提交真实短 hash>` 与 `<文件名> @ <短 hash>` 的单文件只读 diff（根提交左侧为 `/dev/null`，标题只显示文件名，含重命名/删除/新增）、只读消息区拒绝输入与提交、COMMIT/CHANGES 折叠（点击标题、`B`、`Left`/`Right`，折叠标题贴底停在 COMMITS 上方）、拖拽只读消息框下方分隔条调整高度且不移动 COMMITS、`✕` 关闭与 `Esc` 先退出详情再切回 Explorer，以及 Ctrl+点击进入两 commit 比较详情（两条带短 hash 标签的 message、两 commit 间差异文件）并点击文件打开左右标题分别为 `<旧文件名?> @ <左短>` 与 `<文件名> @ <右短>` 的单文件 diff；`docs/commit_compare_pty_test.py`：COMMITS 提交比较——Select/Unselect for Compare、Compare with Selected、Ctrl+点击进入比较详情与高亮语义、比较详情打开单文件 diff，以及 Compare with Working Tree 进入 commit 与 working tree 的比较详情并点击 CHANGES 文件打开单文件 diff（右侧 working 文件可编辑、缺失文件可由 Revert hunk 递归创建，另见 `docs/commit_compare_working_tree_pty_test.py`）；`docs/commit_graph_working_tree_pty_test.py`：COMMITS 第一行固定 `working tree`——点击回到可编辑工作区视图（CHANGES 显示工作树改动、设置 message 并提交、新 commit 后仍固定首行）、选中 commit 后 Ctrl+点击 working tree 与反序先选 working tree 再 Ctrl+点击 commit 都得到 commit 左/working tree 右的比较详情与单文件 diff、键盘 Up/Enter 回到工作区以及干净工作区仍显示该行；
  - `docs/commits_editor_pty_test.py`：COMMITS 编辑器标签页——侧栏 COMMITS 标题行 `?` 左侧的 `↗`（顶部 SOURCE CONTROL 标题行不再绘制）与 `Ctrl+Alt+G`（kitty CSI-u、传统 Meta+Ctrl、xterm modifyOtherKeys 分块编码）及命令面板 `Git: Open COMMITS in Editor` 都能把 COMMITS 像打开文件一样放到编辑器标签页，编辑区完整显示 `▾ COMMITS ¥ $ All Branches ... ? *` 标题行、提交图与摘要/作者/短 hash/日期列，活动时侧栏隐藏 COMMITS；编辑器内 `f`/`s`/`/`/`Ctrl+F`/`r`、`Tab`/`Shift+Tab` 不跳侧栏、过滤/设置/查找弹层鼠标交互、点击/↑↓/右键/j/k 分支选择弹窗/滚轮/滚动条拖拽、`Alt+J`/`Alt+K` 切标签与点击 `↗` 复用已有标签、Vim 模式 `Alt+W` 关闭标签与 `Ctrl+W h/l` 分栏导航、非 Vim 模式 `Ctrl+W` 关闭标签，以及分栏非活动组 COMMITS 只读绘制、不抢键盘并可从非活动组点击激活；查找栏打开时 `Alt+J` 仍切标签并关闭查找栏、右键 COMMITS 标签 `Close Others` 关闭文本标签后清掉查找栏与 Vim INSERT 并直接响应 `f`；编辑器 COMMITS 中 Ctrl+点击进入比较、右键 Select/Compare with Selected 更新详情与 Ctrl+Shift+点击 Go Back 回到文本标签；Filter Branches 查询框支持括弧粘贴；固定 notes.txt 后 Visual Block 多光标 INSERT + 查找栏或 `:s///c` 交互确认时右键 COMMITS `Close Others`（不关闭固定标签、仅切走活动页）也会退出 INSERT/清除确认、清掉旧标签上的多光标且切回后 `i` 只单光标改首行，切走时还会结束旧 Insert 撤销组使切回后的括弧粘贴单独成为一个撤销步（`u` 只撤销粘贴、再 `u` 才撤销 Q），y/f 不再作用于旧文件；分屏焦点切换（左 COMMITS / 右 notes，右分屏块插入 INSERT 时鼠标点击左分屏 COMMITS 再点回右分屏 notes）退出 INSERT 并只单光标修改首行；
  - `docs/source_control_resize_pty_test.py`：Source Control 提交区三行消息框、无空行、鼠标拖拽消息框分隔条/COMMITS 顶边钳制、CHANGES 与 COMMIT 折叠、折叠区块贴底（COMMITS 停靠侧栏最后一行，CHANGES 折叠条贴在列表底部 / COMMITS 上方，折叠 CHANGES 不改变 COMMITS 高度，两者都折叠时标题在上方空白下堆叠），以及 `B` 键切换提交区；`docs/source_control_hero_clear_pty_test.py`：无仓库 hero 图（蓝色圆环 Y 形）切到仓库后触发终端清屏且不重发（iTerm2 OSC-1337 路径）；
  - `docs/source_control_commit_wheel_pty_test.py`：Source Control COMMIT 消息框鼠标滚轮——工作区多行消息在消息框上滚动消息本身（SGR/X10/rxvt 三种终端编码）而非 CHANGES、首尾 clamp、滚轮后编辑恢复光标行可见、CHANGES 上滚轮仍正常滚动，历史详情只读 COMMIT 消息框（压缩到 1 行）滚轮滚动与 clamp 且不影响详情 CHANGES；`docs/source_control_commit_mouse_only_pty_test.py`：COMMIT 仅鼠标点击提交——占位提示只显示 `⏎ newline`、Enter/Shift+Enter/kitty 裸 Enter 换行不提交、Alt+Enter 的 Meta（`ESC CR`）/xterm（`CSI 27;3;13~`）/kitty（`CSI 13;3u`）编码只换行、Ctrl+Enter/Cmd+Enter/xterm Ctrl+Enter（`CSI 27;5;13~`）不提交不推送、点击 Commit 按钮提交完整多行消息并清空输入框；
  - `docs/inline_blame_gitlens_pty_test.py`：GitLens inline blame 固定 120 列位置（超过 120 列的行尾 +2）、状态栏 Tab Size 切换（4↔2）、齿轮菜单 `Show GitLens` 快速开关与 `disable_inline_blame` 持久化/重启，见 `docs/SETTINGS_MENU.md`；
  - `docs/explorer_keyboard_pty_test.py`：Explorer `j`/`k`、`h`/`l`（`h` 在文件上折叠其所在目录）、`o`、`Ctrl+O` 激活、`/` 名称搜索（含 `n`/`p`/`Esc`），以及打开文件自动展开并居中、活动文件/目录高亮（含鼠标单击预览留树焦点、`j`/`k` 预览跟随与 `Enter` 固定标签聚焦编辑器，以及颜色断言，和 `TERM=xterm` 16 色下活动/聚焦/失焦选中行的可见底色断言），见 `docs/EXPLORER_KEYBOARD.md`；
  - `docs/bottom_panel_hide_pty_test.py`：底部面板隐藏按钮，见 `docs/BOTTOM_PANEL_HIDE_BUTTON.md`；
  - `docs/terminal_ctrl_p_pty_test.py`：终端面板 `Ctrl+P` 透传——真实点击 TERMINAL 标签后 `cat -v` 收到传统 `0x10` 与 kitty CSI-u `CSI 112;5u`（含分块到达、Repeat 透传与 Release 忽略），且 `Cmd+P`、OUTPUT 标签焦点与编辑器焦点下的 `Ctrl+P` 仍打开 Go to File；
  - `docs/terminal_find_keys_pty_test.py`：终端面板 `Ctrl+F` 透传与 `Ctrl+Alt+F` 终端查找——真实点击 TERMINAL 标签后 `cat -v` 收到传统 `0x06` 与 kitty CSI-u `CSI 102;5u`（含分块到达、Repeat 透传与 Release 忽略）且不打开查找栏；`Ctrl+Alt+F`（kitty `CSI 102;7u`、传统 Meta 前缀 `ESC 0x06`、分块与 Repeat）、macOS `Cmd+Opt+F`（`CSI 102;11u`）与 `Cmd+F`（`CSI 102;9u`）打开查找栏、输入驱动查询且不写入 shell，Release 不打开查找栏；
  - `docs/vim_visual_line_yank_pty_test.py`：Vim V-LINE `Vjy` 拷贝——真实按键 `V`/`j`/`y` 后回到 NORMAL 即清除选区高亮（`cell_style` 背景恢复，无需 Esc），后续 Normal `p` 粘贴所选两行且不改原行，`:w` 结果正确；
  - `docs/vimdiff_hunk_jump_pty_test.py`：vimdiff / 合并冲突 hunk 与冲突跳转——真实 TwoFiles diff（Vim 关/开两套）中 `Alt+Down`/`Alt+Up` 在 Normal/`:` 命令行/`/` 搜索行/pending `f`/count/Visual 各状态跳到下一/上一 hunk（单文件内首尾不回绕、到首尾保持不动；跨 CHANGES 文件导航另见 `docs/diff_change_cross_file_pty_test.py`；底栏 `: n/m` 同步、跳转清瞬时状态并退出 Visual；pending count 状态只跳一个 hunk 并清空），覆盖 xterm `CSI 1;3A/B`、kitty CSI-u（`57419/57420;3u`）、Meta 前缀（`ESC`+`CSI A/B`）、Press/Repeat/分块到达（不完整前缀不跳、补齐末字节才跳）与 Release 忽略，已退役的 diff 视图 `F7`/`Shift+F7`/`CSI 31~`/`Ctrl+Alt+arrows`/纯 `Ctrl+Up/Down` 均不跳且不改文件；真实 diff3 标记文件的 Merge Editor 中验证 `F7`/`Shift+F7`/`Ctrl+Alt+Up/Down`（含 macOS `Cmd+Opt+Up/Down` 的 `CSI 1;11A/B`；`Shift+F7` 的 `CSI 31~` 字节由 patched crossterm 直接解码为 `Shift+F7`，`CSI 29~` 仍为 F14）及纯 `Ctrl+Up/Down`（终端丢弃 `Alt` 的 `CSI 1;5A/B`、kitty、Press/分块）在冲突块内部跳转且与 `: Conflict n of 2`/行号对应，裸 `Alt+Up/Down` 仍只滚动源面板、`Ctrl+Alt+Shift+Down` 走列选择（不跳冲突）、`F7`/`Shift+F7`/`Ctrl+Alt+Up/Down`/纯 `Ctrl+Up/Down` 在 Vim `:`/`/` 命令行与 pending 前缀期间交给 Vim 输入（不跳冲突）、Release 忽略，全套编码一致；普通编辑器的 marker-only 冲突文件验证 `F7`/`Shift+F7` 与 `Ctrl+Alt+Up/Down`（含 macOS `Cmd+Opt`）及纯 `Ctrl+Up/Down` 一致地在冲突块内部跳到上一/下一/回绕冲突（xterm/kitty/Meta/分块/Repeat，Release 忽略），`Ctrl+Alt+Shift+Down` 走列选择不跳冲突，且 Vim `:`/`/` 与 pending 前缀期间不跳冲突；以及补全/内联建议优先级套件验证冲突缓冲区中打开单词补全弹窗时 `Ctrl+Down` 只把补全高亮从 `cap` 移到 `car`（Enter 接受 `car`、光标行与冲突不变）、live inline ghost（本地 mock 模型 `CROFT_COMPLETE_URL`）时 `Ctrl+Down` 接受下一建议行插入缓冲区而非跳冲突，`Ctrl+Alt+Down` 在补全弹窗/ghost 激活时仍在标记冲突文件与 Merge Editor Result 中照常跳冲突；
  - `docs/quick_open_prefix_pty_test.py`：Go to File 无提示符与 Command Palette `>` 退格回 Go to File，见 `docs/QUICK_OPEN_PREFIX.md`；
  - `docs/quick_open_nav_highlight_pty_test.py`：Quick Open `Ctrl+J`/`Ctrl+K` 结果导航与整行高亮（含 `TERM=xterm` 16 色下 ANSI Blue 色带、目录/名称可读性及选中行随导航移动），见 `docs/QUICK_OPEN_NAV_HIGHLIGHT.md`；
  - `docs/search_keyboard_pty_test.py`：SEARCH 侧栏 `Ctrl+W h/l` 面板导航、`Ctrl+Alt+F` 非编辑态（不选中查询、忽略字符/Backspace/`Ctrl+A`/粘贴）、`F3`/`Alt+F3`/`Alt+J`/`Alt+K` 结果导航，以及 `Alt+F3` 的 Meta 前缀（`ESC ESC O R`）、xterm（`CSI 1;3R`）与 kitty CSI-u（`CSI 57366;3u`）编码回归；
  - `docs/diff_vim_pty_test.py`：只读 diff 视图的 Vim 支持——`j`/`k`/`G`/`gg` 滚动、`/`/`?` 搜索与 incsearch Esc 回滚、零宽 `/$` 后 `n`/`N` 前进/后退/首尾回绕（`Ctrl+G` 校验行号）、`:$`/`:noh`/`:'<,'>noh`（Visual `:` 预填范围被剥离且退出 Visual）/`:q`、只读编辑命令拒绝（`i`/`dd`/`x`/`~`/`p`/`J`/`2s`/`:s///`，裸 `s`/`r` 仍走 hunk 操作）、Visual/行模式 yank 与命名寄存器粘贴、`Tab`/`Shift+Tab` 切左右列、`when: vim_normal` 的 keybindings 映射、`Ctrl+w s/v/h/j/k/l/w/W/o` 分屏、组切换与仅保留当前组、文本空行 `Ctrl+v` 后下一键保持 V-BLOCK、空行 Visual Block 经 `Cmd+1` 直接切到另一文本标签页后首键归一化且不删除该标签页文本、再经 `Cmd+2` 切回原标签页后 `i` 输入只改一处（旧块选区与多光标已清），文本组 `i` 进入 Insert、diff 组 `i` 只读的校验；以及真实 Source Control HEAD-vs-工作区 diff 中头部 `↶`/`↷`/`↑`/`↓` 四个按钮的悬浮提示（`Undo hunk edit (u)`/`Redo hunk edit (Ctrl+U)`/`Previous change (Alt+Up)`/`Next change (Alt+Down)`）、空历史 `u`/Ctrl+U 报 `Nothing to undo`/`Nothing to redo` 且不 stage、Command Palette 中 `Git: Unstage Hunk` 仍列出但不再显示 `U in diff` 提示、已退役 `F7`/`Shift+F7`/`CSI 31~`/`CSI 29~`/`Ctrl+Alt+arrows`/纯 `Ctrl+Up/Down` 不跳、xterm `CSI 1;3A/B`/kitty CSI-u/Meta 前缀 Alt 跳转两 hunk（`Ctrl+G` 行号校验）且在 `:`/`/`/pending find/operator/count/Visual 各状态跳转并回到干净 Normal、底栏 `: 1/2`/`: 2/2` 计数与 Alt 跳转/左→右覆盖提示（`Alt + ←` 不显示）、`Alt+Left` 在 SCM diff 被拒绝且不动磁盘、缝隙 `→` 悬浮显示 `Revert hunk (Alt+Right)` 点击立即只还原所点 hunk、头部 `↶`/`↷` 与 `u`/raw+kitty `Ctrl+U` 撤回/重做并刷新到 2 hunk/1 hunk、xterm/kitty `Alt+Right` 还原剩余 hunk 到 `: 0/0`、LIFO `u`/raw `Ctrl+U` 往返且不 stage，且 Vim 命令行与 pending 前缀仍把 `u`/`Ctrl+U` 当输入（`:` 下 `:u` 不撤回、`:where` 被 raw/kitty `Ctrl+U` 清空而非重做、pending `f` 后 `u` 作查找目标，均不动文件也不消耗历史，随后裸 `u`/kitty `Ctrl+U` 仍撤回/重做；`U`/Shift+U 同作撤回——raw xterm 大写 `U` 与 kitty CSI-u `Shift+u` `CSI 117;2u` 均撤回、`Ctrl+U` 重做）；以及第四套件在真实 TwoFiles diff（`Cmd+K S`/`Ctrl+P`/`Cmd+K C`）中验证 Vim 关/开都显示 Alt 跳转与两方向覆盖提示（无 F7/Ctrl+Alt 文案）、退役 Ctrl+Alt 六编码不写盘、空栈 `u`/Ctrl+U 提示、Vim off 下 xterm `Alt+Right`（写 right）与 kitty `Alt+Left`（写 left）写盘后 `u`/raw+kitty `Ctrl+U`/`u` 往返恢复、留下一次未撤回历史并新开第二个 two-file diff（`z_alpha.txt` ↔ `z_beta.txt`）验证其 `u`/`Ctrl+U` 报 `Nothing to undo`/`Nothing to redo` 且不写盘、不清空第一个 diff 的撤回栈，经 `Alt+K`/`Alt+J` 切回后 `u` 仍恢复 `right.txt` 到 `: 1/6`、Vim on 下 `Alt+Down`/`Alt+Up` 导航及 `:`/`/`/pending `f`/Visual 状态下覆盖并回 Normal 后再 `u` 恢复原文件；随后用 xterm `CSI 1;3C`/`1;3D`、kitty CSI-u `CSI 57418;3u`/`57417;3u` 与 Meta 前缀 `ESC`+`CSI C`/`D` 六种编码依次覆盖六个 hunk 刷新到 `: 0/0` 且两文件相等；再验证重建 diff 后 `u`/raw `Ctrl+U` 与头部 `↶`/`↷`（悬浮 `Undo hunk edit (u)`/`Redo hunk edit (Ctrl+U)` 并点击）跨重建撤回/重做，最后外部修改 `right.txt` 后下一次 `u` 显示 `Undo blocked: right.txt changed on disk since that hunk edit` 且不覆盖外部改动；另打开 `right.txt` 的文本 tab 作未保存修改后回 diff 按 `u` 显示 `Undo blocked: right.txt has unsaved changes` 且不写盘、丢弃该脏 tab 后栈仍保留并再次显示磁盘改动受阻，以及把 `right.txt` 换成指向同内容文件的符号链接后按 `u` 显示 `Undo blocked: right.txt is no longer a regular file` 且不写穿链接目标；以及第五套件在 90 行真实 Source Control diff 中验证打开首个 hunk 及 `Alt+Down`/`Up` 跳到第 2/3/2 个 hunk 后，活动修改行位于 diff body 的垂直居中行（不在旧的第 3 行，屏幕行几何断言），且右侧概览标尺为每个 hunk 绘制一个 `━` 标记、当前 hunk（与底栏 `: n/m` 一致）的标记以 accent chip 高亮（SGR 单元格 fg/bg 断言）并随 `Alt+Down`/`Alt+Up` 与鼠标点击切换（旧标记恢复普通红/绿样式）、悬浮显示 `Jump to hunk` 且同样使用 accent chip，真实鼠标点击最后一个标记跳到第 3 个 hunk 并居中、底栏变为 `: 3/3`，并在 80 列窄终端中验证底栏仍显示两个 `Alt + ↓ next` / `Alt + ↑ prev` 跳转提示、无退役 F7/Ctrl+Alt 文案且覆盖提示让位；以及第六套件在左侧可写的真实 TwoFiles diff 中验证每个 hunk 行缝隙绘制 `←` 按钮、悬浮显示 `Right over left (Alt+Left)`、真实鼠标点击只将所点右侧 hunk 覆盖左侧并刷新 diff 与 `: 1/2`→`: 1/1`→`: 0/0` 计数，最后两文件相等且 body 不再有 `←` 按钮；随后头部 `↶`/`↷` 按钮（悬浮 `Undo hunk edit (u)`/`Redo hunk edit (Ctrl+U)`）与 `u` 撤销/重做这些缝隙覆盖（`←` 按钮恢复，文件回到对应状态）；以及第七套件在左侧可写的真实 TwoFiles diff 中关闭 Vim 后以真实 SGR 鼠标按下→按住移动→松开拖动中间缝隙（两格抓取区：缝隙及其左侧空白格均可悬浮/起拖）：悬浮显示 `Drag to resize`，拖动改变头部 `↔`、分隔线和 hunk `←` 按钮位置（拖到最右夹紧时头部 `↔` 被更宽的 `↶ ↷ ↑ ↓` 按钮条遮住，以缝隙 `←` 按钮定位同一列）且不改磁盘文件，拖动后的 `←` 按钮仍能覆盖对应 hunk 并在刷新后保留宽度，继续向右/左拖到边界时夹紧且两列仍保留行号 gutter 与文本单元。

## 3. 测试环境与夹具

### 3.1 进程与终端

`RealCroftPty` 使用 `pty.openpty()` 创建伪终端，通过 `TIOCSWINSZ` 设置默认 `30x120` 窗口：

- 启动命令：`croft <workspace> --zen --open-file <file>`（无文件场景可使用仅 workspace）。
- 环境变量：过滤 `SSH_*`、`TMUX`、`STY`、`KITTY_WINDOW_ID`、`ITERM_SESSION_ID`；设置 `HOME`/`XDG_CONFIG_HOME`/`XDG_STATE_HOME` 指向临时目录，`TERM=xterm-256color`、`COLORTERM=truecolor`、`SHELL=/bin/sh`。
- 写入 `$XDG_CONFIG_HOME/croft/config.json`：

```json
{
  "vim_mode": true,
  "suppress_terminal_warning": true,
  "vim": { "use_system_clipboard": false }
}
```

其中 `suppress_terminal_warning` 是真实测试的关键：在 `xterm-256color` 下 croft 启动会显示 `UNSUPPORTED TERMINAL` 启动提示，任何按键只用于关闭该提示，会吞掉脚本发送的第一个键（典型症状：`2d` 状态栏只剩 `d`，`3x` 只删 1 个字符）。测试必须关闭该提示，或先发送一个哑键。

- 可选 `keybindings.json`：套件 7 与套件 9 使用，用于验证用户映射。
- 启动参数 `--open-file` 让测试直接打开目标文件（路径由测试临时目录构造）。

### 3.2 终端交互

- `wait_ready("NORMAL")`：循环读取 PTY 输出，等待屏幕/文本中出现 `NORMAL` 后继续。
- `send()` / `send_keys()` / `ex()`：向 master fd 写入真实按键字节（普通字符、ESC 序列、Ctrl 字节等）；`ex("w")` 即发送 `:w<CR>`。
- 终端查询应答：脚本内 `_answer_terminal_queries()` 对 DA1（返回 `ESC[?62;22c`）与 DSR（`ESC[1;1R`）做响应，并跟踪 alt screen 状态。
- 输出读取：非阻塞 master fd + `select`，按固定 `pump`/`settle` 时间窗口收取字节。
- 退出：`quit_and_wait()` 发送 Esc 与 `:qa!` 并回收退出码；每个套件在 `finally` 中 `close()` 清理 master fd、进程组与临时目录。

### 3.3 简化 VT 屏幕模型

脚本内置了一个轻量 ANSI/VT 解析器，维护一个 `rows × cols` 字符网格与前缀/定位状态：

- 忽略 OSC / DCS / APC 序列与颜色样式。
- 支持测试用到的 CSI 子集：`H`/`f` 光标定位、`J` 清屏、`K` 清行、`b` 重复字符、`C` 光标前移，以及 `\r`、`\n` 与普通字符写入。
- 提供 `plain_text()`（去除控制序列后的原始文本）与 `screen_text()`（网格快照）。
- **限制**：它不是完整终端模拟器，不处理滚动、宽字符、完整 CSI 和颜色；因此屏幕断言用于辅助检查（模式、showcmd、光标形态、标签等），最终内容始终以保存后的文件为准。

## 4. 十二个测试套件与覆盖点

脚本中 `run_all_tests()` 按顺序执行 12 个套件，每个套件独立临时工作区、独立进程，验证后保存/退出并断言文件内容。

### Suite 1：模式、光标形态、Insert/Replace、Undo/Redo 与 `.` 重复

- 文件：`hello world` / `  indented` / `last line`。
- 断言 Normal 块光标（`DECSCUSR`）、operator-pending 下划线光标及 `showcmd` 显示 `2d`、Insert 竖线光标。
- `i`/`a`/`I`/`A`/`o`/`O`、`Ctrl+[` 退出 Insert；计数插入 `3a!`、`I` 首个非空白、`o` 新行。
- Insert 模式控制键：`Ctrl+u`、`Ctrl+w`、`Ctrl+h`、`Ctrl+v<Tab>` 字面量、`Ctrl+o 0` 一次性 Normal 命令、`Ctrl+r a` 插入寄存器。
- 字符替换 `r`、计数替换 `2rX`、Replace 模式 `RYY`、`u`、`Ctrl+r`、`$.` 重复上一次修改。
- 关键标准校准：
  - `yw` 包含词后尾随空格（寄存器为 `PRE_hello `）。
  - `2rX` 后光标停在最后一个被替换字符（第二个 `X`），故 `llRYY` 实际覆盖 `t `，结果为 `XXsYYlinYY`。

### Suite 2：Motion 与视口滚动

- 脚本实际发送并验证的运动：`h/j/k/l` 与方向键（`Right/Down/Up/Left`）、`+`/`-`、`w/b/e`、`W/B/E/ge/gE`、`0/^/$/_/g_`、`{N}|`、`gg/G`、`f`/`t`/`;`、`}`/`{`、`(`/`)`、`%`、`]]`、`f+[(lrB` 组合、`Ctrl+d/u/e/y`、`zz/zt/zb`。
- 场景文件包含多段落、标点、句子、括号嵌套和查找目标行，验证落盘结果。
- 覆盖本轮修复的两个回归：
  - `0}` 从首段停到紧邻空行，再 `+` 进入下一段首（而非直接跳到文件末尾）。
  - 句子运动 `)`/`(` 可在句首/句中/空行/段首之间正确回退与前移（`Next sent!` → `Sext sent!` → `(rs` 回到 `second`）。
- 标准校准：`ge` 从 `deltA` 末尾回跳落在标点 `-`。
- 说明：Suite 2 的注释/标题列出了更广的运动清单（空格/退格/回车、`F`/`T`/`,`、`H`/`M`/`L`、`Ctrl+f/b`），当前脚本**没有**实际发送这些键；后续回归扩展可优先补齐。

### Suite 3：Operators、文本对象、大小写/缩进/注释与空定界符

- 文件为 Rust 代码，覆盖：
  - 空定界符 `ci(42`、`ci"ok`、转义引号内 `ci"`、`da[`、`ci<i32`、空标签 `<div></div>` 的 `citSPAN`。
  - 计数增量 `5Ctrl+a`（9→14）与 `2Ctrl+x`（14→12）。
  - `J` 合并行后 `gcc` 注释；`^gUiw` 大写、`w~` 翻转大小写、`>>` 缩进。
  - 末行 `Gcc` 替换整行并保留缩进。
- 全部通过保存文件内容断言。

### Suite 4：寄存器、行级粘贴、Visual / V-Block 与宏

- 匿名寄存器、`"0`、`"_` 黑洞、整行 `yy` 与 `"0P` 后光标落点校验（`rK` 验证落在首个非空白）。
- `Ctrl+v` 块选择 + `I#` 在三行同时插入前缀。
- 字符 Visual `vloU`：`o` 交换选区端点、`U` 转大写（`m1` → `M1`）。
- 宏录制 `qa...q` 与 `@a` 重放（`I*<Esc>jq`、`jq`、`@a`）。
- 说明：套件标题包含 V-Line，当前脚本未实际进入 `V` 行选择或 `gv` 重选；多行选择与选区路径已有其他场景/实现层测试覆盖，但若要作为真实 PTY 回归项需在脚本中补充。

### Suite 5：搜索/incsearch、Ex 替换、命令行与 `:sort`/`:set`

- `/alpha` 增量预览 + Esc 恢复原位；光标位于匹配起点时 `d/foo<CR>` 的删除边界。
- 正则捕获替换 `:2,2s/\([a-z]\+\)=\([a-z]\+\)/\2=\1/g`（`key=val one=two` → `val=key two=one`）。
- 交互式 `:3,3s/cat/dog/gc` + `ynl` 回答（`cat cat cat` → `dog cat dog`）。
- `:4,6sort` 排序；`:no<Tab>` 命令行补全为 `:noh`；`:set ic scs rnu`。
- 通过 `ZZ` 保存并关闭，清理退出。

### Suite 6：Marks、`gf`、跳转列表、交替文件与分屏

- 全局 mark `mA` 设置与 `'A` 跨文件跳回。
- 行内 `goto second.txt:2`，`w` 移到路径再 `gf` 打开第二文件并定位第 2 行，追加 `_GF`。
- `Ctrl+^` 切回交替文件并修改；`Ctrl+w s` 水平分屏、`Ctrl+w k`/`Ctrl+w Ctrl+j` 窗口跳转、`:only` 收尾、`:wqa` 退出。
- 标准校准：脚本按键必须为 `w` + `gf`（`wgf`）；写成 `wfgf` 会多一个 `f` 进入 find pending，状态栏停在 `f`，不会打开文件。
- 说明：该套件标题中的 Jump List 与 Tabs（`Ctrl+o`/`Ctrl+i`、`gt`/`gT`）当前没有独立按键/断言；实际覆盖的是全局 mark、`gf`、`Ctrl+^` 交替文件与分屏/`:only`。后续可在此套件追加 Jump List 和 Tabs 的真实 PTY 用例。

### Suite 7：用户 Keymap、Leader 序列、`jk -> Esc` 与 `timeoutlen`

- `config.json` 设置 `leader = ","`、`timeoutlen = 150`；`keybindings.json` 提供：
  - `jk -> <Esc>`（`vim_insert`）
  - `H -> ^`、`L -> $`（normal/visual）
  - `Q -> L`（`recursive: true`，展开后到 `$`）
  - `<leader> w -> save_file`（normal）
- 验证递归展开 `Qa!`、`ja` 立即输出、单个 `j` 超过 150ms 后按字面量输出、`jk` 退出 Insert、`H`/`iSTART_`、`<leader> w` 直接保存。
- 通过保存文件 `"    START_hello world!jaj\n"` 检查完整输入与超时行为。

### Suite 8：Space 键模式行为（Normal / Visual 向下翻页）

- 使用 100 行文件（`line001` … `line100`）在真实 PTY 中验证 Croft 的 Space 定制行为（见 `docs/vim优化.md` 6.9）：
  - Normal 模式按 `Space`：状态栏 `Ln` 明显前进；再与打开同一文件按 `PageDown` 的结果对比，`(Ln, Col)` 必须一致。
  - Visual 模式 `v` 后按 `Space`：模式仍为 VISUAL、光标行同步前进；随后 `d` 删除选区并保存，断言删除了跨多行内容（选区确实随翻页向下扩展）。
  - Insert 模式 `iX Y<Esc>`：空格仍作为普通字符写入文件。
  - Operator-pending：在 `abcdef` 上按 `d` + `Space`，保存后为 `bcdef`（只向右删除一个字符，保持标准 Vim 的 `d<Space>` 语义）。
- 校准说明：标准 Vim 的 Normal/Visual Space 等同 `l`（右移）；Croft 按需求定制为向下翻页（`PageDown`），属于有意偏离，回归时以 Suite 8 与 6.9 文档为准。

### Suite 9：`<leader>gf` 与 `search_word_under_cursor`（全局 Search）

- 工作区含 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），`keybindings.json` 将 `<leader>gf` 绑定到 `search_word_under_cursor`（`when: "vim_normal"`，使用默认 leader `\`），验证内置命令与映射配置（见 `docs/vim优化.md` 6.10）。
- 打开 `a.txt`，Normal 模式 `w` 落在 `wr32` 的词头（状态栏 Ln 1, Col 5），发送 `\gf`：
  - 屏幕出现 `SEARCH` 侧栏与 `? wr32` 查询；
  - 等待结果 `2 results in 2 files`，并断言 `a.txt:1: let wr32 = 1;` 与 `b.txt:1: wr32 and more` 都显示；
  - 状态栏仍为 Ln 1, Col 5，编辑器文件内容未被修改。
- 无词场景：打开仅有空白行的 `empty.txt`，发送 `\gf`，断言状态栏显示 `No word under cursor` 且屏幕不出现 `SEARCH` 面板。

### Suite 10：编辑器右键菜单 `Find in Files`（选中文字全局搜索）

- 工作区 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），不依赖 keybindings；使用普通模式真实启动（见 `docs/EDITOR_CONTEXT_MENU.md`）。
- 真实 PTY 中按 `w`、`v`、`e` 用 Vim Visual 选中 `wr32`（状态栏为 `VISUAL`）；从 `screen_text()` 读取含 `let wr32` 的那一行中 `wr32` 的 1-based 屏幕列/行，发送真实 xterm SGR 鼠标右键按下/释放事件（`\x1b[<2;col;rowM` / `m`）。
- 右键菜单出现后断言含 `Go to Definition` 与 `Find in Files`；再从屏幕读取 `Find in Files` 行的列/行坐标，发送真实 SGR 鼠标左键点击（`\x1b[<0;col;rowM` / `m`）。
- 断言左侧切换到 `SEARCH` 侧栏、查询显示 `? wr32`、结果 `2 results in 2 files` 且 `a.txt:1: let wr32 = 1;` 与 `b.txt:1: wr32 and more` 均出现；文件内容未被修改。
- 收尾用 `F6`（`\x1b[17~`）把焦点从 Search 侧栏切回编辑器后再退出。

### Suite 11：编辑器右键菜单 `Find in Files`（无选区搜索点击位置 word）

- 工作区 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），打开 `a.txt`。
- Normal 模式 `w` 落在 `wr32` 词头（Ln 1, Col 5），不产生选区；从屏幕读取 `wr32` 的 1-based 屏幕列/行，在该 word 上发送真实 SGR 鼠标右键，断言编辑器菜单含 `Go to Definition` 与 `Find in Files`。
- 真实 SGR 左键点击 `Find in Files` 行，断言 `SEARCH` 侧栏打开、`? wr32`、`2 results in 2 files`、`a.txt:1: let wr32 = 1;` 与 `b.txt:1: wr32 and more` 均出现，文件内容未被修改。
- 收尾同样用 `F6`（`\x1b[17~`）切回编辑器后退出。

### Suite 12：`Ctrl+Alt+F` 全局 Find in Files（光标所在 word）

- 工作区 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），打开 `a.txt`。
- `w` 落在 `wr32` 词头后发送真实 kitty CSI-u `Ctrl+Alt+f` 序列 `\x1b[102;7u`（modifier byte 7 = 1 + Alt(2) + Ctrl(4)）：
  - 断言 `SEARCH` 侧栏、`? wr32`、`2 results in 2 files` 与两文件命中出现；
  - 断言编辑器光标仍在 Ln 1, Col 5，文件内容未被修改。
- 无词场景：打开仅有空白行的 `empty.txt`，发送同一序列，断言状态栏 `No word under cursor` 且屏幕不出现 `SEARCH`。

## 5. 与标准 Vim 的校准记录

编写或修改断言前，用真实 Vim 对同一按键序列验证；当前已确认的差异点：

| 主题 | 标准 Vim 行为 | 说明 |
| --- | --- | --- |
| `yw` | yank 包含词后空格 | `"PRE_hello "`；只要词用 `ye` |
| `{count}r{char}` | 光标停在最后一个被替换字符 | `2rX` 后在第二个 `X` |
| `ge` 从词尾回跳 | 遇到标点串会停在标点上 | `gamma-deltA` 上落到 `-` |
| `}`/`{` | 段内 `}` 停在段尾空行；无空行时落到缓冲区最后字符 | 连续空行会跳过；空行上继续跨段 |
| `(`/`)` | 句首/段首/空行/EOF 均是边界；句首再退到上一句/空行 | 多行无标点段落视为同一句 |
| `gf` | 光标移到文件名后 `gf` 打开并解析 `:line` | 测试中先行 `w` 到 `second.txt:2` |
| Normal/Visual `Space` | 标准 Vim 为 `l`（右移/扩展一格） | **Croft 有意定制为向下翻页（PageDown）**；Operator-pending `d<Space>` 仍按标准右移，Insert 仍输入空格 |
| `search_word_under_cursor` | 标准 Vim 没有全局 Search 侧栏命令；`*`/`#` 只做编辑器内搜索 | Croft 新增的内置命令，默认快捷键 `Ctrl+Alt+F`（macOS `Cmd+Opt+F`），仍可用户映射（如 `<leader>gf`）；取词规则同 `Ctrl+F`（单行选区优先，其次光标下/左邻完整 word），保留现有过滤与搜索选项 |
| 编辑器右键 `Find in Files` | 标准 Vim 没有此右键菜单项 | Croft 定制：有可搜索选区时单行原样搜索、多行取第一条非空行；无选区时搜索右键点击位置（键盘菜单为光标位置）的完整 word 或左邻 word；空白选区或点击位置无 word 不显示；点击后填充并执行全局 Search，保留过滤/选项 |

可以用如下方式快速验证标准 Vim：

```bash
vim -Nu NONE -n -es -c 'call cursor(1,1)' -c 'normal! 2rX' -c 'call writefile([col("."), getline(1)], "/tmp/vim-out")' -c 'qa!' file.txt
```

## 6. 新增/维护测试的约定

1. 在 `run_all_tests()` 中新增独立套件块（或先拆分为 `run_suite_N()` 函数），沿用 `with tempfile.TemporaryDirectory(...)` + `RealCroftPty(...)` + `try/finally tui.close()` 结构。
2. 文件写入后务必在退出/保存后读取磁盘内容断言；屏幕断言前保证已经 `pump` 到刷新（`wait_ready` 只保证 NORMAL 出现，不保证后续每帧已完成）。
3. 不要依赖真实用户目录：每个套件都使用临时 HOME/XDG 目录。
4. 新配置默认必须包含 `suppress_terminal_warning: true`，除非该套件专门测试启动提示。
5. 需要测试终端光标形态/状态栏 `showcmd` 时，直接断言 `raw_output` 中的 DECSCUSR 字节或 `screen_text()` 文本。
6. 若断言结果与直觉不符，先用本机 `vim` 验证标准语义，再决定修 croft 还是校准脚本；不要把错误的脚本期望留给后续回归。
7. 保持各套件的 `settle`/`pump` 足够覆盖异步渲染和输入处理；测试失败信息中附带屏幕尾行或文件内容，便于定位是状态机、渲染还是脚本时序问题。

## 7. 已知限制

- 依赖 Linux PTY 与 Python 3；不适用于 Windows 原生终端（WSL 可用 Linux 路径）。
- 默认被测二进制为 debug 构建（`target/debug/croft`，或 `CROFT_BIN` 指定）；不自动构建 release。
- 简化 VT 解析器只覆盖测试用到的序列，不是完整终端仿真；UI 大幅改版时可能需要同步扩展 `_feed_vt`。
- 系统剪贴板禁用（`vim.use_system_clipboard: false`），不验证真实系统剪贴板/OSC 52。
- 不覆盖 LSP 语义跳转、拖拽选字等其余鼠标交互、内联图片与终端渲染样式（Suite 10 覆盖编辑器右键菜单的 SGR 鼠标右键/左键事件）。
- 时间驱动测试对高负载机器敏感；若出现偶发等待超时，先重跑并检查 `settle`/`pump` 与机器负载。

## 8. 关联文档

- Vim 实现细节、设计决策与历史缺陷：[`docs/vim优化.md`](./vim优化.md)
- 项目中其他无法复现/环境相关的测试陷阱记录：[`docs/bug.md`](./bug.md)
