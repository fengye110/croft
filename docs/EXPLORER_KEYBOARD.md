# Explorer 键盘导航与搜索（j/k/h/l、o、Ctrl+O、/ 搜索、活动文件高亮与自动展开居中）

> 路径说明：合并 main 的 crate 拆分后，下文历史记录中的 `src/widgets/...` 现位于 `crates/croft-software-widgets/src/widgets/...`，`src/color_depth.rs` 位于 `crates/croft-software-core/src/color_depth.rs`；应用层仍在 `src/app/...`。

本文记录 Explorer 文件树的 `j`/`k`/`h`/`l` 导航、`o` 折叠文件所在文件夹、`Ctrl+O` 激活、`/` 名称搜索（含折叠目录内匹配、首个匹配居中、`n`/`p` 步进与 `Esc` 取消），以及打开文件自动展开所在目录并居中、活动文件与所在目录高亮（含鼠标点击文件）的行为、实现与回归验证。

> 修订说明：上一版实现了 `j`/`k`、普通 `o` 折叠文件所在目录、`Ctrl+O` 激活与旧的首字母 typeahead。本次按新需求改为：
> 1. 移除旧的首字母 typeahead；普通字母键不再作为首字母跳转，改为按 `/` 进入搜索输入模式。
> 2. `/` 搜索按子串（不区分大小写）匹配文件/目录显示名，匹配范围包含折叠目录内的隐藏项；查询实时显示在 `EXPLORER` 标题栏（`EXPLORER /<query>`），首个匹配自动展开、选中并居中；输入态支持 Backspace 编辑，Enter 确认后 `n` 下一个、`p` 上一个（回绕），`Esc` 取消搜索模式。
> 3. 新增 `h` 折叠选中文件夹、`l` 展开选中文件夹；`j`/`k` 继续上下移动一行。`o`/`Ctrl+O`/`Enter` 行为保持不变。
> 4. 选中文件时 `h` 折叠文件所在目录并选中该目录行；打开文件时自动展开所在目录并在 Explorer 视口中居中；当前打开的文件行及其父目录行持续高亮（树未聚焦时也可见），点击文件同样更新高亮。

相关代码与文档：

- 按键处理：`src/app/explorer.rs::handle_tree_key`、`handle_tree_search_key`
- 文件树操作：`src/widgets/file_tree/navigation.rs`（`begin_search`、`search_push`、`search_backspace`、`confirm_search`、`cancel_search`、`search_step`、`search_matches`、`center_selected`、`collapse_selected`、`expand_selected`、`collapse_selected_file_folder`、`activate`、`move_up`、`move_down`、`reveal_path`）
- 搜索状态与标题渲染：`src/widgets/file_tree.rs`（`TreeSearch`、`FileTree::search`）、`src/widgets/file_tree/roots.rs`（`set_root` 清空搜索）、`src/widgets/file_tree/drawing.rs`（`EXPLORER /<query>` 标题）
- 排序与折叠链辅助：`src/widgets/file_tree/listing.rs::sort_entries`、`folded_chain`（`FoldedChain`）
- 按键路由：`src/app/key_input.rs`（`Pane::Tree` 分支、`sidebar_text_input_active`、树专用谓词）
- F1 快捷键表：`src/widgets/shortcuts.rs`（Explorer 分组）
- 键位文档：`docs/KEYBINDINGS.md`（Explorer 表格）
- key-ledger 金标：`src/app/tests/golden/key-ledger.txt`（`explorer | d` 与 `explorer | n` 不再是首字母跳转，恢复为无效果；F1 新增 `Type` 行说明 `/` 搜索）
- 真实 PTY 回归：`docs/explorer_keyboard_pty_test.py`（复用 `docs/vim_pty_test.py` 的 `RealCroftPty`）

## 1. 需求

1. Explorer 聚焦时，`j` / `k` 上下移动选中行；`h` 折叠当前选中的文件夹（选中文件时折叠文件所在的直接父文件夹并选中该文件夹行）；`l` 展开当前选中的文件夹。
2. 普通无修饰 `o`：选中的是文件时不打开文件，折叠该文件所在直接父文件夹并选中该文件夹行；选中的是文件夹时无动作。
3. `Ctrl+O` 打开选中文件为预览标签并聚焦编辑器（文件夹展开/折叠）；`Enter` 以固定标签打开文件并聚焦编辑器，`Ctrl+Enter` 行为不变。单击文件/`→` 预览文件并保持 Explorer 焦点（上下移动继续跟随预览），双击以固定标签打开并聚焦编辑器（与 main 的预览跟随行为一致）。
4. `/` 进入搜索模式：
   - 输入 `<xx>` 搜索显示名称中包含 `xx` 的文件/目录条目（不区分大小写，包含折叠目录内的隐藏条目）；
   - 在 `EXPLORER` 标题栏显示搜索词；
   - 首个匹配自动展开并居中显示；
   - 回车确认后，`n` 跳到下一个匹配、`p` 跳到上一个匹配（到两端回绕）；
   - `Esc` 取消搜索模式并清除标题栏搜索词。
