# Vim 插件优化与 Keymaps 映射增强设计文档

状态：**实施中**（按第四阶段路线图落地，实施记录见文末第六节）

---

## 0. 当前实现概览

croft 当前的 Vim 模式是内置的纯 Rust 状态机模拟层，核心代码分布在以下模块：

| 模块 | 路径 | 职责 |
|---|---|---|
| 扩展清单 | `assets/extensions/vim/extension.toml` | 内置扩展开关标记（关闭后禁用 `Cmd+E` 切换） |
| 状态机与搜索 | `src/vim.rs` | 无副作用输入解析（`VimState`/`VimMode`/`Motion`/`Op`/`TextObject`/`VimAction`）及 Vim 正则搜索（`compile_vim_search`/`find_vim_match`） |
| 动作执行层 | `src/app/editor_input.rs` | `apply_vim_action` 及各类 `vim_*` 执行逻辑、非 Vim 时的 `handle_editor_vim_chord` |
| 按键路由层 | `src/app/key_input.rs` | 全局快捷键、`keybindings.json` 查询与分发、`is_rebindable_chord` 门控 |
| Keymap 与命令 | `src/keymap.rs`、`src/command_registry.rs`、`src/app/commands.rs` | `keybindings.json` 解析、已注册 `Command` 枚举及 `App::run_command` 执行 |
| 状态栏与渲染 | `src/app/frame.rs`、`src/widgets/editor/render.rs` | 模式胶囊渲染、硬件光标位置/样式 |

目前实现定位为「实用日常子集」：仅覆盖 `Normal / Insert / Visual / VisualLine / Command / Search` 六种状态，基础移动 `h j k l w b e 0 ^ $ gg G f t F T ; ,`，三种操作符 `d y c`（含 `dd yy cc`）与两个文本对象 `iw aw`，单键 `x i a I A o O p P u Ctrl+r`，基础宏 `q`/`@`，`/` `?` `n` `N` 搜索，以及 8 个基础 Ex 命令（`:w` `:q` `:q!` `:wq` `:x` `:qa` `:qa!` `:{n}`）。

---

## 一、与标准 Vim 的差异分析

### 1.1 已有功能的行为差异与缺陷（Behavior Gaps & Bugs）

以下问题均为**已实现功能中与标准 Vim 不一致或存在明显缺陷**的点（均基于源码核实）：

#### 1) 模式切换、退出与视觉反馈
1. **`Ctrl+[` 与 `Ctrl+c` 无法退出模式**：
   - `src/vim.rs` 中 `on_key_insert`、`on_key_cmdline`、`on_key_normal_like` 均仅判断 `KeyCode::Esc`。
   - `Ctrl+c` 会 `PassThrough` 并被 `is_editor_copy_key`（`editor_input.rs`）拦截为复制；`Ctrl+[` 在部分终端或 CSI-u 协议下若以修饰键形式上报也无法退出。
2. **光标形态不随 Vim 模式切换**：
   - `src/app/mod.rs` / `src/app/frame.rs` 全程固定为竖线光标（`SteadyBar` / `BlinkingBar`），未在 Normal / Visual 切换为块状光标（`SteadyBlock`），Insert 保持竖线（`SteadyBar`），Replace / Operator-pending 使用下划线（`SteadyUnderScore`）。
3. **Visual 模式 `v` / `V` 切换逻辑错误**：
   - 在 `VisualLine` 模式下按 `v` 会直接退出 Visual（`src/vim.rs:624`），标准 Vim 应切换为字符可视模式（`Visual`）。
   - 在 `VisualLine` 模式下再按 `V` 无反应（`src/vim.rs:628`），标准 Vim 应退出 Visual 模式。
   - Visual 模式下按 `i` `a` `I` `A` `o` `O` `p` `P` `u` `:` 全部被静默吞掉（`src/vim.rs:632`），导致无法 `viw` 选词、无法 `o` 交换选区端点、无法 `p` 粘贴覆盖选区、无法 `:` 自动带入 `:'<,'>` 范围命令。
4. **Insert 模式忽略前置 count**：
   - `enter_insert` 调用了 `self.clear_pending()`（`src/vim.rs:858`），导致 `5iabc<Esc>`、`3a!<Esc>`、`3o<Esc>` 等计数插入不生效。
5. **状态栏缺少 `showcmd`（待决按键回显）**：
   - `VimState` 虽有 `has_pending()`，但 `src/app/frame.rs:1888` 只显示 `NORMAL` 胶囊，不展示已输入的 `2d`、`g`、`f`、`q` 等半成品按键序列。
6. **Normal / Visual 模式下非字母特殊键 `PassThrough` 导致意外修改文本（严重 Bug）**：
   - `src/vim.rs:584` 中 `plain_char(key)` 对非字符键返回 `None` 并透传至 `editor_input.rs:1223-1242`，导致在 **Normal / Visual 模式**下：
     - 按 `Enter` → **直接插入换行符**（标准 Vim 应下移到下一行首个非空白）；
     - 按 `Backspace` → **直接向左删除字符**（标准 Vim 应左移一格）；
     - 按 `Tab` / `Shift+Tab` → **直接插入 Tab / 缩进 / 反缩进或展开 Snippet**（标准 Vim `<Tab>` 等价 `Ctrl+i` 前进跳转）；
     - 按 `Delete` → 不经 Vim 寄存器与行尾 clamp 直接向前删字（标准 Vim 等价 `x`）；
     - 按 `Insert` → 直接切换底层 overwrite 模式，未进入 Vim Insert/Replace 状态；
     - 按 `Space` → 在 `on_normal_char` 被静默吞掉（标准 Vim 应右移一格并可跨行）。
7. **带修饰的方向键被 `vim.rs` 吞掉修饰符（Bug）**：
   - `src/vim.rs:564-567` 直接匹配 `KeyCode::Up | Down | Left | Right` 而不检查 `key.modifiers`，导致 Normal/Visual 模式下 `Alt+↑`/`Alt+↓`（上下移动行）、`Ctrl+←`/`Ctrl+→`（按词移动）、`Shift+方向键`（扩展选区）全部退化为普通单格移动。

#### 2) 移动（Motion）差异
1. **`f`/`t` 查找失败叠加操作符会误删光标下字符（Bug）**：
   - 执行 `dfz` 且当前行不存在 `z` 时，`vim_find_char` 不移动光标（`start == end`），但 `vim_operate_motion`（`editor_input.rs:1893`）因 `start <= end && vim_motion_is_forward_inclusive(motion)` 仍将 `head` 推进一格，导致**误删当前字符**。标准 Vim 查找失败时应取消整个操作。
2. **`d;` / `d,` 漏判 inclusive（Bug）**：
   - `vim_motion_is_forward_inclusive`（`editor_input.rs:3416`）仅匹配 `Motion::Find(CharForward | TillForward, _)`，遗漏了 `Motion::RepeatFind` / `Motion::RepeatFindRev`，导致向前 `f`/`t` 后执行 `d;` 少删 1 个字符。
3. **`t` / `T` 配合 `;` 会在紧邻目标字符处卡死**：
   - `vim_find_char`（`editor_input.rs:1673`）从 `col + 1` 查找并落到 `idx - 1`。当光标已紧贴目标字符前一位时，`idx - 1 == col`，连续按 `;` 原地不动。标准 Vim 在重复 `;` 时会跳过紧邻匹配找下一个。
4. **`w` / `b` / `e` 跨空行与 `dw` 跨行差异**：
   - `vim_word_forward` / `vim_word_backward`（`editor_input.rs:1722`）把空行视作普通空白，会直接跳过所有空行；标准 Vim 会在空行停靠。
   - 在行末最后一个词上执行 `dw`，标准 Vim 仅删到行尾、不吞换行符；croft 会跨行到下一行首词，把下一行错误拼接上来。
   - `vim_class_at` 使用 `line.chars().nth(col)`，一方面未与 `h`/`l` 的 grapheme cluster 对齐，另一方面在长行上有 $O(n^2)$ 性能退化。
5. **`gg` / `G` / `{n}G` / `:{n}` 落点列号**：
   - croft 总是落在列 `0`（`navigation.rs:173-216`），标准 Vim（默认 `startofline`）落在目标行的第一个非空白字符（`^`）。
6. **`PageUp` / `PageDown` / `Home` / `End` 在 Vim 模式下破坏状态**：
   - `src/vim.rs` 未接管这 4 个键，直接 `PassThrough` 到 `editor_input.rs:1207`，会调用 `self.editor.clear_selection()` **强行清空 Visual 选区**，且不执行 `vim_clamp_normal_col()`，可能让光标越过 Normal 模式行尾限制（停在 `line_len`）。
7. **自动换行（Word Wrap）下的 `j` / `k`**：
   - 开启软换行时 `editor.move_up()` / `move_down()` 按屏幕视觉行移动（等价于 Vim 的 `gj`/`gk`），标准 Vim 中 `j`/`k` 按逻辑行移动、`gj`/`gk` 按视觉行移动。

#### 3) 操作符、文本对象、粘贴与撤销差异
1. **`diw` / `ciw` / `daw` / `caw` 限制与偏差**：
   - 依赖 `editor.word_at()`（仅匹配字母/数字/下划线）：光标在**空白字符**或**标点符号**上执行 `diw` 直接无操作，而标准 Vim 会选中连续空白或连续标点。
   - 行末最后一个词执行 `daw` 时，croft 只向后吃空白（`editor_input.rs:1912`），不会按标准 Vim 规则向前吃掉前导空白。
   - `2diw` / `3daw` 的 `count` 在 `apply_vim_action`（`editor_input.rs:1435`）中被直接丢弃。
2. **`cc` 在文件最后一行会错位（Bug）**：
   - `vim_operate_lines(Op::Change, ...)`（`editor_input.rs:1854`）先 `delete_lines(n)` 再 `open_line_above()`。若当前位于文件最后一行，删完后光标上移到倒数第二行，再 `open_line_above()` 会把新行插到**倒数第二行上方**（顺序颠倒且缩进继承错误）。标准 Vim 的 `cc` 应原地清空该行文本并保留原行缩进。
3. **`dd` 删行后光标列位置**：
   - `editor.delete_lines` 将光标置于第 `0` 列，标准 Vim 默认落在第一个非空白字符（`^`）。
4. **粘贴（`p`/`P`）与无独立寄存器问题**：
   - 所有 `d` / `x` / `c` / `y` 直接覆盖系统剪贴板（`copy_where_pasted`），没有无名寄存器 `""` 与 yank 寄存器 `"0` 之分，`yy` 后顺手 `dd` 或 `x` 就会冲掉刚复制的内容。
   - 行级/字符级仅靠末尾是否有 `\n` 推测；行级粘贴多行后光标停在末尾而非标准 Vim 的「粘贴首行第一个非空白字符」。
5. **`u` / `Ctrl+r` 不支持 count**：
   - `3u` / `2Ctrl+r` 会清空并忽略 count。
6. **宏寄存器语义差异**：
   - `qA` 在标准 Vim 中表示向寄存器 `a` 追加录制，`0-9` 为只读；croft 将 `a-zA-Z0-9` 全部视为平铺独立可写寄存器。

#### 4) 搜索（`/` `?` `n` `N`）与命令行差异
1. **`/` + `Enter` 空搜索不会重复上次搜索**（`src/vim.rs:476` 直接无操作）。
2. **无增量搜索（`incsearch`）**：输入过程中不实时跳转高亮。
3. **命令行编辑与历史缺失**：`:` / `/` / `?` 仅支持末尾追加与 `Backspace`（`src/vim.rs:459-509`），不支持 `←`/`→`/`Home`/`End`/`Ctrl+w`/`Ctrl+u` 编辑，不支持 `↑`/`↓` 历史记录，不支持 Tab 补全。
4. **无 `:noh` / `:nohlsearch`** 清除搜索高亮（目前只能关闭 Vim 模式或在查找条操作）。
5. **无搜索选项与偏移**：不支持 `ignorecase`/`smartcase` 配置，不支持 `/foo/e` 等偏移量；正则翻译器不支持 `\zs`/`\ze`、`\_s`、反向引用 `\1` 和零宽断言（受限于 Rust `regex` crate）。

#### 5) `Ctrl+` 高频键被宿主拦截冲突汇总

由于 `handle_key_inner`（`key_input.rs`）和 `handle_editor_key`（`editor_input.rs`）在 `self.vim.on_key(key)` **之前**拦截了大量 `Ctrl+` 快捷键（部分在 `PassThrough` 后落到 Emacs/VSCode 快捷键），导致以下标准 Vim 快捷键完全不可用或行为错乱：

