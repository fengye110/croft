# 编辑器右键菜单：查找选中文字（Find in Files）

本文记录在编辑器文字选区右键菜单中加入全局查找入口的实现方案、边界、风险与回归测试。相关代码：

- 菜单构建：`src/app/right_click.rs::open_text_menu`
- 菜单动作定义与分发：`src/app/mod.rs::MenuAction`、`src/app/menus.rs::shortcut_for` / `dispatch_menu_action`
- 全局搜索输入与执行：`src/app/search.rs`、`src/widgets/search/fields.rs::SearchPanel`
- 相关文档：`docs/KEYBINDINGS.md`、`docs/VIM_TESTING.md`、`docs/vim优化.md` 第 6.10 节

## 1. 需求

在编辑框中选中文字后，右键菜单在现有剪贴板分组之后、`Command Palette` 之前追加 **Find in Files**（查找）菜单项；点击后将选中的文字填入左侧全局 `SEARCH` 侧栏并立即执行搜索，保留用户现有的搜索选项和 include/exclude 过滤条件。

## 2. 行为定义

### 2.1 菜单项显示条件

- 仅当编辑器当前存在**可搜索的非空白文本选区**时显示 `Find in Files`。
- 无选区、选区为纯空白、选区只包含换行/空行时不显示该项；没有任何选区时菜单与之前完全一致。
- 菜单项位置：剪贴板分组（`Cut` / `Copy` / `Paste`）之后，另起一个分隔线与 `Command Palette` 分开：

```text
---
Cut
Copy
Paste
---
Find in Files
---
Command Palette
```

- 菜单项没有默认快捷键，右键菜单打开后可用方向键 + `Enter` 触发；`Alt`+`M`、`Shift+F10` 和 `Menu` 键打开的是同一个编辑器右键菜单。

### 2.2 选中文字如何变成搜索词

取 `Editor::selection_text()` 的当前选区（菜单打开期间选区保留；点击菜单项时实时读取）：

1. **单行选区**：原样作为 query（保留中间及首尾空格，与全局搜索“按输入原样匹配空格”的语义一致），但整段 `trim()` 为空时不显示菜单项。
2. **多行选区**：Croft 的全局搜索输入框是单行输入框，且工作区扫描按行匹配；因此取第一条包含非空白字符的行（原样，保留缩进等行内字符）作为 query。全部行均为空/空白时不显示菜单项。
3. 若点击菜单项时选区已被清掉或变为不可搜索（防御性分支）：状态栏提示 `No text selected`，不改变 Search 面板状态。

### 2.3 点击后的动作

复用全局搜索的“设 query 并执行”流程：

1. 关闭编辑器内 find bar（`close_editor_find`），避免遮挡；
2. 调用 `set_sidebar_view(SidebarView::Search)`（侧栏隐藏时自动展开并聚焦）；
3. 用 `SearchPanel::set_query(query)` 只替换 query（清空旧选区/caret，防止旧字节范围落到更短文本上越界），**保留** `include` / `exclude` / `replace` / `opts`（Aa / ab / .* / Preserve Case）及 Replace/Details 行开关；
4. `select_all_query()` 后调用 `submit_search_query()` 执行工作区搜索。

该流程与前一步实现的 `search_word_under_cursor` 共用一个内部执行函数 `App::search_in_files(&mut self, query: String) -> bool`；`search_word_under_cursor` 继续沿用原有取词规则（单行选区 / 光标下 word / 左邻 word）与 `No word under cursor` 提示，不受右键菜单改动影响。

## 3. 实现要点

- `src/app/mod.rs`：新增 `MenuAction::SearchSelection`（右键菜单动作，无快捷键提示）。
- `src/app/right_click.rs::open_text_menu`：在剪贴板分组之后追加分隔线和 `MenuEntry::item("Find in Files", MenuAction::SearchSelection)`，仅在 `editor_selection_search_query().is_some()` 时加入。
- `src/app/menus.rs`：
  - `shortcut_for` 为 `MenuAction::SearchSelection` 返回 `None`（穷尽匹配，无默认快捷键）；
  - `dispatch_menu_action` 中分派到 `App::search_selection_in_files()`。
- `src/app/search.rs`：
  - 抽取 `fn search_in_files(&mut self, query: String) -> bool`；
  - `search_word_under_cursor` 改为调用它（空词提示保持原样）；
  - 新增 `pub(super) fn editor_selection_search_query(&self) -> Option<String>` 与 `pub(super) fn search_selection_in_files(&mut self)`。
- `src/app/tests/mod.rs`：`menu_row_actions`（菜单快捷键一致性测试的行走清单）加入 `MenuAction::SearchSelection`。

## 4. 边界与风险