5. 打开文件（点击/Enter Explorer、Go to File、切换标签、搜索结果、终端链接、启动 `--open-file` 等）时，如果它位于折叠目录中，自动展开其所有父目录（含折叠的根行与 compact 链），并将该文件行在 Explorer 视口中居中显示。
6. 当前打开的文件行及其所在目录行使用强调色带高亮，树失去键盘焦点（编辑器聚焦）时仍保持可见；通过鼠标单击/双击 Explorer 文件打开后同样高亮新文件及其目录，其中单击只预览并保留树焦点，双击才把焦点交给编辑器。

## 2. 行为定义

### 2.1 `j` / `k` / `h` / `l`

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦时生效。
- 仅当 `KeyCode` 为小写 `'j'`/`'k'`/`'h'`/`'l'` 且没有任何修饰键（`key.modifiers.is_empty()`）时触发：
  - `j` → `FileTree::move_down()`（下移一行，到底部停止）；
  - `k` → `FileTree::move_up()`（上移一行，到顶部停止）；
  - 选中节点是已展开文件夹：`h` → `FileTree::collapse_selected()`（折叠它并保持选中该文件夹）；已折叠文件夹或空树无动作。
  - 选中节点是文件：`h` → `FileTree::collapse_selected_file_folder()`（折叠该文件所在的直接父目录，把 `selected`/`anchor` 移到该父目录行，清空 `marked` 并滚动使其可见）；文件直接位于工作区根下时折叠根行并选中根行。
  - `l` → `FileTree::expand_selected()`（选中的是已折叠文件夹时展开并加载子项；文件或已展开文件夹无动作）。
- `j`/`k` 与方向键 `↑`/`↓` 一致：重置 anchor、清空多选标记（`marked`）。
- 在文件夹上按 `h`/`l` 不改变选中行本身；在文件上按 `h` 会把选区移到文件所在的父文件夹行（与 `o` 一致，但 `h` 在文件夹上折叠文件夹本身，而 `o` 在文件夹上无动作）。与 `←`/`→` 的差别：`←` 在文件上无动作，`→` 在选中文件时仍执行预览。
- 带 `CONTROL` / `ALT` / `SUPER` 的 `j`/`k`/`h`/`l` 不触发；`Shift`+字母也不触发（旧的首字母 typeahead 已移除）。

### 2.2 普通 `o`

- 仅当 `KeyCode` 为 `'o'` 且 `key.modifiers.is_empty()` 时触发，调用 `FileTree::collapse_selected_file_folder()`：
  - 选中节点是文件：取其 `path.parent()`，通过 `row_of` 找到父目录对应的显示行（兼容 compact folder 行），折叠该行、把 `selected`/`anchor` 设为该行、清空 `marked` 并滚动使其可见。
  - 文件直接位于工作区根目录下时，折叠根行并选中根行。
  - 选中节点是文件夹（或空树）时返回 `false`，不做任何动作。
- 不打开文件、不切换焦点到编辑器、不修改编辑器状态。
- `Ctrl+O`、`Alt+O`、`Super+O` 不进入此分支。

### 2.3 鼠标点击、`→`、`Enter` 与 `Ctrl+O`

- **鼠标单击文件**：调用 `open_explorer_file(path, false)` 以 `open_preview` 打开预览标签，成功打开后保留 Explorer 的键盘焦点（`focus_pane(Pane::Tree)`）并置 `explorer_preview_on_move = true`；随后用 `↑`/`↓`（以及 `j`/`k`）改变选区时会自动预览新选中的文件，直到双击/`Enter` 以固定标签打开（或关闭预览）。
- **鼠标双击文件**：调用 `open_explorer_file(path, true)` 以 `open_pinned` 打开固定标签，并把焦点交给编辑器（`focus_pane(Pane::Editor)`），同时关闭预览跟随。
- **`→`（Right）**：在文件上调用 `open_explorer_file(path, false)`，行为与单击相同（预览且焦点留在 Explorer）；在文件夹上展开该文件夹。
- **`Enter`**：调用 `open_explorer_file(path, true)`，以固定标签打开并聚焦编辑器；文件夹展开/折叠。
- **`Ctrl+O`**：`KeyCode::Char('o')` 且 `key.modifiers == KeyModifiers::CONTROL` 时调用 `activate_tree_selection(false)`：文件夹展开/折叠并保留 Explorer 焦点；文件用 `open_preview` 打开预览标签并聚焦编辑器（`focus_pane(Pane::Editor)`）；打开失败显示 `Error: ...`。
- `Ctrl+Shift+O`（修饰键不完全等于 `CONTROL`）、`Alt+O`、`Super+O` 不触发树激活。
- `Ctrl+Enter` 仍以固定标签（`open_pinned`）打开文件并聚焦编辑器。

### 2.4 `/` 名称搜索

- 触发：`handle_tree_key` 顶层先检查搜索状态。空闲时按无修饰 `/` 调用 `FileTree::begin_search()`，创建 `TreeSearch { query: "", input: true }`。
- 标题显示：`FileTree::draw` 在有活动搜索时把标题渲染为 ` EXPLORER /<query> `（实际标签为 ` {EXPLORER} /{query} `），聚焦时继续绘制焦点实线；取消搜索后恢复原 `EXPLORER` 标题。
- 输入态（`search_input_active()`）按键全部由 `handle_tree_search_key` 消费：
  - 可打印字符（不带 `CONTROL`/`ALT`/`SUPER`，允许 `SHIFT`）追加到查询并立即搜索；
  - `Backspace` 删除查询最后一个字符并重算（在树删除判定 `is_delete_node_key` 之前消费，不会触发移到回收站确认）；
  - `Enter` 确认：空查询直接关闭搜索；非空查询结束输入态但保留搜索态（供 `n`/`p` 步进）；
  - `Esc` 取消搜索并关闭；
  - 其它按键在输入态被吞掉，不会触发树导航/激活/删除。