| 按键 | 标准 Vim 语义 | croft 当前实际行为 | 拦截位置 |
|---|---|---|---|
| `Ctrl+d` | 向下翻半页 | 选择下一个匹配项（多光标） | `editor_input.rs:538`（Vim 之前） |
| `Ctrl+u` | 向上翻半页 | 删至行首（`kill_to_bol`） | `editor_input.rs:1033`（PassThrough 后） |
| `Ctrl+f` | 向下翻整页 | 打开文件内查找条 | `editor_input.rs`（Vim 之前） |
| `Ctrl+b` | 向上翻整页 | 切换主侧边栏 | `key_input.rs:1684`（全局，Vim 之前） |
| `Ctrl+w` | 窗口命令前缀（`h/j/k/l/v/s/q`） | **直接关闭当前标签页** | `editor_input.rs:948`（Vim 之前） |
| `Ctrl+v` | 进入列块可视模式（Visual Block） | 粘贴剪贴板 | `editor_input.rs:1065`（PassThrough 后） |
| `Ctrl+q` | Visual Block 替代键 | 全局退出 croft | `key_input.rs:1689`（全局，Vim 之前） |
| `Ctrl+o` | 跳回上一个跳转点（Jump List） | 下方开新行 | `editor_input.rs:1044`（PassThrough 后） |
| `Ctrl+i` | 跳到下一个跳转点（与 Tab 区分需 CSI-u） | Tab 缩进/补全 | `editor_input.rs:1239`（PassThrough 后） |
| `Ctrl+e` | 视口向下滚一行 | 跳到行尾 | `editor_input.rs:1024`（PassThrough 后） |
| `Ctrl+y` | 视口向上滚一行 | （无 / 忽略） | PassThrough |
| `Ctrl+a` | 光标处数字加 1 | 跳到行首（`home_line`） | `editor_input.rs:1019`（PassThrough 后） |
| `Ctrl+x` | 光标处数字减 1 | 剪切选区 | `editor_input.rs:1061`（PassThrough 后） |
| `Ctrl+c` | 退出当前模式/取消挂起命令 | 复制选区 | `editor_input.rs:1057`（PassThrough 后） |
| `Ctrl+]` | 跳转到符号定义 / Tag 跳转 | （无 / 忽略；注：`legacy_ctrl_punct` 已兼容旧终端 `0x1d` → `Ctrl+]`，且编辑器无冲突） | PassThrough（未在 `vim.rs` 处理） |
| `Ctrl+t` | 标签栈返回（配对 `Ctrl+]`） / Insert 缩进 | 交换光标两侧字符 | `editor_input.rs:672`（Vim 之前） |
| `Ctrl+^` / `Ctrl+6` | 切换到上一个交替文件（Alternate File） | 切换到第 6 个 Tab（`jump_to_tab_index`） | `editor_input.rs:1094`（PassThrough 后，`key_input.rs:3720` 未消费 `0x1E`） |
| `Ctrl+g` | 显示当前文件路径、行号、总行数与百分比 | （无 / 忽略） | PassThrough（未在 `vim.rs` 处理） |
| `Ctrl+l` | 重绘界面 / 清除搜索高亮（Neovim 标配） | （无 / 忽略） | PassThrough（未在 `vim.rs` 处理） |
| `Ctrl+h` / `<BS>` | 左移一格（同 `h`） | **在 Normal 模式下直接退格删字** | `editor_input.rs:1223`（PassThrough 后） |
| `Ctrl+m` / `<CR>` | 下移至下一行首个非空白字符 | **在 Normal 模式下直接插入换行** | `editor_input.rs:1235`（PassThrough 后） |
| `Ctrl+n` | 下移一行（同 `j`；Insert 下补全） | （无 / 忽略；`key_input.rs:1523` 已避让但 `vim.rs` 未处理） | PassThrough |
| `Ctrl+j` | 下移一行（同 `j`） | 切换底部终端面板 | `key_input.rs:1530`（全局，Vim 之前） |
| `Ctrl+p` | 上移一行 / Insert 补全 | 打开 Quick Open | `key_input.rs:1442`（全局，Vim 之前） |
| `Ctrl+z` | 挂起进程（经典 Vim） | 触发撤销（`is_editor_undo_key`） | `editor_input.rs:1078`（PassThrough 后） |

> 注：目前仅有 `Ctrl+r`（Normal 重做）、`Ctrl+k`（避让 `Cmd+K` leader）和 `Ctrl+n`（避让新建无标题文件）对 Vim 模式做了特殊处理。

---

### 1.2 尚未实现的标准 Vim 功能清单（按优先级）

表中「**可复用现有原语**」列出了 croft `Editor`/`App` **已经实现好**的底层方法，接入成本极低：

#### P0：高频刚需（日常使用感知最强烈）

| 分类 | 缺失功能 | 说明 | croft 可复用现有原语 |
|---|---|---|---|
| 重复操作 | `.`（Repeat） | 重复上一次修改（含 count） | 需记录上次 `VimAction` + Insert 输入序列 |
| 快捷编辑 | `D` / `C` / `Y` / `S` / `s` / `X` | `d$` / `c$` / `yy`(或`y$`) / `cc` / `cl` / `dh` | 直接复用现有 `Operate` / `DeleteChar` |
| 字符替换 | `r{char}`、`R`（Replace 模式） | 单字符替换（支持 count）、覆盖输入模式 | `R` 可直接复用 `editor.toggle_overwrite_mode()` |
| 行合并 | `J` / `gJ` | 合并当前行与下一行（支持 count） | `editor.join_lines()`（`line_commands.rs:509`） |
| 缩进操作 | `>>` / `<<`、`>`/`<` + motion、Visual `>`/`<` | 当前显式报错不支持 | `editor.indent_lines()` / `dedent_lines()`（`line_commands.rs:748,784`） |
| 大小写切换 | `~`、`gu` / `gU` / `g~`（含 `guu`/`gUU`、Visual `u`/`U`） | 切换/转小写/转大写 | `editor.transform_selection_case()` |
| 括号匹配 | `%`（含 `d%`/`y%`/`c%`/`v%`）及 `{N}%`（跳至文件 `N%` 处） | 跳转到匹配括号 / 按百分比跳行 | `editor.jump_to_matching_bracket()`（`brackets.rs:257`） |
| 大词与词尾 | `W` / `B` / `E` / `ge` / `gE` | 按空白分隔的 WORD 移动与反向词尾 | 扩展 `vim_word_*` 逻辑 |
| 段落/句子/视口 | `{` / `}`、`(` / `)`、`H` / `M` / `L`、`_`、`g_`、`{N}\|`、`+` / `-` / `<CR>` / `<Space>` / `<BS>` | 段落/句子跳转、屏幕顶/中/底、行首/尾非空白、指定列号 `{N}\|` | `editor.scroll` + `editor.page_size()` |
| 翻页与滚屏 | `Ctrl+d`/`Ctrl+u`、`Ctrl+f`/`Ctrl+b`、`Ctrl+e`/`Ctrl+y`、`zz`/`zt`/`zb` | 半页/整页/单行滚屏、视口居中/置顶/置底 | `page_up_one_screen` / `page_down_one_screen` / `scroll_up` / `scroll_down` / `goto_line_centered` |
| 词搜索 | `*` / `#` / `g*` / `g#` | 向前/向后搜索光标下完整单词 | `editor.word_string_at()` + `vim_search()` |
| 文本对象 | `iW`/`aW`、`i"`/`a"`、`i'`/`a'`、`i\``/`a\``、`i(`/`)`/`ib`、`i[`/`]`、`i{`/`}`/`iB`、`i<`/`>`、`ip`/`ap`、`is`/`as`、`it`/`at` | 并支持在 Visual 模式下选区（如 `vi"`、`di(`、`ci{`） | 可复用括号匹配与扫描辅助 |

#### P1：进阶高频与现代编辑器标配

| 分类 | 缺失功能 | 说明 | croft 可复用现有原语 |
|---|---|---|---|
| 列块可视 | `Ctrl+v`（Visual Block） | 列选择、`I`/`A` 多行插入、`d`/`y`/`c`/`r` | `editor.column_select()` + 多光标编辑 |
| 寄存器系统 | `"{reg}`（`""` `"0` `"1-9` `"a-z` `"A-Z` `"+` `"*` `"_`） | 隔离删除与复制、支持黑洞寄存器 `"_d`、命名寄存器 | 新增 `VimRegisters` 结构体 |
| 折叠操作 | `za` / `zc` / `zo` / `zC` / `zO` / `zM` / `zR` | 折叠/展开代码块 | `Command::ToggleFold` / `FoldAll` / `UnfoldAll` / `FoldRecursively` / `UnfoldRecursively` |
| 注释操作 | `gcc` / `gc{motion}` / Visual `gc` | Neovim 0.10+ / VSCodeVim 标配 | `editor.toggle_line_comment()` |
| 跳转列表与定义 | `Ctrl+]`（跳定义）、`Ctrl+t`（返回）、`Ctrl+o` / `Ctrl+i`（跳转历史后退/前进）、`Ctrl+^`/`Ctrl+6`（切换交替文件）、`g;` / `g,` | 除桥接 LSP 定义跳转外，需将 Vim 大跳转（`gg`/`G`/`{n}G`/`/`/`?`/`*`/`#`/`%`/`{`/`}`/`'`）也写入 `self.nav` 跳转栈 | `request_definition_at_cursor()` / `app.nav_back()` / `nav_forward()` / `goto_last_edit_location()` |
| LSP 与常用跳转 | `gd` / `gD`（定义）、`gr`（引用）、`K`（Hover）、`gx`（打开光标下链接）、`gf` / `gF`（打开光标下文件/行号） | 现代 Vim/IDE 必备（与 `Ctrl+]` 互补） | `request_definition_at_cursor()` / `request_references_at_cursor()` / `show_hover` / `open_link` |
| `[` / `]` 前缀跳转 | `[[` / `]]` / `[]` / `][`、`[(` / `])` / `[{` / `]}`、`[d` / `]d`（上下诊断）、`[c` / `]c`（上下 Git 变更）、`[p` / `]p`（按缩进粘贴） | 结构块/未闭合括号/诊断/Hunk 导航 | `previous_problem` / `next_problem`、`previous_change` / `next_change` 均已有 Command |
| 数字增减 | `Ctrl+a` / `Ctrl+x`（含 Visual `g Ctrl+a`） | 增减光标处数字 | `editor.bump_number()`（本身已按 Vim 规则实现！） |
| 标记（Marks） | `m{a-zA-Z}`、`'{mark}`、`` `{mark} ``、`''` / `` `` `` / `'.` / `'^` / `'<` / `'>` | 文件内/跨文件书签跳转 | 可参考或扩展现有 `bookmarks` |
| 窗口与 Tab | `Ctrl+w h/j/k/l/w/W/p/v/s/q/c/o/=/+/-/</>`、`gt` / `gT` / `{n}gt` | 分屏焦点切换、新建/关闭其他分屏、调整大小、切 Tab | `focus_editor_group` / `split_editor*` / `editor.select()` |
| Ex 范围与命令 | `[range]`（`%`、`1,10`、`.,$`、`'<,'>`）配合 `:s`/`:d`/`:y`（如 `:%y+`）/`:m`/`:t`/`:g`/`:v`/`:norm`、`:noh`、`:w <file>`、`:wa`、`:wqa`/`:xa`、`:e`/`:e!`、`:enew`、`:bd`/`:bn`/`:bp`/`:b#`、`:vs[plit]`/`:sp[lit]`（含 `:vsp`、`:spl` 等缩写）/`:only`、`:sort`、`:set`、`:reg`/`:marks`/`:jumps` | 批量替换、全局过滤、范围执行 Normal 命令、全选复制、重载、分屏、排序 | `save_as` / `revert_file` / `save_all` / `new_untitled_file` / `split_editor*` / `sort_lines` |
| 常用 `g` / `z` 前缀 | `gj`/`gk`/`g0`/`g^`/`g$`/`gm`、`gv`、`gi`、`ga`/`g8`、`gp`/`gP`（粘贴后光标置末尾）、`&`/`g&`（重复上次 `:s`）、`g<C-g>`、`Ctrl+g`、`Ctrl+l`、`@:`（重复上次 Ex 命令）、`zh`/`zl`/`zH`/`zL`/`zs`/`ze`（水平滚动） | 软换行移动、重选选区、信息回显、水平滚屏 | `wrap_move_vertical` / `scroll_left_by` / `scroll_right_by` |

#### P2：生态与深度体验增强

- **Insert 模式快捷键**：`Ctrl+w`（删前词）、`Ctrl+u`（删至行首）、`Ctrl+h`（退格）、`Ctrl+o`（执行单条 Normal 命令回 Insert）、`Ctrl+r {reg}`（插入寄存器）、`Ctrl+t`/`Ctrl+d`（增减缩进）、`Ctrl+a`/`Ctrl+@`（重插上次输入）、`Ctrl+y`/`Ctrl+e`（抄录上下行字符）、`Ctrl+v`（字面量输入）、`Ctrl+n`/`Ctrl+p`（词补全）。
- **Operator-Pending 强制作用模式**：`v` / `V` / `Ctrl+v` 强制切换字符/行/块语义（如 `dvj`、`dVw`）。
- **Visual 模式扩展**：`r{char}`（整块填充字符）、`o`/`O` 切换选区端点、`J`/`gJ` 合并选中行、`I`/`A` 多行首尾插入、`:` 自动带入 `'<,'>`、`*`/`#` 搜索选中文本、`gn`/`gN` 选中下/上一个搜索匹配。
- **格式化与外部过滤**：`==` / `={motion}` / Visual `=`（对接 LSP `format_selection` / `format_document`）、`gq`/`gw`（文本折行格式化）、`!` / `!!`（外部命令过滤行）。
- **其他单键与快捷退出**：`ZZ`（保存并关闭）、`ZQ`（放弃修改并关闭）、`U`（恢复当前行）、`Q`（重放宏）。
- **Surround 扩展（VSCodeVim 内置）**：`ys{motion}{char}`、`cs{old}{new}`、`ds{char}`、Visual `S{char}`。

