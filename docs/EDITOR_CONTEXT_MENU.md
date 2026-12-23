# 编辑器右键菜单：Find in Files（选区或光标/点击位置 word）

本文记录编辑器右键菜单 `Find in Files`（全局搜索）与快捷键 `Ctrl+Alt+F` / `Cmd+Opt+F` 的实现方案、边界、风险与回归测试。相关代码：

- 菜单构建：`src/app/right_click.rs::open_text_menu`
- 菜单动作定义与分发：`src/app/mod.rs::MenuAction`、`src/app/menus.rs::shortcut_for` / `dispatch_menu_action`
- 全局搜索输入与执行：`src/app/search.rs`、`src/widgets/search/fields.rs::SearchPanel`
- 快捷键判定与分派：`src/app/key_input.rs::is_editor_find_in_files_key`、`src/app/editor_input.rs`、`src/app/search.rs::handle_editor_find_key`
- 相关文档：`docs/KEYBINDINGS.md`、`docs/VIM_TESTING.md`、`docs/vim优化.md` 第 6.10 节

## 1. 需求

1. 编辑器聚焦时按 `Ctrl+Alt+F`（macOS 为 `Cmd+Opt+F`）：执行 Find in Files，搜索当前光标所在 word（或单行选区），填入左侧全局 `SEARCH` 侧栏并立即执行搜索，保留现有搜索选项与 include/exclude 过滤条件。
2. 编辑器右键菜单的第一项提供 **Find in Files**，**Show Definition** 紧随其后为第二项（其余 Go To / 导航 / 剪贴板 / Command Palette 项顺延）：
   - 有可搜索选区时，搜索选中的文字（原行为）；
   - 没有选择文本时，对光标/右键点击位置所在 word 搜索。

## 2. 行为定义

### 2.1 快捷键

- `Ctrl+Alt+F`（Linux kitty 协议报告为 `ALT|CONTROL`）/ `Cmd+Opt+F`（macOS iTerm2 / Ghostty 转发为 `ALT|SUPER`）由 `is_editor_find_in_files_key` 识别，Shift 排除（`Cmd+Opt+Shift+F` 是 Format Document）。
- 编辑器内（含 find bar 打开时）触发 `search_word_under_cursor`，与命令面板的 `Search: Search Word Under Cursor` 同一实现：
  1. 单行非空选区优先原样作为 query；
  2. 否则取光标下完整 word；光标在词尾右侧时取左邻 word；
  3. 无词时状态栏提示 `No word under cursor`，不破坏已有 query、过滤条件与侧栏。
- 执行时关闭编辑器内 find bar；`search_in_files()` 只替换 query（`set_query`）并提交搜索，随后调用 `end_editing()` 让面板落在非编辑态且不选中新 query（导航键直接作用于结果；按 `/`、`Tab` 或点击输入框才进入编辑），保留 `include` / `exclude` / `replace` / `opts` 及 Replace/Details 行开关。
- `Replace in File` 不再占用 `Ctrl+Alt+F` / `Cmd+Opt+F` 默认快捷键（`hint: ""`），仍可从命令面板运行，`Tab` / `Enter` / `Cmd+Opt+Enter`（Linux 为 `Ctrl+Alt+Enter`）等栏内操作不变。

### 2.2 右键菜单显示条件

- 有可搜索的非空白选区（单行或多行至少有一条非空白行）时显示 `Find in Files`，动作 `MenuAction::SearchSelection`。
- 没有选区（`selection_text()` 为空）且右键点击位置 `(row, col)`（`Alt+M` / `Shift+F10` / 菜单键打开时为当前光标位置）能取到完整 word 或左邻 word 时显示，动作 `MenuAction::SearchWordAt { row, col }`。
- 纯空白选区、选区只包含换行/空行，或无选区且位置处没有 word 时不显示该项；此时菜单首两项保持 `Go to Definition`、`Show Definition`，其余部分与原来一致。
- 菜单项位置：显示时是右键菜单第一项，`Show Definition` 紧随其后为第二项，其余 Go To / 导航 / 剪贴板项与 `Command Palette` 顺延（`Command Palette` 仍在菜单末尾）：

```text
Find in Files                    Ctrl+Alt+F
Show Definition                  Alt+D
Go to Definition                 F12
Go to Declaration                Ctrl + Shift + F12
...
---
Cut
Copy
Paste
---
Command Palette
```

