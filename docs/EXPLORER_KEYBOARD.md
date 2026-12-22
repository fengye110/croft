# Explorer 键盘导航与激活（j/k、o、Enter）

本文记录 Explorer 文件树使用 `j`/`k` 上下导航，以及用 `o` 或 `Enter` 打开文件、展开/折叠目录的实现方案、边界、风险与回归测试。

> 修订说明：初版实现了 `Ctrl+O`（macOS 同步 `Cmd+O`）激活选中行；按用户要求改为无修饰键的普通 `o`，并移除了 Explorer 对 `Ctrl+O` 的激活。`Ctrl+O` 在 Explorer 中恢复既有行为（无动作），编辑器的 `Ctrl+O` 不受影响。

相关代码与文档：

- 按键处理：`src/app/explorer.rs::handle_tree_key`
- 文件树操作：`src/widgets/file_tree/navigation.rs`（`activate`、`move_up`、`move_down`、`expand_selected`、`collapse_selected`）
- 按键路由：`src/app/key_input.rs`（`Pane::Tree` 分支、`is_delete_node_key` 等树专用谓词）
- 键位文档：`docs/KEYBINDINGS.md`（Explorer 表格）
- key-ledger 金标：`src/app/tests/golden/key-ledger.txt`（`explorer | enter` 保持激活结果；`explorer | ctrl+o` 恢复为 `-`）
- 真实 PTY 回归：`docs/explorer_keyboard_pty_test.py`（复用 `docs/vim_pty_test.py` 的 `RealCroftPty`）

## 1. 需求

1. Explorer 聚焦时，支持 Vim 风格的 `j` / `k` 上下移动选中行。
2. Explorer 聚焦时，普通 `o` 或 `Enter` 都能：
   - 选中文件：打开文件（预览标签）并把焦点交给编辑器；
   - 选中目录：展开/折叠该目录。

## 2. 现状（调研结论）

- `Enter` 已经调用 `FileTree::activate()`：目录切换展开/折叠，文件返回路径；`handle_tree_key` 随后用 `open_preview` 打开并 `focus_pane(Pane::Editor)`。`Ctrl+Enter`（以及 `Cmd/Ctrl` 等修饰键）为“在固定新标签打开”的既有行为，保持不变。真实 PTY 已验证：Explorer 聚焦时按 `Enter` 可折叠、再展开根目录。
- `j`/`k` 原先在 `handle_tree_key` 中落入 `KeyCode::Char(c)` 分支走首字母 typeahead（`apply_tree_typeahead`），不是导航；现由显式分支改为上下移动。
- `o` 原先也走首字母 typeahead；现与 `j`/`k` 一致让位给普通无修饰单键：小写 `o` 激活选中行，`Shift+O`（大写字母或 kitty 下带 SHIFT 的 `o`）仍走 typeahead，可跳到 `o` 开头的文件/目录。
- 初版曾新增 `is_tree_activate_key` / `Ctrl+O`（及 `Cmd+O`）激活分支并在 F1 Explorer 分组单独列出 `Cmd/Ctrl+O`。按用户要求改为 `o` 后，该谓词与独立 F1 条目已移除：`o` 与 `j`/`k` 一样写在 Explorer 的 `Enter / Right` F1 行描述中，不作为独立广告 chord（避免单字母 `o` 进入所有上下文的 key-ledger 按压集合）。
- `Ctrl+O` 在 Explorer 中没有动作（不满足无修饰 `o` 分支，且 `handle_tree_key` 的 typeahead 分支排除带 `CONTROL`/`ALT`/`SUPER` 的键；上层路由也没有在非终端焦点下占用 `Ctrl+O`）。
- 编辑器里的 `Ctrl+O` 是 Insert Line Below（Vim Insert 模式为一次性 Normal 命令），与 Explorer 焦点互斥，保持不受影响。
- 用户 `keybindings.json` 的显式键位在焦点路由之前生效，可覆盖这些内置树内绑定（既有机制）。

## 3. 行为定义

### 3.1 `j` / `k` 导航

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦时生效。
- 仅当 `KeyCode` 为小写 `'j'` / `'k'` 且**没有任何修饰键**（`key.modifiers.is_empty()`）时触发：
  - `j` → `FileTree::move_down()`（下移一行，到底部停止）；
  - `k` → `FileTree::move_up()`（上移一行，到顶部停止）。
