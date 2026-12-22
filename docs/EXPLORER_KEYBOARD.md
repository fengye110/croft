# Explorer 键盘导航与激活（j/k、o、Ctrl+o、首字母 typeahead）

本文记录 Explorer 文件树的 `j`/`k` 导航、`o` 折叠文件所在文件夹、`Ctrl+O` 激活，以及首字母 typeahead（含折叠目录内匹配）的行为、实现与回归验证。

> 修订说明：上一版实现了普通 `o` 激活选中行，并让 Explorer 的 `Ctrl+O` 无动作；typeahead 采用 750ms 时间窗口累积多字符前缀且只搜索可见行。本次按新需求改为：
> 1. 普通 `o` 在选中文件时折叠该文件所在文件夹并把选中移到该文件夹行，不打开文件；选中文件夹时普通 `o` 无动作。原 `o` 的“打开文件/展开折叠目录”行为移到 `Ctrl+O`。
> 2. 首字母 typeahead 只匹配每个文件/目录显示名称的首字符；从当前项之后按显示顺序寻找下一个匹配项并支持回绕；折叠目录（及其嵌套子目录）内的匹配项也纳入搜索，只有内部确实存在匹配项的折叠目录才会展开，没有匹配项时保持折叠不动。

相关代码与文档：

- 按键处理：`src/app/explorer.rs::handle_tree_key`、`apply_tree_typeahead`
- 文件树操作：`src/widgets/file_tree/navigation.rs`（`collapse_selected_file_folder`、`typeahead_select`、`activate`、`move_up`、`move_down`、`reveal_path`）
- 排序与折叠链辅助：`src/widgets/file_tree/listing.rs::sort_entries`、`folded_chain`（`FoldedChain`）
- 按键路由：`src/app/key_input.rs`（`Pane::Tree` 分支、树专用谓词）
- F1 快捷键表：`src/widgets/shortcuts.rs`（Explorer 分组）
- 键位文档：`docs/KEYBINDINGS.md`（Explorer 表格）
- key-ledger 金标：`src/app/tests/golden/key-ledger.txt`（`explorer | ctrl+o` 现在执行 Enter 式激活；`d`/`n` 按新的单首字母 typeahead 记录）
- 真实 PTY 回归：`docs/explorer_keyboard_pty_test.py`（复用 `docs/vim_pty_test.py` 的 `RealCroftPty`）

## 1. 需求

1. Explorer 聚焦时，`j` / `k` 上下移动选中行（保持既有 Vim 风格导航）。
2. 普通无修饰 `o`：
   - 选中的是文件：不打开文件，折叠该文件所在的直接父文件夹，并把选中行移到该文件夹行；
   - 选中的是文件夹：无动作（原文件夹展开/折叠不再由普通 `o` 触发）。
3. `Ctrl+O` 承担原先普通 `o` / Enter 的激活行为：
   - 选中文件：用预览标签打开文件并把焦点交给编辑器；
   - 选中文件夹：展开/折叠该文件夹。
4. `Enter` 与 `Ctrl+Enter` 保持既有行为：`Enter` 打开文件或切换文件夹，`Ctrl+Enter` 固定新标签打开；`Shift+O` 等带 `SHIFT` 的输入仍进入 typeahead。
5. 首字母 typeahead：
   - 只匹配文件/目录显示名称的首字符（ASCII 大小写不敏感），不再累积多字符前缀；
   - 从当前选中项的下一项开始按显示顺序寻找下一个匹配项，到末尾后回绕，最后才回退到当前项自身；
   - 折叠目录内部的可见显示顺序也参与搜索：遇到折叠目录时先检查目录行自身，再只读探测其子树；子树中存在匹配项时展开沿途目录并选中匹配项，不存在匹配项时绝不展开该目录；
   - 无任何匹配时选中项和展开状态保持不变。

## 2. 行为定义

### 2.1 `j` / `k` 导航

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦时生效。
- 仅当 `KeyCode` 为小写 `'j'` / `'k'` 且没有任何修饰键（`key.modifiers.is_empty()`）时触发：
  - `j` → `FileTree::move_down()`（下移一行，到底部停止）；
  - `k` → `FileTree::move_up()`（上移一行，到顶部停止）。
- 与方向键 `↑`/`↓` 一致：重置 anchor、清空多选标记（`marked`）。
- `Shift`+`J` / `Shift`+`K`（legacy 的大写 `'J'`/`'K'` 或 kitty 协议下带 `SHIFT` 的小写 `'j'`/`'k'`）仍走首字母 typeahead。
- 带 `CONTROL` / `ALT` / `SUPER` 的 `j`/`k` 既不导航也不进入 typeahead。