---

## 二、Keymaps 现状分析：哪些 Vim 操作目前无法映射

梳理 `src/keymap.rs`、`src/app/key_input.rs` 和 `src/command_registry.rs` 后，当前 keymaps 系统存在 **6 个结构性限制**，导致绝大多数 Vim 习惯映射都无法配置：

### 2.1 当前架构的 6 大限制

1. **禁止绑定无修饰键与 Shift 单键（`is_rebindable_chord` 门控）**：
   - `src/app/key_input.rs:3229`：`is_rebindable_chord` 仅放行 `KeyCode::F(_)` 或包含 `CONTROL | ALT | SUPER` 的按键。
   - 因此所有普通字母/符号键（`H`、`L`、`U`、`;`、`j`、`Space`）甚至**无修饰的 `PageUp` / `PageDown` / `Home` / `End` / `Tab` / `Enter` / `Esc`**，在 `keybindings.json` 中即使能解析，运行时也**完全不会触发**。
2. **不支持多键序列（Multi-key sequences / Leader）**：
   - `Chord::parse`（`src/keymap.rs:190`）仅支持单个 `+` 分隔组合键，不支持 `j k`、`<leader> w`、`g d`、`[ d` 等多键序列。
3. **`when` 上下文不支持 Vim 模式**：
   - `src/keymap.rs:742` 中键盘快捷键的 `when` 仅接受 `"editor"` 或 `"file_tree"`（直接借用 `MouseContext`），无法区分「是否启用 Vim」以及「`Normal` / `Insert` / `Visual` / `VisualLine` / `VisualBlock` / `OperatorPending` / `Command` / `Search`」。
   - 且用户 `keymap` 在 `handle_key_inner:1267` 先于 Vim 执行，无法让同一个键在 Insert 模式和 Normal 模式具有不同含义。
4. **只能映射到静态 `Command` id，无法映射为 Vim 操作/按键序列**：
   - `src/keymap.rs:668` 强绑定 `Command::from_id(&row.command)`。
   - 当前 `src/command_registry.rs` 中与 Vim 相关的命令**仅有 1 个**（`toggle_vim_mode`），没有任何 Vim 内部动作、模式切换、或「喂入 Vim 按键序列」的目标类型。
5. **基础导航与翻页操作未注册为 `Command`**：
   - `PageUp` / `PageDown` 目前硬编码在 `editor_input.rs:1196,1217`，`command_registry.rs` 中**只有 `column_select_page_up` / `column_select_page_down`**，没有 `page_up` / `page_down`！
   - 同样未注册为 `Command` 的基础操作还有：半页滚动、单行滚屏、视口居中/置顶/置底、基础光标上下左右/行首/行尾/词移动、缩进/反缩进（`indent_lines`/`dedent_lines`）、基础 `copy`/`cut`/`paste`、`find_in_file` 等。
6. **无冲突快捷键接管/反绑机制**：
   - 没有类似 VS Code `-command` 或 VSCodeVim `vim.handleKeys` 的机制，用户无法按需将 `Ctrl+d`/`Ctrl+f`/`Ctrl+b`/`Ctrl+w`/`Ctrl+u` 等内置快捷键让渡给 Vim 或改绑。

### 2.2 当前无法映射的典型场景对照表

| 用户想配置的典型映射 | 示例 | 当前能否映射 | 阻塞原因 |
|---|---|---|---|
| Insert 模式连击退出 | `jk` / `jj` → `<Esc>` | ❌ 不可 | 不支持多键序列 + 禁止无修饰键 + 无 `vim_insert` 上下文 + 目标无 Vim 按键 |
| 任意键映射为 Vim 操作 | `H` → `^`、`L` → `$`、`Y` → `y$`、`U` → `<C-r>` | ❌ 不可 | 禁止无修饰/Shift 单键 + 无 `vim_normal` 上下文 + 目标无 Vim 按键 |
| 组合键映射为 Vim 复合操作 | `Ctrl+d` → `<C-d>zz`、`Alt+j` → `5j`、`Ctrl+p` → `"_dP` | ❌ 不可 | 目标无法填 Vim 按键序列（且 `Ctrl+d`/`Ctrl+p` 在 Vim 前被硬编码拦截） |
| Leader 键映射到 croft 命令 | `<Space>w` → `save_file`、`<Space>f` → `quick_open` | ❌ 不可 | 无 `<leader>` / 多键序列 + 禁止无修饰键 + 无 `vim_normal` 上下文 |
| Vim 风格导航映射到 LSP | `gd` → `go_to_definition`、`[d` → `previous_problem` | ❌ 不可 | 无多键序列 + 禁止无修饰键 + 无 `vim_normal` 上下文 |
| 把快捷键映射到翻页 | `Ctrl+f` / `Alt+j` → `page_down`、`Ctrl+b` / `Alt+k` → `page_up` | ❌ 不可 | **`page_down` / `page_up` 未注册为 Command** |
| 把 `PageDown`/`PageUp` 改绑 | `PageDown` → `half_page_down` 或自定义动作 | ❌ 不可 | 无修饰 `PageDown`/`PageUp` 被 `is_rebindable_chord` 拦截 + 无对应 Command |
| 仅在 Normal 模式覆写 `Ctrl+r` / `Ctrl+u` | `Ctrl+u` 在 Normal 翻半页、Insert 删行首 | ❌ 不可 | `when` 不支持区分 `vim_normal` / `vim_insert` |
| 控制 `Ctrl+c`/`Ctrl+v`/`Ctrl+w` 归 IDE 还是 Vim | `vim.handleKeys` 精细开关 | ❌ 不可 | 宿主快捷键硬编码在 Vim 之前/之后，无可配置开关 |

---

## 三、核心优化设计方案

### 3.1 将 `PageUp` / `PageDown` 及滚动导航注册为 `Command`

#### 1) 新增 Command 清单（`src/command_registry.rs` & `src/app/commands.rs`）

| Variant | `id` | `title` | 默认 `hint` | 对应行为 |
|---|---|---|---|---|
| `PageUp` | `page_up` | `Editor: Page Up` | `PageUp` | 向上翻一屏（支持多视图与 Vim 模式协同） |
| `PageDown` | `page_down` | `Editor: Page Down` | `PageDown` | 向下翻一屏（支持多视图与 Vim 模式协同） |
| `PageUpSelect` | `page_up_select` | `Editor: Page Up Select` | `Shift+PageUp` | 向上翻一屏并扩展选区 |
| `PageDownSelect` | `page_down_select` | `Editor: Page Down Select` | `Shift+PageDown` | 向下翻一屏并扩展选区 |
| `HalfPageUp` | `half_page_up` | `Editor: Half Page Up` | `""` | 向上翻半屏（服务 Vim `Ctrl+u` 及自由映射） |
| `HalfPageDown` | `half_page_down` | `Editor: Half Page Down` | `""` | 向下翻半屏（服务 Vim `Ctrl+d` 及自由映射） |
| `ScrollLineUp` | `scroll_line_up` | `Editor: Scroll Line Up` | `""` | 视口上滚一行（服务 Vim `Ctrl+y`） |
| `ScrollLineDown` | `scroll_line_down` | `Editor: Scroll Line Down` | `""` | 视口下滚一行（服务 Vim `Ctrl+e`） |
| `RevealCursorCenter` | `reveal_cursor_center` | `Editor: Center Cursor in View` | `""` | 光标所在行居中（服务 Vim `zz`） |
| `RevealCursorTop` | `reveal_cursor_top` | `Editor: Scroll Cursor to Top` | `""` | 光标所在行置顶（服务 Vim `zt`） |
| `RevealCursorBottom` | `reveal_cursor_bottom` | `Editor: Scroll Cursor to Bottom` | `""` | 光标所在行置底（服务 Vim `zb`） |
| `IndentLines` | `indent_lines` | `Editor: Indent Line` | `""` | 增加缩进（补齐已有原语） |
| `DedentLines` | `dedent_lines` | `Editor: Outdent Line` | `Shift+Tab` | 减少缩进（补齐已有原语） |

> 同步检查：如希望用户用 `keybindings.json` 映射更多高频动作，还可按需将 `copy`/`cut`/`paste`/`find_in_file` 也注册为标准 `Command`。

#### 2) `PageUp` / `PageDown` 执行语义与 Vim 协同

1. **Editor 普通文本**：
   - `page_up` / `page_down` 调用 `self.editor.page_up_one_screen()` / `page_down_one_screen()` 并 `ensure_cursor_col_visible()`。
   - **当 `self.vim.enabled` 时**：
     - `Normal` 模式：不清空未涉及的寄存器状态，翻页后调用 `self.vim_clamp_normal_col()`，确保光标不越过行尾最后一个 grapheme。
     - `Visual` / `VisualLine` 模式：**不清空选区**，翻页后调用 `self.vim_sync_visual_selection()` 将可视选区自然扩展到新光标行！
     - `Insert` 模式：普通翻页并保持 Insert 模式。
   - **当开启 `multi_cursor_persist` 且处于非 Vim Normal/Visual 时**：复用 `CaretMotion::PageUp/PageDown`。
2. **Editor 特殊视图兼容**：
   - 当活动标签为 Diff、Markdown Preview、Rendered Log、PDF、Hex、Sheet、SARIF、Archive 时，`page_up` / `page_down` 自动分派到各视图的翻页逻辑，这样用户把 `Ctrl+f`/`Ctrl+b` 或 `Alt+j`/`Alt+k` 映射到 `page_down`/`page_up` 后，在所有标签页都能一致工作。
3. **非 Editor 焦点面板（未加 `when: "editor"` 时）**：
   - 焦点在 Explorer / Search / Output / Problems / Extensions / Remote 等面板时，调用对应面板的翻页方法；若绑定了 `"when": "editor"` 则仅在编辑器触发。
4. **半页翻页原语（`Editor::half_page_up` / `half_page_down`）**：
   - 步长取 `(self.page_size() / 2).max(1)`，同时移动 `scroll` 与 `cursor_row`（同时兼容 `wrap_enabled()` 软换行路径），落点在非空白或保持 `vertical_goal`（与 Vim `Ctrl+d`/`Ctrl+u` 一致）。
5. **允许重绑无修饰导航键**：
   - `is_rebindable_chord`（或分层校验）允许用户在 `keybindings.json` 中显式绑定 `PageUp` / `PageDown` / `Home` / `End`（它们永远不是普通字符输入，不会破坏打字），从而既能「把别的键映射为 `page_down`」，也能「把 `PageDown` 键改绑为其他命令或 Vim 操作」。
6. **VS Code 导入兼容（`src/import_vscode.rs`）**：
   - 增加 `cursorPageUp` → `page_up`、`cursorPageDown` → `page_down`、`cursorPageUpSelect` → `page_up_select`、`cursorPageDownSelect` → `page_down_select` 的自动导入映射。

---

### 3.2 类 VSCodeVim 的 Key → Vim 操作映射系统设计

核心目标：**既支持在 `keybindings.json` 中把任意键/键序列映射为 Vim 操作或 croft Command，也支持 VSCodeVim 风格的分模式映射配置**，二者在底层共享同一套 **Vim Remap Engine**。

#### 1) 面向用户的两种配置方式（共享同一底层引擎）

**方式 A：`keybindings.json` 扩展（推荐主入口，与 croft 现有热重载体系无缝融合）**

扩展 `Binding` 结构（完全向后兼容现有 `keybindings.json`）：

```jsonc
[
  // 1. 任意快捷键映射到新增的 page_up / page_down 命令
  { "key": "alt+j",  "command": "page_down", "when": "editor" },
  { "key": "alt+k",  "command": "page_up",   "when": "editor" },
  { "key": "ctrl+d", "command": "half_page_down", "when": "vim_normal || vim_visual" },
  { "key": "ctrl+u", "command": "half_page_up",   "when": "vim_normal || vim_visual" },

  // 2. 映射到 Vim 按键序列（简写 "vim" 字段，默认非递归 noremap）
  { "key": "j k",    "vim": "<Esc>",      "when": "vim_insert" },
  { "key": "H",      "vim": "^",          "when": "vim_normal || vim_visual" },
  { "key": "L",      "vim": "$",          "when": "vim_normal || vim_visual" },
  { "key": "Y",      "vim": "y$",         "when": "vim_normal" },
  { "key": "ctrl+d", "vim": "<C-d>zz",    "when": "vim_normal" },
  { "key": "ctrl+u", "vim": "<C-u>zz",    "when": "vim_normal" },
  { "key": "space p","vim": "\"_dP",      "when": "vim_visual" },

  // 3. 如需递归映射，显式设置 "recursive": true
  { "key": "Q",      "vim": "H", "recursive": true, "when": "vim_normal" },

  // 4. Vim 模式下的多键/Leader 序列映射到 croft 内置 Command
  { "key": "<leader> w",   "command": "save_file",         "when": "vim_normal" },
  { "key": "<leader> f",   "command": "quick_open",        "when": "vim_normal" },
  { "key": "<leader> r n", "command": "rename_symbol",     "when": "vim_normal" },
  { "key": "g d",          "command": "go_to_definition",  "when": "vim_normal" },
  { "key": "[ d",          "command": "previous_problem",  "when": "vim_normal" },
  { "key": "] d",          "command": "next_problem",      "when": "vim_normal" },

  // 5. 兼容 VS Code / VSCodeVim 的 command + args 写法（方便老用户迁移）
  {
    "key": "ctrl+j",
    "command": "vim.remap",
    "args": { "after": ["5", "j"] },
    "when": "vim_normal"
  },

  // 6. 混合编排：先执行 Vim 操作，再执行 croft Command（或反之）
  {
    "key": "<leader> s",
    "vim": "<Esc>",
    "command": "save_file",
    "when": "vim_insert"
  }
]
```