- 与方向键 `↑`/`↓` 完全一致：重置 anchor、清空多选标记（`marked`）；滚动跟随由现有渲染逻辑负责。
- 触发时清空 `tree_typeahead` 前缀缓冲并重置计时，避免紧接着按其他字母时续上旧前缀。
- `Shift`+`J` / `Shift`+`K`（大写字母，或在 kitty 协议下带 `SHIFT` 的小写 `j`/`k`）**不**触发导航，继续走原有 typeahead（大小写不敏感匹配）；因此要按首字母跳到 `j`/`k` 开头的文件名，可用 `Shift+J`/`Shift+K`，其它字母的 typeahead 行为不变。
- 带 `CONTROL` / `ALT` / `SUPER` 的 `j`/`k` 既不导航也不进入 typeahead（保持现有行为）。
- 边界：空树（无节点）时 `move_up`/`move_down` 为安全空操作；不循环回绕。

### 3.2 `o`（无修饰键）

- 仅在 `Pane::Tree` 且 `SidebarView::Explorer` 聚焦时生效；仅当 `KeyCode` 为 `'o'` 且**没有任何修饰键**（`key.modifiers.is_empty()`）时触发。
- 与 `Enter` 行为等价，复用同一激活流程 `activate_tree_selection(false)`：
  - 目录：展开或折叠（调用 `FileTree::activate()`）；
  - 文件：以预览标签打开（`open_preview`），成功后同步打开文件 mtime、把状态栏同步为编辑器状态，并 `focus_pane(Pane::Editor)`；打开失败时在状态栏显示 `Error: ...`；
  - 不参与 `Ctrl+Enter` 的“新标签打开”语义（`o` 始终按预览激活）；
  - 触发时清空 `tree_typeahead`（与 `j`/`k` 一致）。
- `Shift+O`（legacy 的大写 `'O'` + `SHIFT`，或 kitty 协议下 `'o'` + `SHIFT`）**不**触发激活，继续走原有 typeahead（大小写不敏感匹配）。
- 带 `CONTROL` / `ALT` / `SUPER` 的 `o` 不触发树激活：`Ctrl+O` 在 Explorer 中保持无动作，`Alt+O` 等保持原有路由（若有）。
- 仅在文件树焦点处理：编辑器 `Ctrl+O`（Insert Line Below / Vim Insert 一次性命令）、终端里的 `Ctrl+O`、其它侧栏视图的键均不受影响。
- 不新增命令面板命令、不新增全局广告 chord；F1 Explorer 分组在 `Enter / Right` 条目描述中注明 `o`，与 `j`/`k` 的呈现方式一致（不在 F1 中把 `o` 列为独立广告键）。

## 4. 实现要点

1. `src/app/explorer.rs::handle_tree_key`：
   - 在现有 `match key.code` 的 `KeyCode::Char(c)` typeahead 分支之前保留/加入：
     - `KeyCode::Char('j') if key.modifiers.is_empty()`：清空 `tree_typeahead` 后 `move_down()`；
     - `KeyCode::Char('k') if key.modifiers.is_empty()`：清空 `tree_typeahead` 后 `move_up()`；
     - `KeyCode::Char('o') if key.modifiers.is_empty()`：清空 `tree_typeahead` 后 `activate_tree_selection(false)`。
   - `KeyCode::Enter` 分支抽出的 `App::activate_tree_selection(&mut self, in_new_tab: bool)` 负责共用激活逻辑：
     - `self.tree.activate()` 返回 `Some(path)` 时按 `in_new_tab` 选择 `open_pinned` / `open_preview`，保持原有的成功/失败状态处理与 `focus_pane(Pane::Editor)`；
     - 返回 `None`（目录已切换展开/折叠）时无其它动作。
     - `Enter` 分支根据原有修饰键判断 `in_new_tab` 后调用；普通 `o` 以 `in_new_tab = false` 调用。`Enter` 行为逐字节保持。
2. `src/app/key_input.rs`：初版的 `is_tree_activate_key` 谓词已删除（不再有 Explorer 专用激活谓词）；`src/app/tests/mod.rs::key_predicates()` 同步移除其条目，`src/app/tests/keybindings.rs::explorer_and_navigation_key_predicates` 同步移除对应断言。行为由 `src/app/tests/explorer.rs` 直接测试 `handle_tree_key` 覆盖。
3. `src/widgets/shortcuts.rs`（F1 Explorer 分组）：
   - `Enter / Right` 条目描述补充 `(also o: activate the selected file or folder)`；
   - 删除初版的 `Cmd/Ctrl+O` 条目（其 `handler: "is_tree_activate_key"` 随谓词一起移除）。