- 菜单项右侧显示快捷键 `Ctrl+Alt+F`（macOS 显示 `⌥⌘F`，由 `shortcut_for` / `platform_shortcut_for` 按平台拼写）；F1 面板、命令面板与 `docs/KEYBINDINGS.md` 同步展示该 chord。

### 2.3 搜索词规则

有选区时（`editor_selection_search_query()`）：

1. **单行选区**：原样作为 query（保留中间及首尾空格），整段 `trim()` 为空时不可搜索。
2. **多行选区**：取第一条包含非空白字符的行（原样，保留缩进等行内字符）作为 query；全部空白则不可搜索。
3. 若点击菜单项时选区已被清掉或变为不可搜索（防御性分支）：`SearchSelection` 提示 `No text selected`，不改变 Search 面板状态。

无选区时（`editor_word_search_query_at(row, col)`）：

1. 取 `Editor::word_string_at(row, col)` 得到的完整 word；
2. 位置为空时回退到 `col - 1` 的完整 word（光标/鼠标落在词尾右侧仍取左邻词）；
3. 都没有时 `SearchWordAt` 提示 `No word under cursor`，不改变 Search 面板状态。

### 2.4 点击后的动作

复用全局搜索的“设 query 并执行”流程 `App::search_in_files(&mut self, query: String) -> bool`：

1. 关闭编辑器内 find bar（`close_editor_find`），避免遮挡；
2. 调用 `set_sidebar_view(SidebarView::Search)`（侧栏隐藏时自动展开并聚焦）；
3. 用 `SearchPanel::set_query(query)` 只替换 query（清空旧选区/caret，防止旧字节范围落到更短文本上越界），**保留** `include` / `exclude` / `replace` / `opts`（Aa / ab / .* / Preserve Case）及 Replace/Details 行开关；
4. 调用 `submit_search_query()` 执行工作区搜索，再调用 `end_editing()` 让面板落在非编辑态且不选中 query（不调用 `select_all_query()`，避免下一步导航键替换或修改搜索词）。

`search_word_under_cursor`（命令与快捷键）、`search_selection_in_files`（右键选区）与 `search_word_at`（右键无选区 word）共用该执行函数。

## 3. 实现要点

- `src/command_registry.rs`：`ReplaceInFile` 的 `hint` 清空；`SearchWordUnderCursor` 的 `hint` 设为 `"Cmd+Opt+F"`（Linux `hint_for_platform` 显示为 `Ctrl+Alt+F`）。
- `src/app/key_input.rs`：`is_editor_replace_key` 改名为 `is_editor_find_in_files_key`（`f`，ALT，无 SHIFT，CONTROL 或 SUPER）。
- `src/app/editor_input.rs`：编辑器中该快捷键调用 `self.search_word_under_cursor()`。
- `src/app/search.rs`：
  - `handle_editor_find_key` 顶部将新快捷键路由到 `self.search_word_under_cursor()`（关闭 find bar 并切到全局 Search）；
  - 抽取 `editor_word_search_query_at(row, col)`，`editor_search_seed` 复用；新增 `search_word_at(row, col)`；
  - `open_editor_replace` 仍保留，仅由命令面板等路径调用。
- `src/app/mod.rs`：新增 `MenuAction::SearchWordAt { row, col }`；保留 `MenuAction::SearchSelection`。
- `src/app/right_click.rs::open_text_menu`：按选区可搜索/无选区取词规则决定显示与动作。
- `src/app/menus.rs`：`shortcut_for` 对 `SearchSelection` 与 `SearchWordAt { .. }` 返回 `Some("⌥⌘F")`，菜单行右侧按平台显示 `Ctrl+Alt+F`（macOS 为 `⌥⌘F`）；`dispatch_menu_action` 分派 `SearchSelection` → `search_selection_in_files()`，`SearchWordAt { row, col }` → `search_word_at(row, col)`。
- `src/widgets/shortcuts.rs`：F1 面板 `Cmd+Opt+F / Ctrl+Alt+F` 行改为 Find in Files 描述，`handler` 改为 `is_editor_find_in_files_key`。
- `src/app/tests/mod.rs`：`menu_row_actions` 加入 `MenuAction::SearchWordAt { row, col }`；`key_predicates` 列表更新为新谓词名。