- 匹配规则：
  - 查询对名称做 Unicode 小写后的大小写不敏感子串匹配（`name.to_lowercase().contains(needle_lower)`）；
  - 文件与已展开目录行按 `Node::label_cow()` 匹配（compact row 为完整合并标签，如 `outer/inner`）；
  - 未展开的目录行按整条 compact 折叠链匹配：`FoldedChain::folders` 保存从顶层目录到最深层目录的全部目录名（浅层在前），逐段匹配链上的每个目录名（包括初始未显示、被折叠进去的中间目录，例如初始只显示 `outer` 的折叠行折叠了 `outer/inner`，搜索 `inner` 必须命中），也会匹配用 `/` 连接的合并标签；单段命中时定位到该级目录（浅层优先，`reveal_path` 只展开其上方的折叠行），跨段合并标签命中时定位到最深目录；
  - 隐藏子树探测对每个隐藏目录同样按整条 compact 链匹配（自身名、被折叠的中间目录名与合并标签），隐藏文件按文件名匹配；每个条目最多产生一个匹配，保持显示顺序；compact folder 探测复用只读 `folded_chain`/`sort_entries`，与展开后的实际显示顺序一致；符号链接目录不递归，`files_exclude` 规则仍生效；
  - 匹配按显示顺序收集：逐行遍历可见节点，若节点是未展开目录，先加入该行/链的匹配，再前序深度优先收集其隐藏子树；否则按节点自身标签匹配；
  - 查询为空时匹配列表为空。
- 首个匹配：每次查询变化后 `search_apply_query` 取匹配列表第一个路径，调用 `reveal_path` 展开其沿途祖先并选中该行，再调用 `center_selected` 把选中行放到视口中间（受树总行数与视口高度夹紧；视口高度为 0 时只选中不滚动）；无匹配时选区和展开状态保持不变。
- 确认态（搜索仍活动但 `input == false`）：
  - 每次 `n` / `p` 都按当前树重新计算匹配列表（`search_matches(query)`），不缓存过期路径；用当前选中行索引与 `row_of(target)` 对齐位置（`row_of` 通过 `Node::shows` 识别 compact 行的全部折叠路径），因此 `l` 展开 compact 行导致行路径从 `outer` 变为 `outer/inner`、或手动折叠/展开后，仍能从当前行正确定位并前进/回退；
  - `n` 调用 `search_step(true)`：从当前选中匹配的下一项开始，到末尾回绕到第一项；当前选中不在匹配列表中时从第一项开始；
  - `p` 调用 `search_step(false)`：上一步进，到开头回绕到最后一项；当前选中不在匹配列表中时从最后一项开始；
  - `Esc` 调用 `cancel_search()` 关闭搜索并清除标题查询；
  - 其它普通树按键不被拦截，继续按原逻辑工作（例如 `j`/`k`/`h`/`l`/`o`/`Enter`/`Ctrl+O`）；在确认态再次按 `/` 会重新开始一个空查询的新搜索。
- 搜索状态生命周期：`set_root`（切换/重新加载工作区根）会清空 `search`；`cancel_search` 也清空。搜索选中/展开不会修改任何文件内容。

### 2.5 活动文件/目录高亮与自动展开居中

- 同步来源：`Editor::path`（活动标签的文件路径）。`App::sync_explorer_active_file()` 将它与 `FileTree::active_file()` 比较：
  - 不同则更新 `FileTree::active_file`（`None` 表示当前标签没有路径，清除高亮）；
  - 新路径存在时调用 `FileTree::reveal_path_centered(path)`：展开其所属工作区根与所有祖先目录（支持折叠根和 compact 折叠链），选中该文件行，并把该行放到树视口中间（`selected - viewport/2`，按 `max_scroll` 夹紧）；
  - 相同则直接返回，不做任何展开、选中或滚动，因此用户手动折叠活动文件所在目录或滚动树之后，后台同步不会重新弹开或把视图拉回。
- 同步调用点：`sync_explorer_panels()`（每个后台 tick）与 `render_explorer_sections()`（绘制前，保证延迟输入帧也同步）；所有文件切换（点击/Enter、Go to File、切换标签、搜索结果、终端链接、启动恢复等）最终都在下一 tick 或重绘前经同一方法收敛。`set_root` 清空 `active_file` 与待居中状态。
- 延迟居中：若树尚未绘制（`last_inner.height == 0`，如首帧或侧栏隐藏），`center_selected()` 仅置位 `center_pending`；`FileTree::draw` 在首次知道 `visible_height` 时执行居中并清除该标志。
- 高亮行：
  - 活动文件行：`!node.is_dir && node.path == active_file`；
  - 活动目录行：`node.is_dir && node.shows(active_file.parent())`（`Node::shows` 兼容 compact 折叠链行）；只高亮直接父目录，不逐个高亮全部祖先。