**方式 B：`config.json` 中的 Vim 专属设置（对齐 VSCodeVim 迁移体验）**

```jsonc
{
  "vim_mode": true,
  "vim": {
    "leader": " ",            // Leader 键，默认 "\\"
    "timeoutlen": 500,        // 多键序列等待超时（ms），默认 500
    "use_system_clipboard": true,
    "handle_keys": {          // 精细控制冲突 Ctrl 键归 Vim 还是归 croft IDE
      "<C-d>": true,
      "<C-u>": true,
      "<C-f>": true,
      "<C-b>": true,
      "<C-w>": true,
      "<C-v>": true,
      "<C-c>": false,         // false = 保持 croft 默认（复制）
      "<C-p>": false          // false = 保持 croft 默认（Quick Open）
    },
    // 可选：兼容 VSCodeVim 风格的模式映射数组（加载时编译进同一 Remap Engine）
    "normal_mode_key_bindings_non_recursive": [
      { "before": ["<leader>", "w"], "commands": ["save_file"] },
      { "before": ["H"], "after": ["^"] },
      { "before": ["L"], "after": ["$"] }
    ],
    "insert_mode_key_bindings_non_recursive": [
      { "before": ["j", "k"], "after": ["<Esc>"] }
    ],
    "visual_mode_key_bindings_non_recursive": [
      { "before": ["H"], "after": ["^"] },
      { "before": ["L"], "after": ["$"] }
    ],
    "operator_pending_mode_key_bindings_non_recursive": [
      { "before": ["H"], "after": ["^"] },
      { "before": ["L"], "after": ["$"] }
    ]
  }
}
```

> 优先级约定：`keybindings.json` 热重载即刻生效，且优先级高于 `config.json` 中的同模式同键序列；`croft import-vscode` 后续可直接将 VS Code `settings.json` 中的 `vim.*ModeKeyBindings*`、`vim.leader`、`vim.handleKeys` 导入。

#### 2) `when` 上下文扩展

将 `keymap.rs` 中键盘绑定的 `when` 从 `MouseContext` 独立为 `KeyWhen` 表达式模型：

| 条件原子 | 含义 | VS Code 对等名（导入兼容） |
|---|---|---|
| `editor` | 焦点在编辑器 | `editorTextFocus` / `editorFocus` |
| `file_tree` | 焦点在 Explorer 文件树 | `filesExplorerFocus` |
| `vim` | `vim.enabled && focus == Pane::Editor` | `vim.active` |
| `vim_normal` | Vim Normal 模式（无 pending op） | `vim.mode == 'Normal'` |
| `vim_insert` | Vim Insert 模式 | `vim.mode == 'Insert'` |
| `vim_visual` | Vim 字符可视模式 | `vim.mode == 'Visual'` |
| `vim_visual_line` | Vim 行可视模式 | `vim.mode == 'VisualLine'` |
| `vim_visual_block` | Vim 块可视模式（实现后） | `vim.mode == 'VisualBlock'` |
| `vim_any_visual` | 任一 Visual 模式 | — |
| `vim_operator_pending` | 等待操作符目标（如按下 `d`/`c`/`y` 后） | `vim.mode == 'OperatorPending'` |
| `vim_command` | `:` 命令行模式 | `vim.mode == 'CommandlineInProgress'` |
| `vim_search` | `/` `?` 搜索模式 | `vim.mode == 'SearchInProgressMode'` |

- 支持 `!`（非）、`&&`（与）、`||`（或）基础布尔组合（如 `"vim_normal || vim_any_visual"`、`"editor && !vim_insert"`）。
- **安全门控规则**：
  - 无修饰单字母/符号键（如 `H`、`L`、`j k`、`<leader> w`）**仅允许**在明确限定了 Vim 上下文（包含 `vim_*` 或来自 `vim.*_mode_key_bindings*`）的规则中生效，不会影响非 Vim 模式下的普通文本输入！
  - `PageUp` / `PageDown` / `Home` / `End` / `F1`–`F24` 及带 `Ctrl`/`Alt`/`Cmd` 的组合键在普通 `editor` / 全局上下文中也允许重绑。

#### 3) Vim Key Notation 解析规范

统一一套按键序列化/反序列化语法，支持写在 `key`、`vim`、以及 `before`/`after` 中：

- 普通字符：`a`–`z`、`A`–`Z`（保留大小写区分，不再强制 fold 成小写后丢弃原意！注意 `Chord::normalize` 原本会折成小写+SHIFT，需确保 `<S-h>` 与 `H` 等价且不会和 `h` 混淆）、数字与标点 `^` `$` `"` `_` `[` `]` 等。
- 尖括号特殊键（大小写不敏感）：
  - `<Esc>`, `<CR>` / `<Enter>`, `<Tab>`, `<S-Tab>`, `<BS>` / `<Backspace>`, `<Del>` / `<Delete>`, `<Space>`, `<Leader>`
  - `<Up>`, `<Down>`, `<Left>`, `<Right>`, `<PageUp>` / `<PgUp>`, `<PageDown>` / `<PgDn>`, `<Home>`, `<End>`, `<Insert>`, `<F1>`–`<F24>`
  - 修饰组合：`<C-x>`（Ctrl）、`<A-x>` / `<M-x>`（Alt/Opt）、`<S-x>`（Shift）、`<D-x>` / `<Cmd-x>`（Super/Cmd）、`<C-S-x>` 等多修饰叠加。
- `key` 字段中的空格分隔序列（如 `"j k"`、`"<leader> r n"`、`"g d"`）与 `vim` 字符串流（如 `"<C-d>zz"`、`":w<CR>"`、`'"_dP'`）均解析为 `Vec<VimKey>`。

#### 4) Vim Remap Engine 核心架构（建议新建 `src/vim_remap.rs`）

1. **数据结构**：
   - 按模式分桶存储（`Normal`, `Insert`, `Visual`, `VisualLine`, `VisualBlock`, `OperatorPending`, `Command`, `Search`），每桶维护一棵前缀树（`TrieNode`）：
     ```rust
     enum RemapTarget {
         VimKeys { keys: Vec<KeyEvent>, recursive: bool },
         Command(Command),
         Mixed { steps: Vec<RemapStep> }, // 顺序执行 VimKeys / Command
     }
     ```
   - 运行时缓冲状态（挂在 `App` 或 `VimState` 上）：
     - `pending_keys: Vec<KeyEvent>`：当前已命中前缀、等待后续键确认的缓冲队列。
     - `pending_since: Option<Instant>`：首键按下时间，用于 `timeoutlen` 过期判定。
     - `exact_candidate: Option<RemapTarget>`：当已匹配到某个叶节点、但同时还存在更长前缀（如同时绑定了 `<leader>f` 和 `<leader>fg`）时暂存候选目标，超时或遇到不匹配后继键时立即触发该候选。
     - `remap_depth: usize`：递归深度计数器（上限 `MAX_REMAP_DEPTH = 100`，防止 `recursive: true` 死循环）。
2. **匹配与回退算法（状态机）**：
   - 收到按键 `k`：
     - 将 `k` 拼入 `pending_keys`，在当前模式的 Trie 中查找：
       - **精确命中且无子节点** → 清空缓冲，立即执行 `RemapTarget`（零延迟！如绑定了 `H -> ^`，按 `H` 立刻触发，不等超时）。
       - **存在子节点（无论当前是否也是叶节点）** → 暂存 `pending_keys`（若有叶节点则记为 `exact_candidate`），刷新 `pending_since = Some(Instant::now())`，返回 `Consumed`（等待下一键）。
       - **不匹配**：
         - 若之前已有 `exact_candidate` → 先执行 `exact_candidate`，再把未消费的后缀按键（包括 `k`）重新走正常派发。
         - 若无 `exact_candidate` → 把 `pending_keys`（含刚到的 `k`）按顺序 **flush（原样透传给底层，跳过本层 remap）**。例如 Insert 模式绑了 `jk -> <Esc>`，用户打 `ja`：按 `j` 挂起，按 `a` 不匹配，立即依次把 `j` 和 `a` 输入编辑器，用户几乎无感知。
   - **定时 Tick 过期（集成到主循环，同 `expire_zen_hint` / `cmd_k_leader`）**：
     - 当 `pending_since.elapsed() >= timeoutlen`：
       - 若有 `exact_candidate` → 执行该候选；
       - 否则 → 把 `pending_keys` 全部 flush 给底层（如 Insert 模式下只按了 `j` 停顿 500ms，自动把 `j` 输入缓冲区）。
3. **与 Macro 录制/回放的协同**：
   - 宏录制（`record_macro_key`）记录用户原始按键；回放宏时走正常派发即可复现映射（或在回放展开的 remap 目标内部禁用二次录制，避免录出重复键）。
4. **与 Vim `count` 的协同**：
   - Normal/Visual 模式下，若用户在映射前输入了 count（如 `3H` 或 `5<C-j>`），先检查是否处于无 pending count 状态还是保留 count 给展开后的 Vim 动作；对于 `5j` 类的 `after` 映射，遵循标准 Vim 行为（count 传递给后续动作，或由状态机自然衔接）。

#### 5) 按键路由优先级（Dispatch Pipeline）重构

当 `self.focus == Pane::Editor && self.vim.enabled` 时，建议将 `handle_key_inner` + `handle_editor_key` 的派发顺序整理为清晰的 8 层：

```text
1. 模态弹窗 / 确认框 / 命令面板 / 补全弹窗 / 参数提示（最高优先级，不变）
2. 全局开关 Cmd+E（toggle_vim_mode，确保任何时刻可退出 Vim 模式）
3. Vim 模式感知的用户映射层（Remap Engine：匹配 keybindings.json 中带 vim* when 的规则 + config.json 中 vim.*_mode_key_bindings*）
   ├─ 命中叶节点 → 执行 RemapTarget（VimKeys 直接喂入第 7 层 / Command 调用 run_command）
   ├─ 命中前缀   → 挂起缓冲并计时（timeoutlen）
   └─ 未命中     → 继续向下
4. 非 Vim 专属的用户 keybindings.json（when 为空或 when == "editor"，如用户自定义的 Alt+J -> page_down）
5. vim.handle_keys 冲突仲裁：
   - 若该键（如 Ctrl+d / Ctrl+u / Ctrl+f / Ctrl+b / Ctrl+w / Ctrl+v / Ctrl+o / Ctrl+i / Ctrl+] / Ctrl+t / Ctrl+a / Ctrl+x / Ctrl+e / Ctrl+y / Ctrl+c / Ctrl+[）
     在当前 VimMode 下配置为交由 Vim 接管 → 跳过第 6 层，直接进入第 7 层！
   - 否则 → 走第 6 层
6. croft 全局快捷键 & 编辑器内置快捷键（Ctrl+S 保存、Ctrl+P Quick Open、Cmd+K 等）
7. Vim 内置状态机（self.vim.on_key(key) → apply_vim_action）
8. 编辑器默认按键处理（Insert 模式打字、回车、退格、未被 Vim 消费的导航键等）
```

> 关键收益：
> - 第 3 层在全局快捷键之前，保证用户显式配置了 `{ "key": "ctrl+d", "vim": "<C-d>zz", "when": "vim_normal" }` 时**绝对生效**，不会被 `editor_input.rs:538` 的多光标 `Ctrl+d` 抢走。
> - 第 5 层默认策略可兼顾老用户习惯与 Vim 党预期（例如 `Ctrl+d`/`Ctrl+u`/`Ctrl+f`/`Ctrl+b`/`Ctrl+v`/`Ctrl+w` 等在 `vim.handle_keys` 可一键开关，文档给出推荐配置与默认值说明）。

#### 6) 可选暴露的 Vim 原子 Command（便于命令面板与快捷键编辑器直接绑定）

除了通用的 `vim` 按键序列映射，建议在 `command_registry.rs` 补充少量高频 Vim 控制命令：
- `vim_enter_normal_mode`（无论在 Insert/Visual/Command 均退回 Normal，等价 `<Esc>`）
- `vim_clear_search_highlight`（清除 Vim 搜索高亮，等价 `:noh`）
- `vim_remap`（用于 `keybindings.json` 兼容 VSCodeVim 的 `command + args` 风格）

---

### 3.3 其他关键 Vim 机制设计要点

1. **`.`（Repeat）实现思路**：
   - 在 `App` 层记录 `last_vim_change: Option<RecordedVimChange>`：
     - 单步修改（`dd`、`dw`、`x`、`p`、`r{c}`、`J`、`>>`、`~` 等）：保存对应的 `VimAction`（含原始 `count`）。
     - 进入 Insert 的复合修改（`i`/`a`/`o`/`O`/`cw`/`cc`/`ciw`/`s`/`S`/`C` 等）：从进入 Insert 到 `ExitInsert` 期间，收集实际键入的编辑序列（插入字符、退格、回车等），与入口 `VimAction` 打包为一次 `RecordedVimChange`。
   - 执行 `{new_count}.` 时：若提供了 `new_count`，替换原 `count`；在一个 `begin_undo_group()` 内重放该变更，确保重放本身可单次 `u` 撤销。
