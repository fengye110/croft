# Explorer 键盘导航与搜索（j/k/h/l、o、Ctrl+O、/ 搜索）

本文记录 Explorer 文件树的 `j`/`k`/`h`/`l` 导航、`o` 折叠文件所在文件夹、`Ctrl+O` 激活，以及 `/` 名称搜索（含折叠目录内匹配、首个匹配居中、`n`/`p` 步进与 `Esc` 取消）的行为、实现与回归验证。

> 修订说明：上一版实现了 `j`/`k`、普通 `o` 折叠文件所在目录、`Ctrl+O` 激活与旧的首字母 typeahead。本次按新需求改为：
> 1. 移除旧的首字母 typeahead；普通字母键不再作为首字母跳转，改为按 `/` 进入搜索输入模式。
> 2. `/` 搜索按子串（不区分大小写）匹配文件/目录显示名，匹配范围包含折叠目录内的隐藏项；查询实时显示在 `EXPLORER` 标题栏（`EXPLORER /<query>`），首个匹配自动展开、选中并居中；输入态支持 Backspace 编辑，Enter 确认后 `n` 下一个、`p` 上一个（回绕），`Esc` 取消搜索模式。
> 3. 新增 `h` 折叠选中文件夹、`l` 展开选中文件夹；`j`/`k` 继续上下移动一行。`o`/`Ctrl+O`/`Enter` 行为保持不变。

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

1. Explorer 聚焦时，`j` / `k` 上下移动选中行；`h` 折叠当前选中的文件夹；`l` 展开当前选中的文件夹。
2. 普通无修饰 `o`：选中的是文件时不打开文件，折叠该文件所在直接父文件夹并选中该文件夹行；选中的是文件夹时无动作。
3. `Ctrl+O` 承担 Enter 式激活（打开文件并聚焦编辑器；文件夹展开/折叠）；`Enter` / `Ctrl+Enter` 行为不变。
4. `/` 进入搜索模式：
   - 输入 `<xx>` 搜索显示名称中包含 `xx` 的文件/目录条目（不区分大小写，包含折叠目录内的隐藏条目）；
   - 在 `EXPLORER` 标题栏显示搜索词；
   - 首个匹配自动展开并居中显示；
   - 回车确认后，`n` 跳到下一个匹配、`p` 跳到上一个匹配（到两端回绕）；
   - `Esc` 取消搜索模式并清除标题栏搜索词。

## 2. 行为定义

### 2.1 `j` / `k` / `h` / `l`

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦时生效。
- 仅当 `KeyCode` 为小写 `'j'`/`'k'`/`'h'`/`'l'` 且没有任何修饰键（`key.modifiers.is_empty()`）时触发：
  - `j` → `FileTree::move_down()`（下移一行，到底部停止）；
  - `k` → `FileTree::move_up()`（上移一行，到顶部停止）；
  - `h` → `FileTree::collapse_selected()`（选中的是已展开文件夹时折叠它；文件或已折叠文件夹无动作）；
  - `l` → `FileTree::expand_selected()`（选中的是已折叠文件夹时展开并加载子项；文件或已展开文件夹无动作）。
- `j`/`k` 与方向键 `↑`/`↓` 一致：重置 anchor、清空多选标记（`marked`）。
- `h`/`l` 不改变选中行本身；与 `←`/`→` 的文件夹折叠/展开对应（`→` 在选中文件时仍执行预览）。
- 带 `CONTROL` / `ALT` / `SUPER` 的 `j`/`k`/`h`/`l` 不触发；`Shift`+字母也不触发（旧的首字母 typeahead 已移除）。

### 2.2 普通 `o`

- 仅当 `KeyCode` 为 `'o'` 且 `key.modifiers.is_empty()` 时触发，调用 `FileTree::collapse_selected_file_folder()`：
  - 选中节点是文件：取其 `path.parent()`，通过 `row_of` 找到父目录对应的显示行（兼容 compact folder 行），折叠该行、把 `selected`/`anchor` 设为该行、清空 `marked` 并滚动使其可见。
  - 文件直接位于工作区根目录下时，折叠根行并选中根行。
  - 选中节点是文件夹（或空树）时返回 `false`，不做任何动作。
- 不打开文件、不切换焦点到编辑器、不修改编辑器状态。
- `Ctrl+O`、`Alt+O`、`Super+O` 不进入此分支。

### 2.3 `Ctrl+O` 与 Enter