- 高亮样式：
  - `surfaces` 主题（默认 Dark 2026 / Croft Loch 等）：活动文件行用 `lerp(chrome, accent, 0.34)` 整行底色、名称 `BOLD`，并在最左 padding 列绘制 `ROW_BAR`（`▎`，前景 accent）；活动目录行用 `lerp(chrome, accent, 0.16)` 底色、不加 bar，且底色只铺内容区、不覆盖 pane 左边框列（避免 256 色下边框 hairline 与底色同槽坍缩）；在 16 色终端（例如 `TERM=xterm` 被 `ColorDepth::detect` 判为 `Ansi16`）下，上述深色 accent tint 会与 pane chrome 同量化到 ANSI Black，因此活动文件/目录、聚焦选中行与未聚焦选中行的底色改用可见的 ANSI 色带（深色主题为 ANSI Blue；浅色主题选择与拟合后的 pane chrome 不同的浅色 ANSI 槽，即 White 或 Gray），活动文件/聚焦选中仍保留 `ROW_BAR` 与名称 `BOLD`，未聚焦选中行走无 bar 的内容区色带；truecolor/256 色终端继续使用主题 tint；
  - boxed/gradient 主题（Croft Dark Blue / Croft Black 等）：活动文件行用该主题的 `sel_bg`，活动目录行用 `mark_bg`；活动文件名称同样 `BOLD`；
  - 优先级：拖放目标 > 树聚焦的选中行（树内 `focused_selection_fill`，accent 46% band + bar，文件名称 `BOLD`） > 活动文件行 > 活动目录行 > 未聚焦选中行（neutral 7% lift，仍走全局 `paint_selected_row`） > marked > hover。因此树未聚焦时（例如点击文件后焦点交给编辑器），活动文件和目录仍保持明显的高亮；树聚焦且选中别的行时，焦点选区仍是最强的标记；
  - 对比度：truecolor/256 色下高亮带上的名称与 git 状态字经过 `legible_row_ink`（基于 `surface::legible_ink`）向 `strong` 提亮至至少 4.5:1，保留被忽略/状态色的色相；16 色下带底是命名 ANSI 色，`ColorDepth::readable_fg_against` 按最终拟合后的底色重新选择前景，名称、git 状态字、图标、chevron、agent/root 标记与 badge 全部保证 ≥4.5:1（近中性色优先灰阶，红色 Deleted/Conflicted 在 Blue 带上会提升为可读的 Yellow），`fit_buffer` 仅在 `fg==bg` 时救场的限制不再导致高亮行文字不可读。

## 3. 实现要点

1. `src/widgets/file_tree.rs`：新增私有 `TreeSearch { query, input }` 与 `FileTree::search: Option<TreeSearch>` 字段并在构造函数初始化；`roots.rs::set_root` 清空搜索。
2. `src/widgets/file_tree/listing.rs`：`FoldedChain` 新增 `folders: Vec<PathBuf>`，`folded_chain` 沿着单子目录向下折叠时保存每级目录路径（浅层到最深层，长度 `folded + 1`），供 `fold()` 与搜索共用。
3. `src/widgets/file_tree/navigation.rs`：
   - 删除旧的 `typeahead_select`、`select_typeahead_row`、`typeahead_visit_row`、`first_match_in_collapsed_dir`、`first_initial_match_in_entries`、`initial_matches`、`path_initial_matches` 等首字母 typeahead 实现；
   - 新增搜索 API：`begin_search`、`search_input_active`、`search_active`、`cancel_search`、`confirm_search`、`search_push`、`search_backspace`、`search_step`、`center_selected`；
   - 私有辅助：`search_apply_query`、`search_matches`、`collect_search_matches`、`collapsed_chain`（返回按显示顺序排好 entries 的 `FoldedChain`），以及模块级 `chain_match_target`（链上单段名/合并标签匹配与目标路径）、`path_name_matches`、`contains_case_insensitive`；
   - `expand_selected`/`collapse_selected` 已存在，直接供 `l`/`h` 与方向键共用；`reveal_path` 仍负责展开祖先、处理多根和 compact folder 行并选中目标。
4. `src/widgets/file_tree/drawing.rs`：有活动 `search` 时把标题标签切换为 `" {tr_label} /{query} "`；无搜索时沿用原定长栈缓冲区标题路径。
5. `src/app/explorer.rs`：
   - `handle_tree_key` 顶层先调用 `handle_tree_search_key`；输入态消费所有按键，确认态仅消费 `Esc`/`n`/`p`；
   - `j`/`k` 分支之后新增 `h` → `collapse_selected()`、`l` → `expand_selected()`、`/` → `begin_search()`；
   - 删除旧的 `apply_tree_typeahead`，并移除旧的无修饰字符 typeahead 分支。
6. `src/app/key_input.rs`：
   - `sidebar_text_input_active` 在 `SidebarView::Explorer` 时返回 `self.tree.search_input_active()`，因此 Vim 模式下搜索输入态的 `Ctrl+W` 不触发 `vim_pane_keys` 窗口前缀，而是被搜索输入消费；
   - 更新 `is_delete_node_key` 文档注释：搜索输入态在删除键判定前消费 Backspace，普通树状态 Backspace 仍进入回收站确认。