### 2.2 普通 `o`

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦、`KeyCode` 为 `'o'` 且 `key.modifiers.is_empty()` 时触发。
- 调用 `FileTree::collapse_selected_file_folder()`：
  - 若选中节点不是文件（文件夹或空树），返回 `false`，不做任何动作；
  - 若选中节点是文件：取其 `path.parent()`，通过 `row_of` 找到父目录对应的显示行（兼容 compact folder 行），折叠该行（`collapse`）、把 `selected`/`anchor` 设为该行、清空 `marked` 并滚动使其可见。
  - 若文件直接位于工作区根目录下，则折叠根行并选中根行（工作区根行仍可像 `←`/Enter 一样折叠）。
- 不打开文件、不切换焦点到编辑器、不修改编辑器状态。
- 带 `CONTROL` 的 `Ctrl+O` 不进入此分支（见 2.3）；`Alt+O`/`Super+O` 等带其他修饰键的输入不触发。

### 2.3 `Ctrl+O` 与 Enter

- `KeyCode::Char('o')` 且 `key.modifiers == KeyModifiers::CONTROL` 时调用 `activate_tree_selection(false)`，与现有 `Enter` 共用激活流程：
  - 文件夹：`FileTree::activate()` 展开或折叠，焦点留在 Explorer；
  - 文件：`open_preview` 打开预览标签，成功后同步打开文件 mtime、同步状态栏，并把焦点交给编辑器（`focus_pane(Pane::Editor)`）；打开失败显示 `Error: ...`。
- `Ctrl+Shift+O`（修饰键不完全等于 `CONTROL`）不触发树激活；`Alt+O`/`Super+O` 不触发。
- `Enter` 行为不变；`Ctrl+Enter` 仍以固定标签（`open_pinned`）打开文件。

### 2.4 首字母 typeahead

- 触发：`handle_tree_key` 中 `KeyCode::Char(c)` 且不包含 `CONTROL`/`ALT`/`SUPER` 修饰键（允许无修饰或仅 `SHIFT`）。
- 不维护跨按键的时间窗口或前缀缓冲；每次按键独立调用 `FileTree::typeahead_select(c)`。
- 匹配规则：取每个显示行的 `Node::label()`（compact folder 行是合并后的 `a/b/c` 标签）首字符，与 `c` 做 ASCII 大小写不敏感比较。隐藏子树探测时取每个真实文件/目录名的首字符；compact folder 链只把链顶目录作为可匹配的目录行，链中间目录没有独立行、不单独匹配。
- 搜索顺序：
  1. 若当前选中的是折叠目录，先探测其隐藏子树（它在显示顺序上紧跟当前项之后，且当前项自身只作为整圈回绕后的最后候选）；若找到匹配则 `reveal_path` 展开并选中。
  2. 从当前可见行之后依次扫描到末尾，再从头扫描到当前行之前（`(cur + offset) % n`）；对每个可见行先检查自身标签首字符，再对折叠目录做只读子树探测；命中后选中当前可见行或 `reveal_path` 展开并选中隐藏目标。
  3. 整圈都没有其他匹配时，最后检查当前行自身首字符；匹配则保持选中当前行，否则不改变选区。
- 折叠目录探测（只读，不修改树）：
  - `collapsed_children` 从行的压缩链顶部（`node.path.ancestors().nth(node.folded)`）调用只读的 `folded_chain`（与 `fold` 共用同一套 `depth > 0` / `compact_folders` / 唯一目录子项规则），再用 `sort_entries` 按与 `load_children` 相同的“目录优先 + `explorer_name_cmp`”顺序排序；
  - `first_initial_match_in_entries` 按前序深度优先：先匹配当前项自身首字母，不匹配再进入其子项（目录子项同样模拟 compact folder 链）；
  - 探测过程使用 `read_entries`，因此尊重 `files_exclude`，符号链接目录不会被当成目录递归进去；
  - 只有找到匹配路径并调用 `reveal_path(&target)` 时才真正展开沿途目录并选中目标；找不到匹配时折叠状态完全不变（“没有匹配就不展开”）。
- 选择结果通过 `select_typeahead_row` / `reveal_path` 设置 `selected`/`anchor`、清空 `marked` 并调用 `make_selected_visible()`。

## 3. 实现要点