2. **寄存器系统（`VimRegisters`）**：
   - 维护 `unnamed: RegisterEntry`（`""`）、`yank_zero: RegisterEntry`（`"0`）、`small_delete`（`"-`）、`delete_ring: [RegisterEntry; 9]`（`"1`–`"9`）、`named: HashMap<char, RegisterEntry>`（`"a`–`"z`）。
   - 每条 `RegisterEntry` 显式记录 `{ text: String, kind: RegisterKind::Charwise | Linewise | Blockwise }`，彻底消除当前靠 `\n` 后缀猜测行级粘贴的缺陷。
   - `"+` / `"*` 与系统剪贴板同步；`"_" ` 为黑洞寄存器（删除不污染其他寄存器）；配置 `vim.use_system_clipboard` 为 `true` 时，无名寄存器默认镜像到系统剪贴板（保持 croft 当前开箱即用体验，同时让 `"0` 和 `"_` 依然按标准 Vim 工作）。
3. **动态终端光标形状（DECSCUSR）**：
   - 在渲染帧（`src/app/frame.rs`）中根据焦点与模式追踪 `last_cursor_style`，仅在变化时输出 `crossterm::cursor::SetCursorStyle`：
     - 焦点在编辑器且 `vim.enabled`：
       - `Normal` / `Visual` / `VisualLine` / `VisualBlock`（无 pending op）→ `SteadyBlock`
       - `Normal` 且 `pending_op.is_some()` 或 `Replace` 模式 → `SteadyUnderScore`
       - `Insert` / `Command` / `Search` → `SteadyBar`
     - 其他场景 → 保持默认 `SteadyBar`（退出 croft 时仍恢复 `DefaultUserShape`）。
4. **状态栏 `showcmd` 回显**：
   - 在 `VimState` 新增 `pending_display(&self) -> Option<String>`，格式化当前未完成的 count、register、operator、find、g/z 前缀（例如 `2d`、`di`、`g`、`fa`、`"a`），同时合并显示 Remap Engine 正在等待的 `pending_keys`，在状态栏模式胶囊旁以弱化前景色展示。
5. **跳转列表与定义跳转（`Ctrl+]` / `Ctrl+o` / `Ctrl+i` / `Ctrl+t`）**：
   - `Ctrl+]` 在编辑器内与 croft 无快捷键冲突（`Cmd+]` 仅在终端面板用于切分终端），且 `src/app/key_input.rs:3721` 的 `legacy_ctrl_punct` 已将非 kitty 终端的 `0x1D` 归一为 `Ctrl+]`，可直接映射至 `request_definition_at_cursor()`（与 `go_to_definition` 共用路径，自动压入 `self.nav` 导航历史）。
   - `Ctrl+o` / `Ctrl+i` 直接复用 `self.nav_back()` / `self.nav_forward()`（并在 `vim.handle_keys` 中绕开当前 `editor_input.rs:1044` 的 `Ctrl+o` 下方开新行）；同时需在 Vim 的「大跳转动作」（`gg`、`G`、`{n}G`、`/{pat}`、`?{pat}`、`*`、`#`、`%`、`{`、`}`、`'{mark}`）执行前将原光标位置压入 `self.nav`，使 `Ctrl+o` 不仅能从跨文件定义跳回，也能像标准 Vim 一样在文件内大跳转之间回溯。
   - `Ctrl+t` 可与 `Ctrl+]` 配对执行返回（复用 `nav_back()` 或独立 Tag 栈，在 `vim.handle_keys` 中绕开 `is_transpose_key`）。

---

## 四、分阶段实施路线图

建议分 4 个阶段渐进落地，每阶段独立可测、可交付、不破坏现有测试：

### Phase 1：PageUp/PageDown Command 化 + 已有 Bug 修复 + 低成本原语桥接（最快见效）
1. **Command 化**：
   - 注册 `page_up`、`page_down`、`page_up_select`、`page_down_select`、`half_page_up`、`half_page_down`、`scroll_line_up`、`scroll_line_down`、`reveal_cursor_center`/`top`/`bottom`、`indent_lines`、`dedent_lines`。
   - 补齐 `Editor::half_page_up/down` 及 Vim 模式翻页协同（Normal clamp + Visual 扩展选区）。
   - 允许 `keybindings.json` 绑定无修饰 `PageUp`/`PageDown`/`Home`/`End`。
   - 更新 `import_vscode.rs` 与 golden 测试文件。
2. **修复核心行为缺陷**：
   - 修复 Normal / Visual 模式下 `Enter` / `Backspace` / `Tab` / `BackTab` / `Delete` / `Insert` 透传导致意外编辑的严重 Bug，以及 `Space` 移动与修饰方向键（`Alt+↑`/`↓` 等）被吞修饰符的 Bug。
   - 修复 `dfz` 查找失败误删当前字符；修复 `d;` / `d,` 漏判 inclusive；修复 `t`/`T` 紧邻 `;` 卡死。
   - 修复 `cc` 在文件末行插入错位。
   - 修复 Visual 模式下 `V` 再按 `V` 退出、`V` 按 `v` 切字符可视、`PageUp`/`PageDown`/`Home`/`End` 不破坏 Visual 选区。
   - 支持 `Ctrl+[` 退出 Insert/Visual/Command/Search。
   - 修复 `w`/`b` 跳过空行与行末 `dw` 跨行吞换行的问题。
   - 修复 `diw`/`daw` 支持空白、标点、行末前导空白与 count。
   - 修复 `/` 空回车重复上次搜索。
3. **桥接已有 Editor 原语（低成本高收益）**：
   - 快捷编辑：`D`、`C`、`Y`、`S`、`s`、`X`、`r{c}`、`R`、`J`、`gJ`、`~`。
   - 缩进与折叠：`>>`、`<<`、`>`/`<`（含 Visual），`za`/`zc`/`zo`/`zC`/`zO`/`zM`/`zR`。
   - 括号/注释/大小写/数字：`%`、`gcc`/`gc`、`gu`/`gU`/`g~`、`Ctrl+a`/`Ctrl+x`（受 `handle_keys` 控制）。
   - 基础 Ex 命令补充：`:noh`、`:wa`、`:wqa`/`:xa`、`:e!`、`:vs[plit]`（含 `:vsp` 等缩写）、`:sp[lit]`、`:sort`。
   - 光标形态切换（DECSCUSR）+ 状态栏 `showcmd` 显示。

### Phase 2：类 VSCodeVim 映射系统（核心需求）
1. 实现 `src/vim_remap.rs`：Vim Key Notation 解析器、分模式 Trie 匹配器、`timeoutlen` 定时回退、`noremap`/递归保护、`RemapTarget`（`VimKeys` / `Command` / `Mixed`）。
2. 扩展 `src/keymap.rs`：`KeyWhen` 表达式解析（支持 `vim` / `vim_normal` / `vim_insert` / `vim_visual*` / `vim_operator_pending` / `vim_command` / `vim_search` 与 `!`/`&&`/`||`），支持多键序列 `key`、`"vim"` 字段、`"recursive"` 字段与 `"command": "vim.remap"`。
3. 扩展 `src/prefs.rs` / `config.json`：`vim.leader`、`vim.timeoutlen`、`vim.handle_keys` 以及 VSCodeVim 风格的 `*_mode_key_bindings*`。
4. 调整 `src/app/key_input.rs` 与 `src/app/editor_input.rs` 按键路由优先级与主循环 `timeoutlen` Tick 刷新。
5. 实现 `Ctrl+d`/`Ctrl+u`/`Ctrl+f`/`Ctrl+b`/`Ctrl+e`/`Ctrl+y`/`zz`/`zt`/`zb`/`Ctrl+w` 窗口命令/`gt`/`gT`/`Ctrl+]`（跳定义）/`Ctrl+t`/`Ctrl+o`/`Ctrl+i`（含 Vim 大跳转写入 `self.nav` 跳转历史）。