7. `src/widgets/shortcuts.rs`（F1 Explorer 分组）：新增 `Type` 行描述 `/` 搜索、Enter 确认、`n`/`p` 步进、Esc 取消与 Backspace 编辑；`Left` 描述补充 `h`/`l`。不把裸字母作为独立广告 chord，避免 key-ledger 在其他上下文按压裸字母产生副作用。
8. 文档与清单：
   - `docs/KEYBINDINGS.md` Explorer 表格：更新 `j`/`k` 行，删除旧“Type a letter”说明，新增 `/` 搜索、搜索中 Enter/`n`/`p`/`Esc`/Backspace、`←`/`h` 与 `l` 行；
   - `docs/VIM_TESTING.md`：更新 `docs/explorer_keyboard_pty_test.py` 的覆盖说明；
   - `scripts/split_manifest.tsv`：删除已移除的 `apply_tree_typeahead` 条目；`scripts/split_file_tree_manifest.tsv`：登记新增的 `TreeSearch`。
9. 发布说明：删除 `src/release_notes/unreleased/explorer-o-typeahead.md` 中已过时的旧首字母 typeahead 行（保留上一轮 `o`/`Ctrl+O` 行），并新增 `src/release_notes/unreleased/explorer-vim-search.md` 记录本次 `/` 搜索（含 compact 折叠链）与 `h`/`l`/`j`/`k` 导航。
10. 测试：
   - `src/widgets/file_tree/tests.rs`：以 `slash_search_matches_substrings_centers_first_and_cycles`、`slash_search_expands_only_folders_with_hidden_matches`、`slash_search_expands_compact_folders_to_hidden_match` 替换旧 typeahead 单元测试，并新增 `slash_search_matches_compact_chain_middle_directory`（未展开 compact 链中间目录名/合并标签命中）与 `slash_search_step_after_expanding_compact_folder_match`（确认→展开 compact 行→`n` 前进/`p` 回退不卡住、折叠后再前进）；覆盖子串/大小写、标题显示、居中、Backspace、确认态 n/p 回绕、取消、隐藏目录按匹配展开、无匹配不展开、折叠根行与 compact folder 链。
   - `src/app/tests/explorer.rs`：以 `tree_slash_search_centers_first_match_and_n_p_escape`、`tree_slash_search_collapsed_folders_expands_only_matches`、`tree_h_l_collapse_and_expand_selected_folders` 替换/补充旧 typeahead 测试；更新 `j`/`k` 测试去掉 Shift+字母 typeahead 断言；更新 `o` 测试去掉 `Shift+O` typeahead 断言。
   - `src/app/tests/vim.rs`：新增 `vim_ctrl_w_leaves_explorer_search_input_alone`，验证 Vim 模式下搜索输入态 `Ctrl+W` 不武装窗口前缀且下一个字符仍进入查询。
   - `src/app/tests/golden/key-ledger.txt`：`explorer | d`、`explorer | n` 与 `explorer | ctrl+d d` 的效果改为不再触发旧首字母跳转（`ctrl+d d` 只保留 compare-anchor 状态）；新增 `# not pressed | F1 Explorer | Type | typing, not a chord`。
11. `docs/explorer_keyboard_pty_test.py`：真实 PTY 流程覆盖 `/deep` 命中未展开 compact 链中的 `deep` 目录并展开显示 `target.txt`、`/delta` 确认并 `l` 展开后 `n` 前进到 `delta-file.txt` 并由 `Ctrl+O` 打开（`delta-file-opened`）、重新折叠 `delta/deep` 后 `/target` 命中隐藏项、`/needleX` 搜索输入态按 `Ctrl+W` 后下一字符 `y` 仍追加为 `/needleXy` 再 Backspace 回退，以及 `/alpha`、`l`/`j`/`o`/`l`、`Ctrl+O`、`k`/`h`/`l`、`n`/`p` 循环、`Esc` 取消等既有流程。
12. 活动文件同步与高亮：
   - `src/widgets/file_tree.rs`：`FileTree` 新增 `active_file: Option<PathBuf>`、`center_pending: bool`、`color_depth: ColorDepth`（默认 `TrueColor`）并在构造函数初始化；
   - `src/widgets/file_tree/decorations.rs`：`set_active_file` / `active_file`；
   - `src/widgets/file_tree/navigation.rs`：新增 `reveal_path_centered`；`center_selected` 在 `last_inner.height == 0` 时置 `center_pending`；`collapse_all`/`roots.rs::set_root` 清除待居中状态；
   - `src/widgets/file_tree/drawing.rs`：`ACTIVE_FILE_TINT = 0.34`、`ACTIVE_FOLDER_TINT = 0.16`、`FOCUSED_SELECTION_TINT = 0.46`、`active_file_fill`/`active_folder_fill`/`focused_selection_fill`、`legible_row_ink`、`ansi16_row_bg`/`emphasized_row_bg`（`Ansi16` 下 `ansi16_row_bg` 委托 `surface::ansi16_surface_band(t, t.chrome())`：深色主题返回 `Color::Blue`，浅色主题在 `t.lift == (0,0,0)` 时返回与拟合 chrome 不同的浅色槽 White/Gray）、`paint_row_band`；当前文件名与树聚焦选中的文件名使用 `Modifier::BOLD`；非 16 色下高亮行的名称与 git 状态字走 `legible_row_ink`，16 色下 `row_ink` 走 `ColorDepth::readable_fg_against` 且 `band_ink` 把同一可读前景应用到高亮行的图标/chevron/标记；未聚焦选中行在 16 色下也绘制可见色带（无 bar）；绘制时按上述优先级选择高亮带；`draw` 在 `center_pending` 时按首次绘制的视口居中；
   - `src/color_depth.rs`：新增 `shown_rgb`（拟合后实际 RGB）与 `readable_fg_against`（按指定底色在当前色深调色板里选满足 `MIN_TEXT_CONTRAST = 4.5` 的最近前景，近中性原色优先灰阶候选），供 16 色高亮带前景使用；
   - `src/app/explorer.rs`：`render_explorer_sections` 开头把 `self.tree.color_depth = self.color_depth` 同步给树；`sync_explorer_active_file`、`sync_explorer_panels` 与 `render_explorer_sections` 调用、`h` 键先尝试 `collapse_selected_file_folder()` 再回落到 `collapse_selected()`；`open_explorer_file(path, pin)` 统一处理单击/双击/`→`/`Enter`（`pin=false` 预览并留树焦点，`pin=true` 固定标签并聚焦编辑器），`preview_selection_on_move(previous)` 供 `↑`/`↓`/`j`/`k` 在预览跟随态刷新预览，`activate_tree_selection(false)` 处理 `Ctrl+O`；
   - 显式打开/定位文件的调用点（`search.rs` 的 Go to File 选择、`terminal_tools.rs` 的终端链接`open_at`、`breadcrumbs.rs` 的 `open_crumb_file`、`editor_tabs.rs` 的 `reopen_closed_tab`/`reveal_in_explorer`）统一改为 `reveal_path_centered`，确保即使打开的正是已激活文件也会展开并居中；
   - `docs/vim_pty_test.py`：`RealCroftPty` 新增逐格 SGR 前景/背景记录（`style_grid`、`_apply_sgr`、`cell_style`），供真实 PTY 颜色断言；
   - `docs/explorer_keyboard_pty_test.py`：新增 `run_active_file_reveal_and_highlight`，用真实 Ctrl+P、`h`/`l`、SGR 鼠标点击与颜色断言验证启动定位、Go to File 打开折叠目录文件后自动展开并居中、`h` 在文件上折叠父目录、点击文件后高亮移动到新文件及其目录。