- 编辑器的右键目标解析（`MenuTarget::Text`）本来就排除了 diff / sheet / image 这些非文本视图；本次不改动其范围。普通文本编辑视图及允许文本选区的视图按选区条件显示该项。
- 右键点击选区之外的位置可能移动光标/清除选区，此时菜单不会显示 `Find in Files`；若右键保持选区并显示菜单，菜单项在点击时读取当前选区。
- **多行选区只搜索第一条非空行**：Croft 全局搜索按行匹配且输入框单行，不支持把多行文本进行跨行匹配；若未来全局搜索支持多行查询，可同步扩展此规则。
- 菜单项无默认快捷键；不新增命令面板命令（若后续需要快捷键/命令面板入口，可再把 `search_selection_in_files` 注册为命令）。
- 菜单项文案为英文 `Find in Files`，与 Croft 全英文 UI 及现有 `Search: Replace in Files` 术语保持一致。
- 不改变 Vim `*`/`#` 编辑器内搜索，也不改变 `search_word_under_cursor` 命令的既有行为。

## 5. 回归验证

已按下列方式完成验证（2026-12-21）：

- 单元测试：`cargo test --bin croft -- --test-threads=4 app::tests::search` — 44 passed，包含新增 `search_selection_in_files_menu_action_seeds_global_search` 与原有 `search_word_under_cursor_seeds_the_global_search_panel`；覆盖菜单项显示/顺序、单行原样/多行首非空行/空白选区、filter/opts/replace 保留、find bar 关闭和空选区防御。
- 右键 golden：`src/app/tests/golden/right-click-editor.txt` 仅“a word selected”场景增加分隔线与 `Find in Files  =>  SearchSelection`，无选区场景不变；不带 bless 复跑 `cargo test --bin croft -- --test-threads=4 editor_right_click_menu_goldens` 通过。
- 真实 PTY Suite 10：`python3 docs/vim_pty_test.py` 输出 `ALL 10 REAL-ENVIRONMENT PTY VIM SUITES PASSED!`（真实 SGR 鼠标右键打开菜单、鼠标左键点击 `Find in Files`，SEARCH 显示 `? wr32`、2 results in 2 files 及两文件命中）。
- 菜单与文档契约：`every_right_click_row_has_a_keyboard_route`、`menu_actions_advertise_expected_shortcuts`、`off_macos_menu_shortcuts_use_linux_chords_without_mac_glyphs`、`every_shortcut_the_menus_advertise_is_on_a_walked_menu_row`、`every_palette_chord_is_on_the_f1_sheet_and_in_the_docs` 均通过。

详细回归命令与覆盖点：

1. **单元测试**（`src/app/tests/search.rs`、`src/app/tests/right_click.rs`）：
   - 选区非空时 `open_text_menu` 的菜单项包含 `Find in Files => SearchSelection`，无选区时不包含；
   - 单行选区使用原样文本（保留内部空格）、多行选区取第一条非空行、空白选区不显示该菜单项；
   - `dispatch_menu_action(MenuAction::SearchSelection, ..)` 后：关闭编辑器内 find bar、切入 Search 侧栏并聚焦、query 正确且全选、search run 递增、include/exclude/opts/replace 保持不变；
   - 无选区/清空选区后分派该动作提示 `No text selected` 且不破坏已有 query；
   - `search_word_under_cursor` 原有测试继续通过。
2. **右键菜单 golden**（`src/app/tests/golden/right-click-editor.txt`）：
   - 无选区场景保持逐字节不变；
   - 有选区场景在 clipboard 组与 Command Palette 之间新增分隔线及 `Find in Files  =>  SearchSelection`；
   - 用 `CROFT_BLESS=1 cargo test --bin croft -- --test-threads=1 editor_right_click_menu_goldens` 仅更新该场景，并复核 diff 不含无关变化。
3. **真实 PTY Suite 10**（`docs/vim_pty_test.py`）：
   - 临时工作区放 `a.txt`（`let wr32 = 1;`）与 `b.txt`（`wr32 and more`），打开 `a.txt`；
   - Vim `w` 到 `wr32`，`v` + `e` 选中整个 `wr32`（Visual 模式）；
   - 从虚拟终端屏幕读取 `wr32` 单元格坐标，发送 xterm SGR 鼠标右键按下/释放事件，断言菜单出现并包含 `Find in Files`；
   - 从屏幕找到 `Find in Files` 所在行/列，发送 SGR 鼠标左键点击；
   - 断言左侧出现 `SEARCH`、`? wr32`、`2 results in 2 files` 以及 `a.txt:1: let wr32 = 1;` / `b.txt:1: wr32 and more` 命中，文件内容不被修改；
   - 同步更新 `docs/VIM_TESTING.md` 的套件计数/说明与 `docs/vim优化.md` 6.8 的套件计数。
4. **其他回归**：`cargo test --bin croft -- --test-threads=4 app::tests::search`、`every_command_matches_the_saved_registry`、`command_palette_with_a_typed_query`、`every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`、`keyboard_routes` 相关测试与 `python3 docs/vim_pty_test.py`。