### Phase 3：标准 Vim 核心能力补齐
1. 实现 `.`（Repeat last change）及 Insert 模式前置 count 重复。
2. 补齐完整文本对象（`iW`/`aW`、`"` `'` `` ` ``、`(` `[` `{` `<`、`p`、`t`，同时支持 Operator-Pending 与 Visual 模式）。
3. 实现完整寄存器系统（`"{reg}`、`""` `"0` `"1-9` `"a-z` `"A-Z` `"+` `"_` 及显式 `Charwise`/`Linewise`/`Blockwise` 类型）。
4. 实现 `W`/`B`/`E`/`ge`/`gE`、`{`/`}`、`H`/`M`/`L`、`_`/`g_`/`+`/`-`/`<CR>`、`*`/`#`/`g*`/`g#`、`gj`/`gk`/`gv`/`gi`/`gd`/`gr`/`K`、`ZZ`/`ZQ`。
5. 实现 Visual Block 模式（`Ctrl+v`，复用 `column_select` 多光标能力）。

### Phase 4：进阶体验与生态兼容
1. Ex 替换命令（`:s`/`%s`/`'<,'>s` 支持 `g`/`i`/`c` 标志）与命令行编辑/历史/补全。
2. Marks 标记系统（`m{a-zA-Z}`、`'`/`` ` ``）与增量搜索（`incsearch`）、`ignorecase`/`smartcase`。
3. Insert 模式快捷键（`Ctrl+w`/`Ctrl+u`/`Ctrl+o`/`Ctrl+r {reg}`）。
4. `src/import_vscode.rs` 自动导入 VSCodeVim 的 `vim.leader`、`vim.handleKeys`、`vim.*ModeKeyBindings*`。
5. 文档更新（`docs/KEYBINDINGS.md`、`docs/SETTINGS.md`）。

---

## 五、涉及主要代码文件与测试计划

### 预计改动的主要文件
- `src/vim.rs`：扩展 `VimMode`、`Motion`、`Op`、`TextObject`、`VimAction`、`pending_display()`、修复查找/Visual/count 逻辑。
- `src/vim_remap.rs`（新增）：Vim 按键表示法解析、分模式 Trie 前缀匹配、`timeoutlen` 超时队列、`RemapTarget`。
- `src/keymap.rs`：新增 `KeyWhen`、`Binding` 支持 `"vim"`/`"recursive"`/`"args"`、多键序列解析与加载告警。
- `src/command_registry.rs` & `src/app/commands.rs`：新增 `PageUp`/`PageDown`/`HalfPage*`/`ScrollLine*`/`RevealCursor*`/`IndentLines`/`DedentLines` 及 Vim 辅助命令。
- `src/app/key_input.rs` & `src/app/editor_input.rs`：重构 Vim 模式按键路由顺序、`vim.handle_keys` 仲裁、执行新 `VimAction`、寄存器与 `.` repeat 记录。
- `src/app/frame.rs` & `src/app/mod.rs`：DECSCUSR 模式光标切换、状态栏 `showcmd`、主循环 `timeoutlen` 定时 flush。
- `src/widgets/editor/navigation.rs`：新增 `half_page_up` / `half_page_down`、`reveal_cursor_top` / `bottom` / `center`。
- `src/prefs.rs` & `src/import_vscode.rs`：新增 `vim` 配置项与 VS Code 导入映射。

### 回归与新增测试要点
- **单元测试（`src/vim.rs` / `src/vim_remap.rs` / `src/keymap.rs`）**：
  - 按键解析（`<Esc>`、`<C-d>`、`<leader>`、大小写 `H` vs `h`、多键序列）。
  - Trie 前缀匹配：精确命中、歧义前缀超时回退、失配原样 flush（如 `jk` 映射下输入 `ja`）、`noremap` 不递归、`recursive` 防死循环上限。
  - `when` 布尔表达式求值与非 Vim 模式下无修饰键安全拦截。
- **集成测试（`src/app/tests/vim.rs` / `src/app/tests/keybindings.rs`）**：
  - `page_up`/`page_down` 绑定到任意快捷键后在 Editor（普通/Vim Normal/Vim Visual）、Diff、Preview 下的行为。
  - `keybindings.json` 绑定 `jk -> <Esc>`、`H -> ^`、`ctrl+d -> <C-d>zz`、`<leader>w -> save_file` 端到端测试。
  - `vim.handle_keys` 开关对 `Ctrl+d`/`Ctrl+w`/`Ctrl+c` 的路由切换测试。
  - Bug 回归测试：`dfz` 不误删、`d;` 包含目标字符、`cc` 末行不倒序、`V` 切 `v` 与退出、`dw` 末词不吞换行、`diw` 标点/空白/count。
  - Golden 测试同步：`src/app/tests/golden/commands.txt`、`command-palette.txt`、`key-ledger.txt`。

---

## 六、实施记录（Implementation Notes）

本节记录实际落地时相对上文方案的细化决定、边界条件与回归验证方式；代码与该节冲突时以代码为准并回写本节。

### 6.1 实施顺序与范围

按路线图分阶段推进，每阶段保持仓库可编译、既有测试可跑：

1. **Phase 1**：`PageUp`/`PageDown` 等滚动导航命令化；修复 1.1 中列出的行为缺陷；桥接已有 Editor 原语（快捷编辑、缩进、折叠、注释、大小写、括号、数字增减、Ex 补充、光标形态、`showcmd`）。
2. **Phase 2**：新增 `src/vim_remap.rs`，扩展 `keymap.rs` 的 `KeyWhen`/多键序列/`vim` 目标；在 `Prefs` 增加 `vim.leader`、`vim.timeoutlen`、`vim.handle_keys` 与 VSCodeVim 风格模式映射；重排按键路由并接入 `timeoutlen` 定时回退；接通 Vim `Ctrl` 键、跳转列表与窗口命令。
3. **Phase 3**：`.` 重复、完整文本对象、寄存器系统、更多移动与操作、Visual Block。
4. **Phase 4**：Ex 替换与命令行编辑/历史、Marks/incsearch、Insert 常用键、VS Code 导入、文档更新。

### 6.2 关键设计决定

- **状态机保持无副作用**：`VimState::on_key` 只解析键并产出 `VimAction`；任何缓冲区修改、映射展开、统计、剪贴板变化仍留在 `App` / `apply_vim_action`。新增动作必须可单元测试。
- **命令化优先**：`PageUp`/`PageDown`/半页/单行滚屏/视口定位/缩进/反缩进进入 `Command` 注册表，`run_command` 是唯一执行入口；硬编码按键与 `keybindings.json` 共同走该入口，避免两套语义。
- **Vim 协同边界**：命令在 Vim Normal/Visual 下执行时，不调用会清空选区的普通导航路径：Normal 结束后 `vim_clamp_normal_col()`，Visual 结束后 `vim_sync_visual_selection()`；Insert 模式仅移动视口/光标，不退出 Insert。
- **映射引擎独立模块**：`vim_remap.rs` 只负责按键表示法解析、分模式 Trie、超时状态与目标描述，不直接依赖 `App`；`App` 负责把展开结果喂回既有分发链（`Command` 走 `run_command`，`VimKeys` 走 Vim 状态机）。
- **安全门控**：无修饰字母/符号/多键序列只在带 `vim*` 上下文的规则中生效；非 Vim 的普通键位仍只允许带修饰键、功能键以及 `PageUp`/`PageDown`/`Home`/`End`。`vim.handle_keys` 仅对编辑器焦点且启用 Vim 时仲裁宿主 `Ctrl` 快捷键。
- **兼容性**：`keybindings.json` 旧格式（单键 + `command` + `when: "editor"|"file_tree"`）继续完全有效；`when` 解析失败或指向 Vim 专属上下文但 Vim 未启用时规则静默不匹配，不改变非 Vim 打字。
- **非法/不完整输入**：所有映射失配或超时必须按原顺序 flush 未消费按键，绝不能丢键；递归映射设 `MAX_REMAP_DEPTH = 100`。
- **`showcmd`**：`VimState::pending_display()` 生成待决序列，状态栏在模式胶囊旁以弱化样式显示；命令/搜索模式仍显示完整命令行。

### 6.3 边界条件与风险

- **选区与 undo 组**：Vim 命令化后必须在 Normal/Visual 下恢复选区不变式；`.` 重放必须包在单个 undo group 内，失败/无可重放时只更新状态不产生部分编辑。
- **多光标**：`PageUp`/`PageDown` 在 `multi_cursor_persist` 且非 Vim Normal/Visual 时走现有 `CaretMotion` 多光标路径，避免命令化后丢失行为。
- **特殊视图**：Diff / Markdown Preview / PDF / Hex / Sheet / SARIF / Archive / Log 的翻页命令必须复用各视图既有翻页函数；只读视图不得产生文本编辑。
- **Wrap 模式**：`half_page_*` / `reveal_cursor_*` 需同时覆盖软换行（视觉行）与非换行（逻辑行）路径。
- **终端键盘协议**：`<C-i>` 与 `<Tab>` 在非 kitty 终端不可区分，`<Tab>` 在 Vim 中默认按 `<C-i>` 跳转；仅在能区分时分别处理，不做有损假设。
- **golden 文件**：新增 `Command` 会改变命令面板顺序与快捷键账本，必须通过 blessed golden 或有针对性更新并逐项检查差异。

### 6.4 验证方式

1. 每阶段先运行 `cargo check` / 相关模块单元测试（`cargo test --bin croft vim::`、`keymap::`、`app::tests::vim`、`app::tests::keybindings`），再跑全量测试。
2. 行为回归以 `src/app/tests/vim.rs` 集成测试为准；新增映射引擎单元测试覆盖前缀/超时/flush/递归；命令化用 `app::tests::keybindings` 和 golden 校验。
3. 踩坑记录写入 `docs/bug.md`（或本节附注）并附可复现步骤。

### 6.5 Phase 2 实施记录

- **路由分层**：`handle_key_inner` 保留为入口，真实分发在 `handle_key_inner_with(key, bypass_vim_remap, remap_depth)`。顺序：预览/模态守卫 → 第 3 层 Remap Engine（`VimRemapEngine`）→ 普通 `keybindings.json`（`command_for_context`，后行优先）→ 第 4 层宿主 `vim.handle_keys` 仲裁 → 第 5 层全局快捷键。Remap 命中 `Command` 走 `run_command`；命中 `VimKeys` 以 `bypass_vim_remap=true` 递归喂回同一分发入口，并累计深度（上限 `MAX_REMAP_DEPTH = 100`）。
- **`when` 与静态展开**：`KeyWhen` 在 `keymap.rs` 解析并求值；Vim 专属上下文用 `KeyContext::for_vim_mode` 按 8 个 `RemapMode` 桶静态编译。行内 `vim` 原子、`vim` 字段、`command == "vim.remap"` 的规则先收入 `Keymap.vim_rules`，在 `Keymap::compile_vim_remap(leader, &VimPrefs)` 延迟解析 `<leader>`；简单 `editor`/`file_tree` 旧规则仍走 scoped 表，保留原警告文案。
- **`vim.handle_keys`**：仅当 `modifiers == CONTROL` 时参与仲裁，默认归 Vim 的键为 `r a x d u f b e y g l v ] t o i w 6 ^ [`；`Ctrl+C`/`Ctrl+P`/`Ctrl+K` 等留给 croft。`Ctrl+C` 与 `Ctrl+[` 作为 Vim 中断键始终由状态机处理。仅在 Normal/Visual/VisualLine/VisualBlock/OperatorPending 参与第 5 层仲裁；Insert/Replace/Command/Search 跳过，由编辑器和状态机原路径处理。配置键可写 Vim 记法（`<C-d>`）或 `ctrl+d`。
- **Remap 等待与清理**：`next_idle_wait` 取 `pending_since + timeoutlen.max(1)` 作为最近 deadline；`tick.rs` 调 `expire_vim_remap`。超时/失配 flush 原始键；有候选则先应用候选再重放 tail。切换 Vim 模式、离开编辑器、切换 tab、执行进入 Normal 的 Ex 命令都会清 pending 并清 `vim_remap_editor` 归属，避免半截映射误入别的缓冲区。
- **`showcmd` 修正**：`VimState::pending_display()` 在 operator 挂起时先显示 `op_count`、operator 后显示当前 `count`（`2d` 显示 `"2d"`）；状态栏合并显示 `vim.pending_display()` 与 `vim_remap.pending_display()`。
- **环境附注**：测试所在环境若带 `SSH_CONNECTION`，`App::new` 会把会话判为 remote，状态栏出现 `⚠ Persistence off: install dtach` 胶囊，可能挤占两个 `cmd_k` 状态栏测试的预期文本；这是测试环境差异，不是 Vim 路由回归，跑相关测试时可用 `env -u SSH_CONNECTION`。

### 6.6 Phase 3 实施记录

#### 6.6.1 `.` Repeat（已落地）

- `VimAction::Repeat(Option<usize>)`；Normal 下 `{count}.` 覆盖原 count，Visual 下先 `ExitVisual` 再重复。
- App 侧 `RecordedVimChange::{Action(VimAction), Insert(VimInsertChange)}`：
  - 单步修改在 `apply_vim_action` wrapper 中用 `editor.edit_seq` 变化确认后才记录，失败查找（如 `dfz` 未命中）不会覆盖上次变更；记录集合：`DeleteChar`/`ReplaceChar`/`ToggleCase`/`JoinLines`/`Paste`/`BumpNumber`/`Operate{Delete}`/`CaseOperate`/`CommentOperate`/`IndentOperate`。
  - Insert 复合修改：`i/a/I/A/o/O`、`Operate{Change}`、`EnterReplace` 开启 `VimInsertChange`，在 `handle_editor_key` 顶部记录普通插入键；`ExitInsert`/`ExitReplace` 时若确实有输入（或 `o/O` 开行、`Change` 运算符删过东西）才提升为 last change。`InsertLiteral` 对已被顶部记录的字面量做去重。
  - 重放：`vim_repeat_last_change` 先结束旧 undo 组并 `begin_undo_group()`，期间置 `vim_replaying_change=true` 抑制重复录制；`InsertCounted` 在新 count 下归一化，`o/O` 的 `VimRepeatInsert::Lines` 每次额外重复前再开一行；Replace 通过 `vim_replay_editor_key(key, overwrite)` 复用 overwrite 语义。

#### 6.6.2 寄存器系统（本轮实现）

- 新增 `src/vim_registers.rs`：`RegisterKind::{Charwise, Linewise, Blockwise}` + `RegisterEntry { text, kind }` + `VimRegisters`，维护 `unnamed("")`、`yank_zero("0")`、`small_delete("-")`、`delete_ring(["1".."9"])`、`named(a-z)` 及 `plus("*" / "+" 缓存)`。
- 行为对照标准 Vim（已用本机 `vim -Nu NONE -i NONE` 验证）：
  - yank 无指定寄存器：写 `""` 和 `"0"`；指定命名/大写：只写该命名寄存器并把 `""` 同步为新内容，`"0` 保持不变。
  - 删除无指定寄存器：写 `""`；Linewise 或含换行的删除进入 `"1` 环（`"1` 最新，旧数据右移丢弃 `"9`），否则写 `"-`。指定命名/大写删除只写命名寄存器并同步 `""`，不动 `"-`/`"1`。
  - 大写 `A`–`Z` 追加到对应小写命名寄存器（按 kind 智能拼接），结果同步到 `""`。
  - `"_` 完全丢弃（不改任何寄存器，也不写系统剪贴板）。
  - `"+`/`"*` 读写系统剪贴板；`vim.use_system_clipboard=true` 时无名寄存器的写入镜像到系统剪贴板。读取无名寄存器时优先检测系统剪贴板文本：若与本地 `""` 相同则沿用本地 kind（保住行级/块级信息），不同则以剪贴板文本为准，读不到则回落本地 `""`。
- `VimState` 新增 `pending_register` / `"` 等待态：`"` 可在 Normal/Visual/OperatorPending 下作为前缀（支持 `"a` `"A` `"0` `"-` `"1`–`"9` `"+` `"*` `"_` `""`），`pending_display()` 显示 `"` 与 `"{reg}`；解析出的命令动作统一包一层 `VimAction::Register { reg, action }`，由 `App` 在 `apply_vim_action_body` 中临时设 `vim_current_register` 后执行内层动作。寄存器前缀对不消费寄存器的动作（如纯移动）直接丢弃。
- 粘贴按显式 `RegisterKind` 分派：Linewise 走整行粘贴，Charwise 按字符插入（位于当前字符之后/之前），Blockwise 走块粘贴（Visual Block 小节）；外部剪贴板无 kind 时按末尾 `\n` 推断 Linewise/Charwise。
- 写入函数统一 `vim_store_register(op_or_kind, text, count)`：按寄存器规则更新本地寄存器，按需调用 `copy_where_pasted` 并返回 `CopyLanding` 供状态文本追加 `note()`（`use_system_clipboard=false` 时不触碰系统剪贴板）。

#### 6.6.3 文本对象与扩展移动（已落地）

- 文本对象已覆盖 `iw/aw`、`iW/aW`、`i"/a"` `i'/a'` `` i`/a` ``、`i(/a(`（含 `b`）、`i[/a[`、`i{/a{`（含 `B`）、`i</a<`、`ip/ap`、`is/as`、`it/at`；Operator-Pending 与 Visual 共用 `vim_text_object_span`。
- 移动已覆盖 `W/B/E/ge/gE`、`{/}`、`(/`)、`H/M/L`、`_/g_`、`+/-/<CR>`、`*`/`#`/`g*`/`g#`、`gj/gk`、`gv/gi`、`gd/gr`、`K`、`ZZ/ZQ`、`{n}%`、`{n}|`、`Ctrl+]`/`Ctrl+t`/`Ctrl+o`/`Ctrl+i`。

#### 6.6.4 Visual Block（本轮实现）

- `Ctrl+v` 进入 `VimMode::VisualBlock`，以 `(anchor_row, anchor_col)` 与当前光标 `(row, col)` 描述矩形块；通过 `Editor` 的 box 选择（`box_anchor` + `box_select_to`）在每行生成一个行内选区/光标，短行按行长 clamp；状态栏显示 `V-BLOCK` / `-- VISUAL BLOCK --`。
- 块操作：
  - `d`/`x`/`y`/`c`/`s`：对块内每行 `[c0, c1)` 取片；`d`/`y` 的文本按行 `\n` 连接并以 `RegisterKind::Blockwise` 写入寄存器，删除后光标置于块左上；`c`/`s` 删除块内容后保留每行起始列的多光标进入 Insert，实现多行同步插入。
  - `I`/`A`：按块起始列（`I`）或块结束列（`A`）在所有跨行设置多光标进入 Insert。
  - `r{char}`：每行块范围（短行 clamp）替换为同长度重复字符。
  - `p`/`P`：Blockwise 寄存器按行拆块，插入到当前光标列之后/之前（必要时给短行补空格对齐列）。
  - `>`/`<`：对块跨行逐行缩进/反缩进。
- 离开 Visual Block（`Esc`/`v`/`V`/操作完成）清空 `editor.carets` 与 `column_box`，光标回到原主光标或操作落点，避免多光标污染后续 Normal 编辑。

### 6.7 Phase 4 实施记录

#### 6.7.1 Ex 替换与命令行

- **替换命令**（`src/app/editor_input.rs`）：`parse_ex_substitute` 解析 `:s/pat/repl/[flags]`、`:substitute#pat#repl#flags`，支持分隔符转义；范围沿用 `vim_run_ex` 的 `%`、`'<,'>`（现在亦回落 `VimState::last_visual_bounds()`，所以 Normal 下 `:'<,'>s/...` 也可用）、数字/`,`/`.`/`$`。标志支持 `g`（整行全部匹配）、`i`（忽略大小写，压过 `smartcase`）、`c`（逐处确认）。
- **替换展开**：`expand_substitute_replacement` 支持 `&`、`\0`–`\9` 捕获组、`\\`、`\&`、`\n`/`\r` 换行与 `\t`；替换文本可含 `\n` 拆行。实际落盘走新增的 `Editor::vim_replace_rows(edits)`：按行收集新文本、过滤无变化行、逆序写入以保持行号、含 `\n` 时 `splice` 拆行，单次 undo 步骤且标记 buffer 变更。
- **交互确认**：`:s///c` 进入 `VimSubstituteConfirm` 状态（`App.vim_substitute_confirm`），在 `handle_key_inner_with` 最前拦截按键；`y` 接受当前匹配、`n` 跳过、`a` 接受余下全部、`l` 接受当前并停止、`q`/`Esc` 停止（已接受的保留，余下维持原文）。确认结束或中途停止才通过 `vim_replace_rows` 落盘，状态栏提示 `replace with ... (y/n/a/q/l)`。

- **命令行编辑/历史/补全**（`src/vim.rs`、`src/app/editor_input.rs`）：`VimState` 新增 `cmdline_cursor`、`cmd_history`/`search_history`、`history_index`、`history_draft`；`on_key_cmdline` 支持 `Left`/`Right`/`Home`/`End`/`Delete`/`Backspace`、`Ctrl+a`/`Ctrl+e`/`Ctrl+b`/`Ctrl+f`/`Ctrl+h`/`Ctrl+w`/`Ctrl+u` 及 `Up`/`Down` 历史浏览（Ex 与搜索历史分开，空行恢复草稿）。`Tab` 在 `:` 模式产出 `VimAction::CompleteCmdline`，App 的 `vim_complete_cmdline` 对命令名和文件路径做唯一匹配/最长公共前缀补全（路径基准为当前文件父目录或 cwd，目录加 `/`）。

- **`ignorecase` / `smartcase`**：`VimPrefs` 增加 `ignorecase`、`smartcase`（默认 `false`，不改变既有测试行为）；`compile_vim_search_with` 支持二者，显式 `\c`/`\C` 始终优先（按未转义反斜杠计数），`:s///i` 通过 `vim_compile_pattern(pattern, force_ignore_case)` 强制忽略大小写并禁用 `smartcase`。`vim_search` 改用 `vim_compile_pattern(term, false)`；替换与 incsearch 共用同一编译入口。

#### 6.7.2 Marks 与增量搜索

- **Marks**：`VimAction::{SetMark(char), JumpMark { mark, linewise }}`；`m`、`'`、`` ` `` 成为挂起前缀（`pending_mark: Option<MarkPending>`），`pending_display()` 显示前缀，`clear_pending` 清理。App 字段 `vim_marks`、`vim_last_jump`、`vim_last_change_pos`：
  - `m{a-zA-Z}` 记录 `(cursor_row, cursor_col)`。
  - `'{mark}` 跳到 mark 行首非空白，`` `{mark} `` 跳到精确行/列（列 clamp 到 Normal 最大列）；跳转前保存当前位置到 `vim_last_jump` 并写入 `nav` 历史（文件有路径时），支持 `''` 往返；`'.` 用最后修改/插入位置，`'^` 用 `vim_last_insert_pos`，`'<`/`'>` 用 `VimState::last_visual_bounds()`。未设置的 mark 报 `E20: Mark not set: x` 且光标不动。Visual 模式下跳转后调用 `vim_sync_visual_selection()` 保持选区随光标扩展。

- **incsearch**：`App.vim_incsearch_origin: Option<VimIncSearchOrigin>` 记录搜索开始时的光标、`visual_cursor` 与 selection；`handle_editor_key` 顶部/Search 模式路径统一经 `vim_feed_editor_key`：
  - 进入 Search 模式时 `vim_incsearch_begin`；搜索行每次变化（输入、退格、历史、光标编辑）调用 `vim_incsearch_preview`：空行/编译失败/无匹配时恢复 origin 并清高亮；有匹配时按当前 `ignorecase`/`smartcase` 编译、设置全量搜索高亮，并用新增的 `find_vim_match_inclusive` 从 origin 含起点查找，移动光标到匹配并设置 `active_search_match`（Visual 下同步选区）。
  - `Enter` 提交时状态机产出 `VimAction::Search`；`vim_search` 取出并恢复 `vim_incsearch_origin`，再用 `find_vim_match_inclusive` 从原点查找（含原点匹配，保证提交点与预览一致；`count > 1` 时在含起点匹配后继续 `find_vim_match` 找余下 `count-1` 个）。`n`/`N`/`*`/`#` 等普通搜索仍走跳过起点的 `find_vim_match`，不改变旧语义。
  - `Esc` 取消/空搜索/越界退格或切换编辑器（`cancel_vim_command_left_behind`）时恢复 origin 与选区并清高亮（切换编辑器只丢弃 origin 和当前 `active_search_match`，不会把旧坐标写入新缓冲区）。

#### 6.7.3 Insert 模式快捷键

- `VimState::on_key_insert` 在 `Ctrl+v` 字面量之前识别 `Ctrl+h`/`Ctrl+w`/`Ctrl+u`/`Ctrl+r`/`Ctrl+o`：
  - `Ctrl+h` → `VimAction::InsertBackspace`（`Editor::backspace`）；`Ctrl+w` → `InsertDeleteWordLeft`（`Editor::delete_word_left`）；`Ctrl+u` → `InsertDeleteToLineStart`（新增 `Editor::delete_to_line_start`，删除当前行行首到光标，列 0 时无操作）。
  - `Ctrl+r` 设置 `pending_insert_register`，下一键若为合法寄存器名则产出 `InsertRegister(char)`；`vim_insert_register` 通过 `vim_register_for_paste(Some(reg))` 读取寄存器，`vim_insert_text` 按 `\n` 拆行插入，同时把文本展开成按键写入当前 `.` Insert 会话（`record_vim_insert_text`）；等待寄存器名期间 `record_vim_insert_key` 忽略该键（`is_pending_insert_register`）。
  - `Ctrl+o` 暂回 Normal 并设置 `insert_one_shot`；`on_key` 在完整 Normal 命令产生动作且无 pending 时清标志并包成 `VimAction::OneShot(Vec<VimAction>)`，App 的 `vim_one_shot` 依次 `apply_vim_action_body` 后 `vim.enter_insert_mode()` 回 Insert；`Ctrl+o` 后按 `Esc` 回 Insert，进入 Visual/Command 或再按 `i` 等改变模式的命令时丢弃 one-shot。外部 `apply_vim_action` 对 `OneShot` 保留当前 Insert undo 组不拆分。
- **输入路径与 `.` 录制**：`handle_editor_key` 顶部把 Command/Search 模式（非 ALT/SUPER 宿主和弦）与 Insert 的 `Ctrl+h/w/u/r/o` 提前交给 `vim_feed_editor_key`，避免 `Ctrl+W` 被宿主关闭标签等拦截、`Home/End` 等被编辑器键位抢走；`record_vim_insert_key` 允许录制 `Ctrl+h/w/u`，`vim_replay_editor_key` 重放时执行对应编辑。
- **踩坑记录（Ctrl+w 重复录制）**：现象：`o` 新行输入 `zz`、`Ctrl+w` 清空、输入 `YY` 后按 `.` 重放，结果把首行末尾多加 `YY` 且少一行。根因：`handle_editor_key` 顶部 `record_vim_insert_key` 已记录 `Ctrl+w`（放开 `editing_ctrl` 后），`note_vim_action_end` 又对 `InsertDeleteWordLeft` 追加一次，`session.keys` 出现两个 `Ctrl+w`；重放时第二个 `Ctrl+w` 在行首调用 `backspace()` 合并了新行，后续 `YY` 落到上一行末尾。修复：只在顶部记录一次，`note_vim_action_end` 不再追加；回归测试 `app::tests::vim::vim_insert_ctrl_shortcuts` 断言 `.` 重放后有 3 行且新行内容为 `YY`。
- **旧测试调整**：`m` 由未映射字符变为 mark 前缀，两处“未映射字符被吞”的断言改用 `Q`（`vim_normal_motions_and_unmapped_keys`、`vim::tests::normal_mode_passthrough_swallow_unsupported_esc_and_toggle`）；Search 模式下带 `SUPER`/`ALT` 的按键不提前交给 Vim，修复 Cmd+W 关标签测试（`vim_search_operator_is_dropped_when_its_tab_closes`）并补充 `vim_incsearch_origin` 清理。

#### 6.7.4 VS Code / VSCodeVim 导入与配置表

- `src/import_vscode.rs` 的 `map_settings` 识别 `vim.*`：
  - `vim.leader` → `vim.leader`，`vim.ignorecase`/`vim.smartcase` → 同名字段，`vim.handleKeys` → `vim.handle_keys`（逐项保留布尔值，非布尔给出 warning）。
  - 8 个 `vim.*ModeKeyBindings*` 列表 → 对应的 `*_mode_key_bindings*` 字段；每行只保留 `before`/`after`/`commands`，`before` 为空或没有有效目标的行跳过并告警；`commands` 支持字符串与 `{ "command": ... }`，经 `COMMANDS` 表转换为 croft 命令 id，未识别的命令丢弃并告警（无 `after` 且无已映射命令的行同样跳过）。
  - 未识别的 `vim.*`（如 `vim.someUnknownFlag`）继续进入 `unmapped_settings`。
- `apply_into_dirs` 对 `key == "vim"` 走新增的 `merge_vim_prefs`：与已有 `config.json` 的 `vim` 对象按字段合并，已有字段优先并记入 `conflicts`，缺字段写入；重复导入不再修改文件。`croft_keys_for` 对 `vim.*` 返回提示键 `vim`。
- `src/settings_table.rs` 补上 Phase 2 遗漏的 `user("vim")` 行（`config_layers` 曾把 config.json 的 `vim` 当未知键丢弃）；`vim` 为 User scope，工作区层不可设置。`docs/SETTINGS.md` 增加“Vim mode configuration”说明与导入说明。
- **验证**：`cargo test --bin croft -- --test-threads=4 vim`：86 passed；`cargo test --bin croft -- --test-threads=4 import_vscode settings_table`：29 passed；新增 `vim_marks_named_linewise_exact_and_special`、`vim_incsearch_previews_commits_and_cancels`、`vim_insert_ctrl_shortcuts`、`vscodevim_settings_map_leader_handlekeys_and_bindings`、`apply_merges_vim_settings_without_overwriting_existing_fields` 等测试。

### 6.8 真实 PTY 端到端测试与段落/句子移动修复（2026-12-21）

- **测试方式**：`cargo build --bin croft` 后运行真实 PTY 脚本 [`docs/vim_pty_test.py`](./vim_pty_test.py)（完整测试思路、十个套件覆盖、维护约定见 [`docs/VIM_TESTING.md`](./VIM_TESTING.md)），在真实 Linux PTY 中启动 `croft <workspace> --zen --open-file <file>`，用真实终端字节流驱动并校验屏幕/落盘文件（不依赖单元测试）。
- **环境坑（UNSUPPORTED TERMINAL 弹窗）**：在 `TERM=xterm-256color` 且未启用 inline-image 协议时，croft 启动会弹出 `UNSUPPORTED TERMINAL` 提示，任何按键都用于关闭弹窗，会吞掉脚本发送的第一个键（表现为 `2d` 只显示 `d`、`3x` 只删 1 字符）。真实测试配置中需设置 `"suppress_terminal_warning": true`（或先发一个哑键关闭弹窗）。
- **测试脚本期望与标准 Vim 的校准**（用本机 `vim -Nu NONE -es` 验证）：
  - `yw` 包含词后尾随空格（`"PRE_hello "`），不含空格应使用 `ye`。
  - `{count}r{char}` 后光标停在**最后一个**被替换字符上（`2rX` 后在第二个 `X`），所以 `llRYY` 实际覆盖 `t ` 而非 `st`。
  - `ge` 从词尾回跳时会落在标点 `-` 上（标点串也是一个 word），不会直接落到前一个字母词末尾。
  - `gf` 前应为 `w` 移到 `second.txt:2` 再 `gf`（`wgf`）；脚本写成 `wfgf` 会多一个 `f` 进入 find 前缀，状态栏停在 `f` 且不会打开第二个文件。croft 的 `gf` 正常（`Opened second.txt`，`Ln 2`）。
- **真实缺陷 1：`vim_paragraph`（`}`/`{`）段落边界错误**
  - 现象：`0}` 从首段直接跳到文件最后一行；标准 Vim 应停在紧邻的空行（`Ln 2`），再 `+` 进入下一段首。
  - 根因：forward 无条件先跳过 `row+1` 的空行再找段尾，跨过了一整段；无空行时落在最后一行第 0 列，而非 Vim 的最后一行最后字符列。
  - 修复（`src/app/editor_input.rs::vim_paragraph`）：当前行是空行时才向上/下跳过同块连续空行；之后从段内跳到下一个空行（列 0）；前进无空行落最后一行最后一个字素列（`vim_max_normal_col(last)`）；后退跳过同块空行再找上一个空行，无空行落第 1 行第 0 列；首行 `{` 归零列。
- **真实缺陷 2：`vim_sentence`（`(`/`)`）句子边界模型不完整**
  - 现象：套件 2 中 `(` 从句首 `Sext` 无法回到 `second`（只识别标点后的句首，不识别段首/行首/空行后的句子起点），且空行、EOF 的落点缺失。
  - 修复（`src/app/editor_input.rs::vim_sentence` + 新增 `vim_sentence_bounds`）：统一生成有序边界点：各段首非空白、`.'/'!'/'?'`（可跟闭引号/括号 `)]"'`）后经空白到达的下一个非空白、有后续段落时的空行块首行 `(row, 0)`、以及文件末尾最后一行最后字符。`)` 取严格大于当前光标的下一边界；`(` 取严格小于当前光标的上一边界（光标在句中时正好回当前句首，位于边界时再退到前一句/上一空行）；无可去边界时原地不动。所有边界 `sort_unstable + dedup`，列 clamp 到 `vim_max_normal_col` 以保护空白行/末尾。
  - 已与真实 Vim 核对：从段中 `}` 停段尾空行；空行 `}` 跨段；EOF 落最后字符；多行无标点段落视为同一句；`(`/`)` 从句中回本句首/去下一句首，句首再回上一句首/上一空行，count 通过 `vim_apply_motion_inner` 反复调用单步实现。
- **风险/边界**：段落/句子文本对象 `ip/ap`、`is/as` 仍使用独立的 span 辅助函数，本轮的边界模型未改动它们；如果后续真实 PTY 测试发现 `dip`/`das` 与 motion 不一致，再对齐到同一边界模型。`vim_sentence_bounds` 对 `e.g.` 这类缩写不做特殊豁免（与多数简化实现一致）。
- **回归方式**：`python3 docs/vim_pty_test.py`（真实 PTY 10 个套件，成功时输出 `ALL 10 REAL-ENVIRONMENT PTY VIM SUITES PASSED!`）；以及 `cargo test --bin croft -- --test-threads=4 vim`。

### 6.10 新增内置命令 `search_word_under_cursor`：将光标下单词填入全局 Search 并执行（2026-12-21）

- **需求**：之前仅靠配置无法把光标下的 word 填入左侧全局 `SEARCH` 面板并执行搜索（`show_search` 只打开面板并全选已有 query，`*` 仅是编辑器内搜索）。新增内置命令 `search_word_under_cursor`，便于用户配置 `<leader>gf` 等映射。
- **命令定义**：
  - `Command::SearchWordUnderCursor`，id `search_word_under_cursor`，title `"Search: Search Word Under Cursor"`，默认快捷键 `Ctrl+Alt+F`（macOS `Cmd+Opt+F`，`hint: "Cmd+Opt+F"`）；仍可由用户额外绑定（如 `<leader>gf`）。
  - `keybindings.json` 映射示例：
    ```json
    [
      { "key": "<leader>gf", "command": "search_word_under_cursor", "when": "vim_normal" }
    ]
    ```
    （也可用 `vim_normal || vim_any_visual` 在 Visual 下用单行选区搜索。）
  - `config.json` 的 `vim.normal_mode_key_bindings` 同理：`{ "before": ["<leader>", "g", "f"], "commands": ["search_word_under_cursor"] }`。
- **行为定义**：
  - **取词规则**（与 Ctrl+F 的 `editor_find_seed` 一致）：
    1. 非空且不含换行的编辑器选区优先（支持 Visual 单行选区；多行选区回退下一步）；
    2. 否则取光标当前列的完整 word（`word_string_at`）；
    3. 否则尝试光标左邻一列（光标紧跟在单词末尾时的常见情况）；
    4. 仍取不到 word：状态栏提示 `No word under cursor`，不修改 Search 面板的 query / 结果 / 焦点。
  - **打开并执行搜索**：取到 word 后关闭编辑器内 find bar；调用 `set_sidebar_view(SidebarView::Search)`（若侧栏隐藏会自动展开并聚焦 Tree）；只替换全局搜索的 query 并聚焦 Query 字段，调用 `submit_search_query()` 用现有 worker 执行搜索，随后调用 `end_editing()` 让面板落在非编辑态且不选中 query（不调用 `select_all_query()`；`/`、`Tab` 或点击输入框才进入编辑，`Alt+J/K`、F3/`Alt+F3` 直接作用于结果）。
  - **保留状态**：只替换 `query`，**保留** 现有 `include`、`exclude`、`replace`、`opts`（Aa / ab / .* / Preserve Case）、`replace_open`、`details_open` 等状态；不调用 `SearchPanel::seed`（该函数会 wholesale 清空 include/exclude，仅适用于终端命令 seed）。
  - **与 `*`/`#` 的关系**：不改变 Vim 原生 `*`/`#`/`g*`/`g#` 的编辑器内搜索高亮与跳转行为；`search_word_under_cursor` 专用于全局 Search 侧栏。
- **实现位置**：
  - `src/command_registry.rs`：Search 命令组（`ShowSearch` / `ReplaceInFiles` 附近）新增 `SearchWordUnderCursor` 行。
  - `src/app/commands.rs`：`Cmd::SearchWordUnderCursor => self.search_word_under_cursor()`。
  - `src/widgets/search/fields.rs`：新增 `SearchPanel::set_query(&mut self, query: String)`，替换 query、清空 query 的旧选区与 caret（避免旧字节范围落到更短文本上越界）、把 `field` 切到 `Query`、清空 `field_selection`；不触碰 include/exclude/opts/replace。
  - `src/app/search.rs`：把 `editor_find_seed` 的取词逻辑抽成 `editor_search_seed(&self) -> String` 供两处复用；新增 `search_word_under_cursor(&mut self)` 实现取词、关闭 find bar、切换侧栏、设 query 并提交。
  - `docs/KEYBINDINGS.md`：搜索快捷键附近补充该命令及配置示例（2026-12-23 已改为默认 `Ctrl+Alt+F` / `Cmd+Opt+F`）。
- **边界与风险**：
  - 命令会把焦点从编辑器移到 Search 侧栏（这是“打开并执行全局搜索”的预期行为）；Vim 模式状态保持不变，后续按键由 Search 面板处理。
  - 取词基于编辑器的 `word_at` 规则（字母/数字/下划线），不包含 `-` 连接符等；与 Vim `*` 的 keyword 规则可能有差异。
  - 侧栏处于隐藏（`show_tree == false`）时 `set_sidebar_view` 会展开它；若此前离开 Search 时扫描处于 `Cancelled`，`set_sidebar_view` 内的 `resume_cancelled_search()` 可能先用旧 query 发起一次扫描，随后新 query 的 `submit_search_query()` 会递增 run 并丢弃旧结果——功能正确，仅多一次短暂扫描请求。
  - 无词时不改变面板状态，也不关闭已打开的编辑器内 find bar。
  - 多行选区不整段作为 query，回退到光标下 word；全局搜索 query 仍受原有单行匹配语义约束。
- **测试与验证（已完成）**：
  - 单元测试（`src/app/tests/search.rs::search_word_under_cursor_seeds_the_global_search_panel`）：`SearchWordUnderCursor` 在 `ALL_COMMANDS` 与 `from_id` 中；光标在词中取完整 word；光标位于词尾后取左邻 word；单行选区优先、多行选区回退光标下 word；无词提示 `No word under cursor` 且不破坏已有 query/opts/include/exclude/sidebar；验证 `include`/`exclude`/`replace`/`opts` 保留、编辑器内 find bar 关闭、新 query 不被全选、面板落于非编辑态并递增 search run。
  - 真实 PTY Suite 9（`docs/vim_pty_test.py`）：工作区 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），`keybindings.json` 将 `<leader>gf`（默认 leader `\`）绑定到 `search_word_under_cursor`；`w` 把光标移到 `wr32` 词头（Ln 1, Col 5），发送 `\gf` 后等待左侧出现 `SEARCH`、`? wr32` 与 `2 results in 2 files`，断言 `a.txt:1: let wr32 = 1;` 与 `b.txt:1: wr32 and more` 均出现、编辑器光标/文件内容不变；再用仅有空白行的 `empty.txt` 发送 `\gf`，断言状态栏 `No word under cursor` 且屏幕无 `SEARCH`。`docs/VIM_TESTING.md` 已同步（套件数 9、Suite 9 覆盖说明、校准表、计数）与本文件 6.8 的套件计数。
  - Golden：用 `CROFT_BLESS=1` 更新了 `src/app/tests/golden/commands.txt`（插入 `SearchWordUnderCursor` 行、其后位置号顺延）、`command-palette.txt` 与 `key-ledger.txt` 中的命令数（437 → 438）；`key-ledger.txt` 仅保留这 6 行命令数变化，其他 bless 副作用已还原。

### 6.9 Space 键在 Normal / Visual 改为向下翻页（2026-12-21）

- **需求**：在 Vim 模式下把 Space 改为翻页，仅 Normal 与 Visual（含 VisualLine / VisualBlock）生效；Operator-pending、Insert/Replace、Command/Search 保持原有行为。
- **行为定义**：
  - **Normal**：Space 清空挂起 count 并执行 `VimAction::Page(PageMove::PageDown)`，等价于 Croft 的 `PageDown` / `Ctrl+f` 翻页动作；`{count}<Space>` 与 `{count}<PageDown>` 一致，只翻一页（沿用 PageDown 忽略 count 的规则）。
  - **Visual / VisualLine / VisualBlock**：Space 同样发出 `Page(PageMove::PageDown)`；`run_page_command` 末尾调用 `vim_after_view_command()` 同步选区，效果为选区向下翻一页（锚点不变、光标下移）。
  - **Operator-pending**：保留 `on_operator_pending_char` 的 `' ' => Motion::Right`，`d<Space>` / `c<Space>` 仍是标准 Vim 的向右 motion。
  - **Insert/Replace**：Space 仍是普通空格字符；**Command/Search**：命令行中的空格输入不变。
- **实现**：`src/vim.rs::on_normal_char` 的 `' '` 分支由 `resolve_motion(Motion::RightWrap)` 改为 `clear_pending()` + `VimAction::Page(PageMove::PageDown)`。Normal 与 Visual 都从 `on_key_normal_like` 落到 `on_normal_char`，Operator-pending 独立走 `on_operator_pending_char`，因此这一处改动即可覆盖目标范围。`Motion::RightWrap` 不再有构造点，同步移除该 variant 及 `src/app/editor_input.rs::vim_apply_motion_inner` 的对应分支，避免 dead_code 警告。
- **风险/边界**：
  - 标准 Vim 的 Normal/Visual Space 等同 `l`（右移）；此改动是 Croft 的有意定制，后续做标准 Vim 对照或测试校准时不应再按 `l` 预期 Space。
  - 若 `vim.leader` 配置为空格且存在 `<leader>...` 映射，Vim remap 引擎会先缓冲/匹配空格作为映射前缀，不会触发翻页（沿用现有映射优先级）。
  - `Visual`、`VisualLine`、`VisualBlock` 共用 `on_normal_char` 分支，都会翻页并保持各自选区锚点；如将来只需其中某一种，需要单独拆分支。
  - Operator-pending 的 `d<Space>` 保持 `Motion::Right`，不会误触发翻页；PageDown 键在 operator-pending 下原本就是取消挂起命令，Space 改走 Page 动作后行为与 PageDown 一致（不经过 `on_operator_pending_char` 以外的分支）。
- **测试计划**：在 `docs/vim_pty_test.py` 新增 Suite 8（100 行文件、真实 PTY）：
  1. Normal `Space` 后状态栏 `Ln` 明显前进，且与 `PageDown` 键得到的 `(Ln, Col)` 一致。
  2. Visual `v` + `Space` 后模式保持 VISUAL、光标行同步前进；随后 `d` 删掉选区并保存，确认删除了跨多行内容（证明选区真实扩展）。
  3. Insert `iX Y<Esc>` 保存后空格仍作为字符写入。
  4. Operator-pending `d` + `Space` 仍只向右删除一个字符。
  5. 同步更新 `docs/VIM_TESTING.md`（套件数、Suite 8 覆盖说明、标准 Vim 校准表新增 Space 行）与本文件 6.8 的套件计数。