4. `docs/KEYBINDINGS.md`（Explorer 表格）：
   - `↑` / `↓` 行保留 `j` / `k` 及 `Shift+J` / `Shift+K` 仍走 typeahead 的说明；
   - `Enter` 行改为 `Enter` / `o` 的等价说明，并注明 `Shift+O` 仍 typeahead。
5. `src/app/tests/golden/key-ledger.txt`：`explorer | ctrl+o` 从初版的 `focus=editor status="Opened <root>/main.rs"` 恢复为 `-`（`ctrl+o` 仍由编辑器 F1 行 `Cmd+o`（Insert Line Below）广告，所以该行保留）；不新增 `explorer | o` 行（`o` 不作为独立广告 chord）。不得被 `CROFT_BLESS=1` 带入其它既有基线差异（`shift+backtab`→`shift+tab`、`selection | cmd+e` 等，见 `docs/bug.md`）。
6. `docs/VIM_TESTING.md` 的辅助脚本入口说明同步改为 Explorer `j`/`k`、`o`；本文档同步记录实现与验证结果。

## 5. 边界与风险

- **typeahead 取舍**：小写 `j`/`k`/`o` 让位于导航/激活，无法直接用它们作为 typeahead 首字母；`Shift+J`/`Shift+K`/`Shift+O` 仍可触发大小写不敏感的 typeahead，方向键与鼠标仍可用。这是用户要求的 Vim 风格键位的必然取舍。
- **修饰键识别**：`KeyEvent.modifiers` 在不同终端/键盘协议下对 SHIFT+字母的表示不同（legacy 终端大写 `'O'`+SHIFT，kitty 可能小写 `'o'`+SHIFT）。`j`/`k`/`o` 分支都要求 `modifiers.is_empty()`，两种大写表示都只会落入 typeahead，不会误触发导航/激活。
- **焦点隔离**：`j`/`k`/`o` 行为都在 `handle_tree_key`（仅 `Pane::Tree` + `SidebarView::Explorer`）；编辑器 Vim 的 `j`/`k`/`o`/`Ctrl+O`、终端内的控制键、其它侧栏视图均不受影响。普通 `o` 不触碰 `Ctrl+Enter`/`Enter` 既有新标签语义；`Ctrl+O` 在 Explorer 中无动作。
- **F1 广告与 key-ledger**：不把 `o` 作为独立 F1 广告键，避免所有上下文（编辑器/终端/Search 等）新增按压 `o` 的 ledger 行（终端里裸 `o` 会被发给 shell）；在 `Enter / Right` 行描述中提 `o` 足以在 F1 帮助中发现。
- **用户 keymap 优先**：显式 `keybindings.json` 绑定（`when` 可为 `file_tree`）在焦点路由之前生效，若用户为 `o` 写了自定义命令则覆盖内置树激活；文档表格只描述默认行为。
- **key-ledger 既有基线**：当前仓库的 key-ledger 测试本来就有与本次无关的既有差异（见 `docs/bug.md`），更新金标时只改 `explorer | ctrl+o` 一行并人工核对 diff。
- **真实 PTY 环境注意**：
  - CLI 的 `--zen` 参数是“启动时隐藏 Explorer 侧栏和终端、聚焦编辑器”，不是 Zen Mode；真实 PTY 测试 Explorer 时不能使用 `docs/vim_pty_test.py` 默认的 `--zen` 启动，需让 `RealCroftPty` 支持可选的 `zen=False`（默认 `True` 保持已有 10 个 Vim 套件不变）。
  - 默认非 `--zen` 启动且终端面板可见时，`F6` 焦点循环顺序为 `Editor → Terminal → Tree`；从编辑器聚焦 Explorer 需要按两次 `F6`，否则按键会送入终端 shell（调研时曾观察到 `j` 被 shell 执行）。测试脚本必须先用屏幕上的 `EXPLORER` 焦点标题确认焦点已进入树。
  - 真实 PTY 下目录展开/折叠可通过子项文本出现/消失断言；文件打开可通过编辑器标签/文件内容及后续编辑器按键（如状态栏 `Ln/Col` 变化）确认焦点已转移。
  - 真实 PTY 无图片协议时活动栏图标是 `icon_render` fallback 字符（如齿轮 `*`、心形 `♥`），Explorer 测试只依赖文本，不受影响。