1. `src/widgets/file_tree/navigation.rs`：
   - 新增 `collapse_selected_file_folder(&mut self) -> bool`；
   - 用 `typeahead_select(&mut self, c: char) -> bool` 及私有辅助方法替换旧的 `find_prefix`（删除按前缀扫描可见节点的实现）；
   - 辅助方法：`select_typeahead_row`、`typeahead_visit_row`、`first_match_in_collapsed_dir`、`collapsed_children`、`first_initial_match_in_entries`，以及模块级 `initial_matches`、`path_initial_matches`；
   - 复用 `reveal_path` 处理展开祖先与多根路径、compact folder 显示行匹配；并修正 `reveal_path` 在向下查找前先展开当前祖先行，使已折叠的所属根行（例如根目录文件按普通 `o` 折叠后）也能被 typeahead 展开并定位隐藏匹配。
2. `src/widgets/file_tree/listing.rs`：
   - 抽出 `sort_entries` 供 `load_children` 与折叠目录探测共用，保证探测顺序与实际展开后的显示顺序一致；
   - 抽出只读的 `folded_chain` / `FoldedChain` 供 `fold` 与 typeahead 探测共用，避免 compact-folder 单链折叠规则在两处分叉。
3. `src/app/explorer.rs`：
   - `handle_tree_key` 新增 `KeyCode::Char('o') if key.modifiers == KeyModifiers::CONTROL`（`activate_tree_selection(false)`）与普通 `o`（`collapse_selected_file_folder()`）分支；
   - 删除 `TREE_TYPEAHEAD_WINDOW` 常量、`tree_typeahead` 前缀缓冲清理与旧 `apply_tree_typeahead(c, now)`；`apply_tree_typeahead(c)` 直接调用 `tree.typeahead_select(c)`。
4. `src/app/mod.rs`：删除 `TreeTypeahead` 结构和 `App.tree_typeahead` 字段及其初始化（文件内其他并发改动保持不动）。
5. `src/widgets/shortcuts.rs`（F1 Explorer 分组）：`Enter / Right` 行恢复简洁描述；新增 `Ctrl+O` 条目说明“与 Enter 一样打开文件/切换文件夹；普通 o 折叠选中文件所在文件夹”，不在 F1 中把单字母 `o` 作为独立广告 chord（避免 key-ledger 在终端等上下文按压裸 `o` 产生副作用）。
6. `docs/KEYBINDINGS.md` Explorer 表格：拆分 `Enter`、`Ctrl`+`O`、`o` 行并新增“Type a letter”首字母 typeahead 说明。
7. `docs/VIM_TESTING.md`：同步更新 `docs/explorer_keyboard_pty_test.py` 的说明。
8. `src/app/tests/golden/key-ledger.txt`：更新 `explorer | ctrl+o` 为 `focus=editor status="Opened <root>/main.rs"`；并更新因单首字母 typeahead 语义变化而改变的 `explorer | d`（选中 `docs` 文件夹）与 `explorer | n`（展开 `docs` 并选中 `notes.md`）。
9. 测试：
   - `src/app/tests/explorer.rs`：更新 typeahead 初始字母/循环/大小写/无匹配、`j`/`k` 与 `Shift+J`/`Shift+K`、`o` 折叠文件所在文件夹/文件夹无动作、`Ctrl+O` 展开折叠与打开预览聚焦编辑器、`Shift+O`、Enter/Ctrl+Enter；
   - 新增 `tree_typeahead_searches_collapsed_folders_and_expands_only_matches` 覆盖深层匹配展开、同级无匹配目录不展开、仅匹配目录自身不展开、无匹配不展开；
   - `src/widgets/file_tree/tests.rs`：新增 `typeahead_select_matches_initials_and_searches_collapsed_folders`、`typeahead_select_expands_compact_folders_to_hidden_match`。
10. `docs/explorer_keyboard_pty_test.py`：按新交互重写真实 PTY 流程。

## 4. 边界与风险