- `KeyCode::Char('o')` 且 `key.modifiers == KeyModifiers::CONTROL` 时调用 `activate_tree_selection(false)`，与 `Enter` 共用激活流程：
  - 文件夹：`FileTree::activate()` 展开或折叠，焦点留在 Explorer；
  - 文件：`open_preview` 打开预览标签，成功后同步打开文件 mtime、同步状态栏，并把焦点交给编辑器（`focus_pane(Pane::Editor)`）；打开失败显示 `Error: ...`。
- `Ctrl+Shift+O`（修饰键不完全等于 `CONTROL`）、`Alt+O`、`Super+O` 不触发树激活。
- `Enter` 行为不变；`Ctrl+Enter` 仍以固定标签（`open_pinned`）打开文件。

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

## 4. 边界与风险

- **`h`/`l` 的文件语义**：选中文件时 `h`/`l` 无动作；若要折叠文件所在目录使用普通 `o`，要预览文件使用 `→`/Enter/`Ctrl+O`。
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
  - 覆盖：初始只显示 `delta` 的 compact 链通过 `/deep` 命中被折叠的 `deep` 目录，展开并显示隐藏的 `target.txt`，`h` 折叠后 `/target` 仍能命中隐藏目标（`omega/echo.txt` 保持折叠）；`/delta` 确认后 `l` 展开（路径变为 `delta/deep`），按 `n` 前进到根文件 `delta-file.txt` 并由 `Ctrl+O` 打开验证编辑器内容 `delta-file-opened`（不卡在原行）；`/needleX` 输入态发送 `Ctrl+W` 后输入 `y`，标题变为 `EXPLORER /needleXy`，两次 Backspace 回到 `/needle`（Vim 窗口前缀不抢输入），首个匹配 `needle-match.txt` 居中显示；Enter 确认后 Esc 取消、`/alpha` 定位、`l` 展开 `alpha`/`j`/普通 `o` 折叠且不打开/`l` 再展开、`j` 后 `Ctrl+O` 打开并验证编辑器获得键盘、`k`/`h` 折叠/`l` 展开、`/target` 后 Enter、`n` 切到 `zebra-target.txt` 并由 `Ctrl+O` 打开、`p` 切回 `delta/deep/target.txt` 并由 `Ctrl+O` 打开、`Esc` 清除 `/target`；所有文件内容未被修改，退出码 0。
- **定向单元测试**：
  - `cargo test --bin croft -- --test-threads=4 widgets::file_tree`：**40 passed, 0 failed**（含新增的 `slash_search_matches_compact_chain_middle_directory`、`slash_search_step_after_expanding_compact_folder_match` 以及 3 个 `/` 搜索单元测试）。
  - `cargo test --bin croft -- --test-threads=4 app::tests::explorer`：**58 passed, 0 failed**（含新的 `tree_slash_search_centers_first_match_and_n_p_escape`、`tree_slash_search_collapsed_folders_expands_only_matches`、`tree_h_l_collapse_and_expand_selected_folders`，以及更新后的 `j`/`k`/`o`/`Ctrl+O` 用例）。
  - `cargo test --bin croft -- --test-threads=4 vim_ctrl_w`：**10 passed, 0 failed**（含新增 `vim_ctrl_w_leaves_explorer_search_input_alone`）。
  - `cargo test --bin croft -- --test-threads=4 widgets::shortcuts`：**15 passed, 0 failed**（F1 Explorer 新增 `Type` 搜索说明与 `h`/`l` 说明通过）。
  - `cargo test --bin croft -- --test-threads=4 every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`：通过。
  - `cargo test --bin croft -- --test-threads=4 every_f1_row_with_a_key_predicate_names_keys_its_predicate_takes`：通过。
  - `cargo test --bin croft -- --test-threads=4 every_app_keybinding_predicate_is_documented_in_f1`：通过。
  - `cargo test --bin croft -- --test-threads=4 the_ledger_lists_every_hint_it_does_not_press_and_why`：通过。
  - `cargo test --bin croft -- --test-threads=4 every_advertised_chord_does_what_the_ledger_says_in_the_explorer`：通过（更新 `explorer | d`、`explorer | n`、`explorer | ctrl+d d` 后）。
- **脚本检查**：
  - `python3 scripts/check_doc_ownership.py`、`python3 scripts/release.py check`（分支范围）通过；`python3 scripts/move_items.py --target file_tree --check` 中新增 `TreeSearch` 的缺失提示已通过清单登记消除（仍有仓库既有的基线报错）。