## 6. 回归验证计划

实现完成后按以下顺序验证，并把结果补记到本文档：

1. **单元测试**（`src/app/tests/explorer.rs`，定向 `cargo test --bin croft -- --test-threads=4 app::tests::explorer`）：
   - 构造可见节点的临时工作区，`handle_tree_key` 发送 `j`/`k`：选中行正确上下移动、顶部/底部边界不越界、移动清除多选、`tree_typeahead` 被清空；
   - 修饰键：`Shift+J`/`Shift+K`（`Char('J')`+SHIFT 及 `Char('j')`+SHIFT）仍走 typeahead 匹配 j 开头文件名；`Ctrl+J`/`Alt+J`/`Super+K` 不移动；`b` 等普通字母 typeahead 不变；
   - `o`（无修饰）：目录上展开/折叠；文件上打开预览、状态同步、焦点切到 `Pane::Editor`；触发时清空 `tree_typeahead`；
   - 修饰键：`Ctrl+O`、`Cmd+O`、`Alt+O` 不展开/折叠；`Shift+O`（legacy `Char('O')`+SHIFT 与 kitty `Char('o')`+SHIFT）走 typeahead 匹配 `o` 开头文件名（如 `orange.txt`）；
   - `Enter` 回归：仍有目录展开/折叠、文件打开并聚焦编辑器；`Ctrl+Enter` 仍固定新标签。
2. **真实 PTY 测试**（更新 `docs/explorer_keyboard_pty_test.py`，真实 `croft` 二进制 + 真实终端字节）：
   - 临时工作区含 `alpha/one.txt`、`beta/two.txt`、`root.txt`，不传 `--zen` 启动并打开 `root.txt`；
   - 两次 `F6` 聚焦 Explorer（断言焦点标题），验证初始选中根目录；
   - 发送真实 `j` 到 `alpha/`：先按真实 `Ctrl+O` 字节 `\x0f` 断言 `one.txt` 不出现（Explorer 中无动作）；再按普通 `o` 展开（`one.txt` 出现）、再按 `o` 折叠（`one.txt` 消失）；
   - `j` 到 `beta/`，用普通 `o` 展开/折叠（`two.txt` 出现/消失）；
   - `k` 回到 `alpha/` 按 `Enter` 展开 `alpha`；
   - `j` 到 `alpha/one.txt`，用普通 `o` 打开 `one.txt`，断言编辑器出现文件内容且焦点已到编辑器（`l` 使状态栏 `Ln/Col` 从 `1,1` 变为 `1,2`）；
   - `Shift+B` typeahead 仍跳到 `beta` 并可用 `Enter` 展开；
   - 退出码为 0，不修改文件。
3. **key-ledger 金标**：不带 `CROFT_BLESS` 跑 `every_advertised_chord_does_what_the_ledger_says_in_the_explorer`；只更新 `src/app/tests/golden/key-ledger.txt` 的 `explorer | ctrl+o` 行（恢复为 `-`），人工复核 diff 无无关变化；不新增 `explorer | o` 行。
4. **文档与键位一致性**：`every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`、`backticked_keys_read_as_the_chords_they_spell`、`every_app_keybinding_predicate_is_documented_in_f1`、`every_f1_row_with_a_key_predicate_names_keys_its_predicate_takes`、`every_cmd_chord_is_ctrl_off_macos_unless_linux_md_lists_it` 等相关测试。
5. **收尾**：检查 `git diff` 仅包含本次相关改动，不覆盖工作区中已有的未提交功能改动。

## 7. 验证结果（2026-12-22）

- **代码落地**：
  - `src/app/explorer.rs`：`handle_tree_key` 的 `o` 分支为 `KeyCode::Char('o') if key.modifiers.is_empty()`（清空 `tree_typeahead` 后调用 `activate_tree_selection(false)`）；删除初版的 `is_tree_activate_key` 依赖；
  - `src/app/key_input.rs`：删除 `is_tree_activate_key` 谓词；
  - `src/widgets/shortcuts.rs`：F1 Explorer 的 `Enter / Right` 条目描述注明 `(also o: activate the selected file or folder)`，删除 `Cmd/Ctrl+O` 独立条目；
  - `src/app/tests/mod.rs`：`key_predicates()` 移除 `is_tree_activate_key`；
  - `src/app/tests/keybindings.rs`：`explorer_and_navigation_key_predicates` 移除 `is_tree_activate_key` 相关断言；
  - `src/app/tests/explorer.rs`：新增/更新 `tree_o_activates_like_enter_and_enter_keeps_its_behavior`（目录 `o` 展开/折叠、`Ctrl+O`/`Cmd+O`/`Alt+O` 不触发、`Shift+O` typeahead、文件 `o` 打开预览并聚焦编辑器、`Enter`/`Ctrl+Enter` 回归）；
  - `src/app/tests/golden/key-ledger.txt`：`explorer | ctrl+o` 恢复为 `-`；
  - `docs/KEYBINDINGS.md`、`docs/VIM_TESTING.md`、本文档同步更新；
  - `docs/explorer_keyboard_pty_test.py` 更新为使用真实普通 `o` 并断言 `Ctrl+O` 无动作。