## 4. 边界与风险

- **`h`/`l` 的文件语义**：选中文件时 `h` 折叠该文件所在直接父目录并选中父目录行（与 `o` 相同）；`l` 在文件上无动作；若要折叠目录本身（且不改变选区）在目录上按 `o` 无效、按 `h` 折叠；要预览/打开文件使用 `→`/Enter/`Ctrl+O`。
- **活动文件同步只在路径变化时展开/居中**：`sync_explorer_active_file` 以 `Editor::path` 是否变化为触发条件；用户手动折叠活动文件所在目录或滚动视图后，不会因为后续 tick/重绘而被强制展开或拉回居中。切换到另一文件再切回时才会重新展开并居中。
- **活动目录高亮范围**：仅直接父目录行高亮，不把全部祖先目录都染色；compact 行通过 `Node::shows` 匹配父目录。
- **居中夹紧与首帧**：目标行靠近树顶/底部时居中会被 `0..=max_scroll` 夹紧；树尚未绘制时（`last_inner.height == 0`）把居中推迟到首次 `draw`。
- **鼠标点击文件**：单击文件只预览并保持 Explorer 焦点，树仍聚焦且选中行与活动文件行重合，使用树聚焦选区样式（accent 色带 + `▎`），上下移动继续跟随预览；双击/`Enter` 以固定标签打开并把焦点交给编辑器，此时活动文件样式优先于未聚焦的灰色选中，编辑器中当前文件在 Explorer 中仍然明显高亮。
- **修饰键识别**：`Ctrl+O` 要求 `modifiers == CONTROL`；`Ctrl+Shift+O`、`Alt+O`、`Super+O` 不触发。`j`/`k`/`h`/`l`/`o`/`/` 要求无修饰键。
- **搜索输入优先**：`/` 进入输入态后，`h`/`l`/`j`/`k`/`n`/`p` 等字符作为查询内容输入，不触发树动作；`Backspace` 编辑查询而不是移到回收站；`Esc` 优先取消搜索而不是清除多选。
- **逐字符搜索的增量效果**：每输入一个字符立即重算并展开首个匹配的祖先。若中途某前缀匹配了隐藏项而后继续输入变成无匹配，之前展开的目录不会自动折叠（搜索不会撤销用户的展开状态）；这是实时搜索的正常行为。无任何前缀匹配时不会展开目录。
- **同步探测成本**：为把折叠目录内的隐藏匹配纳入显示顺序，需要同步读取折叠目录子树（`read_entries` 过滤 `files_exclude`，不跟随符号链接目录）。极深的折叠大目录可能带来一次性读取开销。
- **compact folder**：初始未展开的折叠行只显示链顶目录名（例如 `outer` 折叠 `outer/inner`），中间单链目录没有独立行；但搜索按完整链匹配（链上每级目录名与 `outer/inner` 合并标签），搜索 `inner` 会展开外层折叠并选中 `outer/inner` 行，搜索跨段标签 `outer/inner` 也会命中并展开整条链；已展开后再折叠的行显示完整合并标签，链路依然参与匹配。
- **多工作区根**：探测从各根下的真实目录路径进行；`reveal_path` 按最长前缀找到所属根，保持多根既有行为。
- **确认态搜索与普通树操作共存**：确认后仅拦截 `n`/`p`/`Esc`，其它树键继续可用；每次 `n`/`p` 按当前树重新计算匹配，并用 `row_of` 的当前行身份定位（`Node::shows` 识别 compact 行折叠的全部路径），因此展开/折叠 compact 行导致 `Node.path` 变化、或外部刷新改变树结构后也不会卡在同一行；没有匹配或无法定位目标时保持选区。按 `/` 可重新开始搜索；`set_root` 或 `Esc` 清空搜索状态。
- **Vim 模式与 `Ctrl+W`**：Explorer 的 `/` 搜索输入态被 `sidebar_text_input_active` 当作侧栏文本输入（仅输入态；确认后恢复普通树状态），所以 Vim 的 `Ctrl+W` 窗口前缀不会抢走输入或把下一个查询字符当作窗口方向键。
- **F1 与 key-ledger**：不把裸 `/`、`h`、`l`、`n`、`p` 或 `o` 作为独立广告 chord；搜索说明通过 `Type` 行（not pressed 分类）与既有条目描述呈现。