- **`o` 的文件夹语义**：普通 `o` 对文件夹明确为无动作；文件夹展开/折叠统一走 `Ctrl+O`、Enter 或方向键。`o` 折叠根目录下文件时也会折叠根行。
- **修饰键识别**：`Ctrl+O` 要求 `modifiers == CONTROL`；`Ctrl+Shift+O`、`Alt+O`、`Super+O` 不触发。`Shift+O` 在 legacy 终端是 `Char('O')+SHIFT`，kitty 协议可能是 `Char('o')+SHIFT`，两者都只走 typeahead。
- **单字母 typeahead 的取舍**：不再支持多字符前缀缩小范围；连续按同字母会从当前项逐步走到下一个同首字母项并循环。若当前折叠目录的隐藏子项有匹配，会优先于当前目录自身循环回来，从而可以一键展开并定位内部匹配。
- **同步探测成本**：为判断折叠目录内是否有匹配，需要同步读取其子树目录名（`read_entries` 会过滤 `files_exclude`，不进入符号链接目录）。在极深的折叠大目录中按一个不存在的字母可能遍历该目录树；这与“不能误展开、必须找到深层匹配”的需求直接相关。
- **compact folder**：显示行标签以链顶目录开头，中间单链目录没有独立行，不单独作为匹配目标；探测沿链最深的实际目录继续搜索，找到目标后由 `reveal_path` 展开压缩链并正确选中。
- **多工作区根**：探测从各根下的真实目录路径进行；`reveal_path` 按最长前缀找到所属根，保持多根既有行为。
- **用户 keymap 优先**：显式 `keybindings.json` 绑定仍可覆盖内置树内按键；F1 与文档只描述默认行为。
- **F1 与 key-ledger**：不把裸 `o` 作为广告 chord；`Ctrl+O` 作为独立 F1 条目展示。当前工作区中并发任务（自更新功能）新增了 `Update` 命令，使 key-ledger 的 `ctrl+shift+p` 行出现 `438 → 439 commands` 的既有差异，这不是本次改动；本次只改与 Explorer 交互相关的金标行，不覆盖并发任务改动。

## 5. 验证结果（2026-12-22）

- **构建**：`cargo build --bin croft` 成功。
- **真实 PTY**（最新二进制，真实字节流）：
  - `python3 docs/explorer_keyboard_pty_test.py` → `EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0。
  - 覆盖：`j` 选中 `alpha` 后普通 `o` 不展开文件夹；`Ctrl+O`（`\x0f`）展开/折叠 `alpha`；`j` 到 `one.txt` 后普通 `o` 折叠 `alpha` 并把选中移回 `alpha`，不打开 `one.txt`（不出现 `alpha-one`，焦点仍在树）；`Ctrl+O` 再次展开/折叠；回到根按 `t` 时，只有 `delta/deep/target.txt` 命中，`delta`/`deep` 展开且 `target.txt` 选中，`alpha`/`beta`/`omega` 均保持折叠（`one.txt`/`bravo.txt`/`echo.txt` 不出现）；按 `x` 无匹配时不扩展且保留 `target.txt` 选中；`Ctrl+O` 打开 `target.txt` 并聚焦编辑器，`l` 使状态栏从 `1,1` 变为 `1,2`；`Shift+B` typeahead 到 `beta`，Enter 展开显示 `bravo.txt`；所有文件内容未变，退出码 0。
- **定向单元测试**：
  - `cargo test --bin croft -- --test-threads=4 app::tests::explorer`：**57 passed, 0 failed**（含新/更新的 `tree_typeahead_initial_matching_cycling_and_key_routing`、`tree_typeahead_searches_collapsed_folders_and_expands_only_matches`、`tree_j_k_navigation_modifiers_and_typeahead`、`tree_o_collapses_file_folder_and_ctrl_o_activates_like_enter`）。
  - `cargo test --bin croft -- --test-threads=4 widgets::file_tree`：**37 passed, 0 failed**（含两个新 typeahead 单元测试与 compact folder 用例）。
  - `cargo test --bin croft -- --test-threads=4 widgets::shortcuts`：**15 passed, 0 failed**（F1 Explorer 描述与新增 `Ctrl+O` 条目通过）。
  - `cargo test --bin croft -- --test-threads=4 every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`：通过。
  - `cargo test --bin croft -- --test-threads=4 every_f1_row_with_a_key_predicate_names_keys_its_predicate_takes`：通过。
  - `cargo test --bin croft -- --test-threads=4 every_app_keybinding_predicate_is_documented_in_f1`：通过。
- **key-ledger**：
  - `cargo test --bin croft -- --test-threads=4 every_advertised_chord_does_what_the_ledger_says_in_the_explorer`：更新 `explorer | ctrl+o`、`explorer | d`、`explorer | n` 后，唯一剩余差异是工作区并发任务新增 `Update` 命令导致的 `Command Palette: 438 → 439 commands`（非本任务改动，未修改该无关基线条目）。