- **通过的测试**：
  - `cargo test --bin croft -- --test-threads=4 app::tests::explorer`：**56 passed, 0 failed**（含更新的 `tree_o_activates_like_enter_and_enter_keeps_its_behavior`，覆盖 `o` 目录展开/折叠与清空 typeahead、`Ctrl+O`/`Cmd+O`/`Alt+O` 不触发、`Shift+O`（legacy 与 kitty 表示）仍 typeahead 匹配 `orange.txt`、`o` 打开文件预览并聚焦编辑器、`Enter`/`Ctrl+Enter` 回归）；
  - `every_app_keybinding_predicate_is_documented_in_f1`：通过（`is_tree_activate_key` 已从源码和谓词遍历表移除）；
  - `every_f1_row_with_a_key_predicate_names_keys_its_predicate_takes`：通过；
  - `every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`：通过；
  - `backticked_keys_read_as_the_chords_they_spell`：通过（`docs/KEYBINDINGS.md` 的 `Enter` / `o` 行可正确解析）。
- **key-ledger**：`cargo test --bin croft -- --test-threads=4 every_advertised_chord_does_what_the_ledger_says_in_the_explorer` 仅剩既有基线差异 `explorer | shift+backtab | -` vs `shift+tab`（见 `docs/bug.md` 2026-12-21）；`explorer | ctrl+o` 已恢复为 `-` 与 golden 完全一致，未新增 `explorer | o` 行（`o` 不作为独立广告 chord）。
- **真实 PTY**：`python3 docs/explorer_keyboard_pty_test.py` → `EXPLORER KEYBOARD REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0：
  - `j` 选中 `alpha` 后，先发送真实 `Ctrl+O` 字节 `\x0f` 并断言 `one.txt` 不出现（Explorer 焦点下 `Ctrl+O` 无动作）；
  - 普通 `o` 展开 `alpha`（`one.txt` 出现），再按 `o` 折叠（`one.txt` 消失）；
  - `j` 到 `beta`，普通 `o` 展开/折叠（`two.txt` 出现/消失）；
  - `k` 回 `alpha`，`Enter` 展开 `alpha`（Enter 行为保持）；
  - `j` 到 `alpha/one.txt`，普通 `o` 打开文件，编辑器显示 `alpha-one`，随后编辑器 `l` 使状态栏 `Ln/Col` 从 `1,1` 变为 `1,2`（确认焦点进入编辑器）；
  - `Shift+B` 仍 typeahead 跳到 `beta` 并用 `Enter` 展开 `two.txt`；三个文件内容未修改，退出码 0。
- **回归**：
  - `cargo test --bin croft -- --test-threads=4 app::tests::keybindings`：重跑 **47 passed, 0 failed**（首跑有 2 个 Cmd+K 状态/翻译断言偶发失败，单测与重跑均通过，见 `docs/bug.md` 2026-12-22）；
  - `cargo test --bin croft -- --test-threads=4 widgets::shortcuts`：通过（F1 Explorer 描述更新未破坏快捷键表单测；同时把 `Editor: text` 的 `PgUp / PgDn` F1 显示文本规范为 `PageUp / PageDown`，补齐之前 PageUp/PageDown 命令遗漏的 F1 面板条目，见 `docs/bug.md`）；
  - `python3 docs/vim_pty_test.py`：**ALL 10 REAL-ENVIRONMENT PTY VIM SUITES PASSED!**，退出码 0（Vim 行为未改动）；
  - `docs/KEYBINDINGS.md` 的 Explorer 表格已更新为 `Enter` / `o`（`Ctrl+O` 在 Explorer 无动作，仅保留编辑器自身的 `Ctrl+O` 说明）。