## 5. 验证结果（2026-12-22）

- **构建**：`cargo build --bin croft` 成功。
- **真实 PTY**（最新二进制，真实字节流）：
  - `python3 docs/explorer_keyboard_pty_test.py` → `EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0。
  - 既有流程覆盖：初始只显示 `delta` 的 compact 链通过 `/deep` 命中被折叠的 `deep` 目录，展开并显示隐藏的 `target.txt`，`h` 折叠后 `/target` 仍能命中隐藏目标（`omega/echo.txt` 保持折叠）；`/delta` 确认后 `l` 展开（路径变为 `delta/deep`），按 `n` 前进到根文件 `delta-file.txt` 并由 `Ctrl+O` 打开验证编辑器内容 `delta-file-opened`（不卡在原行）；`/needleX` 输入态发送 `Ctrl+W` 后输入 `y`，标题变为 `EXPLORER /needleXy`，两次 Backspace 回到 `/needle`（Vim 窗口前缀不抢输入），首个匹配 `needle-match.txt` 居中显示；Enter 确认后 Esc 取消、`/alpha` 定位、`l` 展开 `alpha`/`j`/普通 `o` 折叠且不打开/`l` 再展开、`j` 后 `Ctrl+O` 打开并验证编辑器获得键盘、`k`/`h` 折叠/`l` 展开、`/target` 后 Enter、`n` 切到 `zebra-target.txt` 并由 `Ctrl+O` 打开、`p` 切回 `delta/deep/target.txt` 并由 `Ctrl+O` 打开、`Esc` 清除 `/target`；所有文件内容未被修改，退出码 0。
  - 新增 `run_ansi16_active_file_highlight`：真实环境设为 `TERM=xterm` 且移除 `COLORTERM`（`RealCroftPty` 新增 `env_overrides`），走 `ColorDepth::detect` 的 16 色路径；验证 `--open-file` 打开 `beta/bravo.txt` 时活动文件行与 `beta` 目录行底色为 ANSI Blue（`ansi4`）、普通行保持 `ansi0`；真实 SGR 点击展开 `gamma` 并点击 `clicked.txt` 后活动高亮移动到 `clicked.txt` 与 `gamma` 且仍为 `ansi4`；随后 `F6` 两次聚焦树并 `k` 选到 `bravo.txt`，验证聚焦选中行仍为 `ansi4` 且带 `▎`；再点击编辑器使树失焦，验证选中行仍为 `ansi4` 但保留 `▏` 边框而不是 bar，活动文件仍高亮；退出码 0。
  - 新增 `run_active_file_reveal_and_highlight` 覆盖：启动时编辑器聚焦，其顶部焦点规则从正文到 minimap 列直到窗口右缘整条为 accent `#3994bc`；`--open-file` 启动打开 `beta/bravo.txt` 后自动展开 `beta`、`bravo.txt` 行活动高亮（`#244352` + 左侧 `▎`）且 `beta` 行目录高亮（`#1e2e35`）、普通行保持 `#191a1b`；`Ctrl+P` 打开未展开 compact 链中的 `delta/deep/target.txt` 后目录自动展开、`target.txt` 行位于树视口正中、父目录行同步高亮；按 `F6` 聚焦底部终端面板时其顶部焦点规则整条保持 accent `#3994bc`（覆盖 120 列宽度的右端，不再渐隐到 hairline），再按 `F6` 聚焦树时标题右侧焦点规则同样整条为 accent；聚焦树后选中文件按 `h` 折叠所在目录并选中目录行、`l` 展开，`j` 选回文件再按 `h` 再次折叠；真实 SGR 鼠标点击展开 `gamma` 后单击 `clicked.txt`：编辑器打开预览、目录自动展开居中、活动高亮移动到 `clicked.txt` 与 `gamma`，但因单击保留树焦点而使用树聚焦选区带；再按 `Enter` 以固定标签打开并聚焦编辑器，高亮仍保留在 `clicked.txt` 与 `gamma`；所有文件内容未被修改，退出码 0。