## 4. 边界与风险

- 编辑器的右键目标解析（`MenuTarget::Text`）本来就排除了 diff / sheet / image 这些非文本视图；普通文本编辑视图及允许文本选区的视图按上述条件显示该项。
- 右键事件不移动编辑器插入光标，因此无选区的动作携带右键点击的 `(row, col)`；键盘打开菜单（`Shift+F10` / `Alt+M` / 菜单键）时该位置就是当前光标位置。
- **多行选区只搜索第一条非空行**：Croft 全局搜索按行匹配且输入框单行，不支持把多行文本进行跨行匹配。
- 快捷键与右键菜单在单行选区/光标取词上一致；多行选区时快捷键按 `editor_search_seed` 回退到光标 word，右键菜单按原行为取第一条非空行。
- 菜单项文案为英文 `Find in Files`，与 Croft 全英文 UI 及现有 `Search: Replace in Files` 术语保持一致。
- 不改变 Vim `*`/`#` 编辑器内搜索；`<leader>gf` 等对 `search_word_under_cursor` 的用户自定义映射仍可用。

## 5. 回归验证

详细回归命令与覆盖点：

1. **单元测试**（`src/app/tests/search.rs`、`src/app/tests/right_click.rs`）：
   - 快捷键 `Ctrl+Alt+F`（及 macOS `Cmd+Opt+F` 拼写）关闭 find bar、切 Search 侧栏、搜索选区或光标下/左邻 word，无词提示 `No word under cursor` 且保持面板状态；
   - 右键无选区且点击位置有 word 时显示 `Find in Files => SearchWordAt { row, col }`，点击后搜索该位置 word；
   - 有选区场景继续显示 `Find in Files => SearchSelection`，单行原样/多行首非空行/空白选区不显示，保留 filters/opts/replace；
   - 无选区无 word 时不显示且分派 `SearchWordAt` 提示 `No word under cursor`；
   - `Replace in File` 命令仍能打开并切换 Replace 行、单次替换与 Replace All 撤销正常。
2. **右键菜单 golden**（`src/app/tests/golden/right-click-editor.txt`）：无选区场景新增 `Find in Files  =>  SearchWordAt { row: 1, col: 5 }`，有选区场景保留 `Find in Files  =>  SearchSelection`；`src/app/tests/search.rs` 与 `src/app/tests/menus.rs` 断言菜单首三项为 `Find in Files`、`Show Definition`、`Go to Definition`（无 Find in Files 时首两项保持 `Go to Definition`、`Show Definition`）；`src/app/tests/keybindings.rs` 断言 `shortcut_for` 返回 `⌥⌘F`、`platform_shortcut_for(..., false)` 返回 `Ctrl+Alt+F`，真实 PTY 脚本 `docs/alt_n_p_wrap_pty_test.py` 断言菜单第一行为 `Find in Files` 且其快捷键区域匹配 `Ctrl\s*\+\s*Alt\s*\+\s*F`（即 `Ctrl+Alt+F` / `Ctrl + Alt + F`）、第二行为 `Show Definition`、第三行为 `Go to Definition`。
3. **真实 PTY Suite 11/12**（`docs/vim_pty_test.py`）：
   - Suite 11：无选区时真实 SGR 鼠标右键打开菜单、点击 `Find in Files`，断言 `SEARCH`、`? wr32`、`2 results in 2 files` 及两文件命中；
   - Suite 12：真实 kitty CSI-u `Ctrl+Alt+f`（`\x1b[102;7u`）搜索光标下 `wr32`；空白文件发送同键断言 `No word under cursor` 且无 `SEARCH`。
   - `docs/search_keyboard_pty_test.py`：`Ctrl+Alt+F` 非编辑态（不选中查询、忽略字符/Backspace/`Ctrl+A`/粘贴）、`Ctrl+W` 面板导航、`Alt+J/K`、`F3`/`Alt+F3` 结果导航及 `Alt+F3` 的 Meta/xterm/kitty 编码。
4. **其他回归**：`cargo test --bin croft -- --test-threads=4 app::tests::search`、`every_command_matches_the_saved_registry`、`command_palette_with_a_typed_query`、`every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`、`every_listed_chord_runs_its_command`、`keyboard_routes` 相关测试与 `python3 docs/vim_pty_test.py`。