- **定向单元测试**：
  - `cargo test --bin croft -- --test-threads=4 widgets::file_tree color_depth`：**55 passed, 0 failed**（含 `active_file_and_its_folder_are_highlighted_on_surfaces_and_boxed_themes`、`active_and_selected_bands_keep_dim_name_inks_legible`、`ansi16_highlight_bands_use_visible_ansi_fill`（验证 16 色下活动文件/目录、聚焦与失焦选中行、ignored 与 6 种 git 装饰行的名称/图标/badge/chevron 全部 ≥4.5:1、truecolor 保持主题 tint）、`ansi16_light_surfaces_bands_use_light_fill_and_dark_ink`（用 `theme::test_light_surfaces_theme()` 的 `paper` 浅色 surfaces 主题验证色带为与拟合 chrome 不同的 White/Gray 且深色前景 ≥4.5:1）、`reveal_path_centered_centers_now_and_defers_until_painted`；`redrawing_the_file_tree_makes_no_heap_allocations` 在设置活动文件后仍为 0 分配）。
  - `cargo test --bin croft -- --test-threads=4 app::tests::golden widgets::file_tree widgets::surface widgets::search::tests app::tests::explorer app::tests::editor_view widgets::command_palette widgets::path_picker color_depth`：最终重跑 **230 passed, 0 failed**。
  - `cargo test --bin croft -- --test-threads=4 app::tests::explorer`：**59 passed, 0 failed**（更新 `tree_h_l_collapse_and_expand_selected_folders` 验证文件上 `h` 折叠父目录、根文件上 `h` 折叠根行、`l`/修饰键无动作；新增 `opening_nested_file_expands_centers_and_tracks_the_active_file`）。
  - `cargo test --bin croft -- --test-threads=4 vim_ctrl_w`：**10 passed, 0 failed**。
  - `cargo test --bin croft -- --test-threads=4 widgets::shortcuts`：**15 passed, 0 failed**（更新 F1 Explorer 中 `h`/`l` 说明）。
  - `cargo test --bin croft -- --test-threads=4 widgets::surface`：**10 passed, 0 failed**（更新 `focus_rule_pane_top_and_seams_respect_titles_and_theme`，断言焦点规则起点、中段和末端均为 accent）。
  - 焦点规则相关定向测试通过：`app::tests::layout::croft_loch_panel_tabs_underline_scrim_and_top_edge`、`app::tests::editor_view::loch_chrome_seam_minimap_column_modal_scrim_and_layout_icons`（新增断言：聚焦编辑器时 minimap 列继续为 accent，Command Palette 打开后与其余顶线一起变为 scrim 后的 hairline）、`widgets::editor::tests::loch_top_seam_and_fold_chevrons_respond_to_focus_caret_and_pointer`、`widgets::file_tree::tests::croft_loch_unboxed_surface_type_ramp_and_focus_selection`。
  - `cargo test --bin croft -- --test-threads=4 app::tests::golden`：**28 passed, 0 failed**（刷新活动文件行 `▎`/强调色带与目录色带的 workbench 及各主题/确认框、命令面板、Quick Open、设置编辑器等背景场景 golden，以及聚焦面板顶部焦点规则从渐隐改为整条 accent、含 minimap 列连续着色的样式摘要）；活动目录行的色带不覆盖 pane 左边框列，因此 256 色 `workbench-256` 的边框 `▏` 保持 `idx236`/`idx234`，不与目录底色同槽坍缩成绿色；16 色 `workbench-16` 的活动目录/文件行底色刷新为 ANSI Blue（`bg=blue`），不再是同于 chrome 的 `bg=black`；该场景的活动文件 `main.rs` 额外带 `GitDecoration::Deleted`，其红色名称/图标/D badge 在蓝色带上被 `readable_fg_against` 提升为可读的 `fg=yellow`，活动目录图标/chevron 为 `fg=gray`，用于 golden 级验证 16 色带前景救援。
  - `cargo test --bin croft -- --test-threads=4 app::tests::settings frame_color_depth theme::tests`：**72 passed**，仅既有缺少 browser-relay 的 `clicking_gear_actions_and_sponsor_palette_command` 失败；`layout`/`editor_view`/`source_control`/`editor`：**638 passed**，仅 3 个既有缺少 `dtach` 的 layout 测试失败。
  - key-ledger：`the_ledger_lists_every_hint_it_does_not_press_and_why`、`every_advertised_chord_does_what_the_ledger_says_in_the_explorer`、`every_advertised_chord_does_what_the_ledger_says_in_the_editor`、`every_advertised_chord_does_what_the_ledger_says_over_a_selection` 均通过（Explorer 初始自动定位活动文件后选区 anchor 随文件同步，更新了对应 11 行 Explorer 标记/选择结果及 editor/selection 的 `ctrl+k e` 行）。
  - 另外运行了 `app::tests::key_ledger`、`app::tests::vim`、`app::tests::palette`、`app::tests::navigation`、`app::tests::search`、`app::tests::tabs`、`app::tests::files`、`app::tests::scm`、`app::tests::problems`、`app::tests::editor_view`、`app::tests::misc`、`app::tests::testing`、`app::tests::codeql`、`app::tests::tick` 等相关模块；本次改动相关断言均通过，其余失败为当前仓库基线与本机环境既有项（`expire_vim_remap` 调用序、dtach/browser-relay 状态、分配预算等，未改动相关文件）。
- **脚本检查**：
  - `python3 scripts/check_doc_ownership.py 340971a88 HEAD`、`python3 scripts/release.py check 340971a88 HEAD` 通过；`python3 scripts/move_items.py --target file_tree --check` 仅剩仓库既有的基线报错（`label_cow`、`FILTER_MATCH_FG`、`push_name_spans`、`render`），本次新增方法未引入新的缺失登记。
