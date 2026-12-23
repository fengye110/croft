# Quick Open 与选择器窗口导航与翻页

状态：**已实现**

本文记录 Go to File（`Ctrl+P`，占位符 `Search files by name`）、Command Palette（`Ctrl+Shift+P`，或在 Go to File 输入 `>`）以及 Go to Symbol 等选择器窗口的行/页导航：`Ctrl+J`/`Ctrl+K` 上下移动一行，`Ctrl+F` 向下翻一页、`Ctrl+B` 向上翻一页并选中新页的第一行（置顶高亮）。第 1–4 节为最初的 Go to File / Command Palette 调整，第 5 节记录随后扩展到其余选择器窗口的实现与验证，第 6 节记录 `Alt+N` / `Alt+P` 的循环导航。

相关代码与文档：

- 文件查找按键与翻页：`src/app/search.rs`（`handle_file_finder_key`）、`src/widgets/file_finder.rs`（`page_down`、`page_up`）
- 命令面板按键与翻页：`src/app/commands.rs`（`handle_command_palette_key`）、`src/widgets/command_palette.rs`（`page_down`、`page_up`、标题）
- 卡片 footer 与按键标注：`src/widgets/quick_input.rs`（`Input::page_nav`、`Input::ctrl_jk_nav`）
- 键位与 F1 描述：`docs/KEYBINDINGS.md`、`src/widgets/shortcuts.rs`
- 标题本地化：`src/i18n.rs`、`assets/i18n/de.json`、`assets/i18n/es.json`
- 真实 PTY 验证：`docs/quick_input_nav_pty_test.py`
- 相关文档：`docs/QUICK_OPEN_NAV_HIGHLIGHT.md`（Go to File footer 与 16 色高亮）、`docs/QUICK_OPEN_PREFIX.md`（模式前缀退格回 Go to File）
- 其他选择器窗口的导航（第 5 节）：`src/widgets/picker_rows.rs`（共享页步长与分组页首 helper）、`src/widgets/{symbol_picker,workspace_symbols,process_picker,zoxide_jump,branch_picker,list_picker,path_picker}.rs`、`src/app/tests/palette.rs`、`docs/picker_nav_pty_test.py`

## 1. 需求

1. Go to File（`Search files by name`）和 Command Palette 中：
   - `Ctrl+F` 向下翻一页结果；
   - `Ctrl+B` 向上翻一页结果；
   - 翻页后选中新页的第一行并置于列表顶部高亮（不再让选中行停在列表最后一行）。
2. Command Palette 也支持 `Ctrl+J` 选中下一项、`Ctrl+K` 选中上一项，并在用法提示中标注：
   - surfaces 卡片 footer 显示 `↑↓ Ctrl+J/Ctrl+K navigate  Ctrl+F/Ctrl+B page   ↵ run   esc close`；
   - boxed 标题显示 `Command Palette — Esc to close, ↑/↓ or Ctrl+J/K to navigate, Enter to run`；
   - F1 快捷键参考与 `docs/KEYBINDINGS.md` 同步说明。

## 2. 实现要点

### 2.1 翻页步长与边界

- `FileFinder` 和 `CommandPalette` 各新增 `page_down()` / `page_up()`：
  - 一页步长取上一次渲染记录的可见列表行数 `last_inner_height`；第一帧渲染前 `last_inner_height == 0` 时回退为 10 行；
  - 以当前视口顶行 `scroll` 为基准翻页，而不是用 `selected / step` 推算页号；渲染在方向键/`Ctrl+J`/`Ctrl+K` 把选中行移出可视区时会修正 `scroll`（向下只滚到选中行刚好可见，向上让选中行成为顶行），因此 `scroll` 与 `selected` 可能相差一行或不在页大小的整数倍上；
  - `page_down()` 计算 `target = scroll.saturating_add(step)`；若 `target >= results.len()`（视口已显示到最后一个结果/结果不足一页）保持不动，否则设置 `selected = scroll = target`，使新页第一行位于列表顶部；
  - `page_up()` 在 `scroll == 0`（已在顶部）时保持不动；否则计算 `target = scroll.saturating_sub(step)`，设置 `selected = scroll = target`；
  - 空结果时两个方法均不动；渲染的自动滚动修正不会再在翻页时把新选中行推到列表最后一行；
  - 反例（也是回归用例，30 条结果、可见 13 行）：按 13 次 `↓`/`Ctrl+J` 后 `selected=13, scroll=1`，此时 `Ctrl+F` 以 `scroll=1` 为基准到 14（而不是 `13/13` 得到 26 而跳过 14..25）；`Ctrl+F` 到 13 后按 `↑` 得 `selected=12, scroll=12`，`Ctrl+B` 以 `scroll=12` 为基准回到 0（而不是 `12/13 == 0` 而不动）。
- 按键处理：
  - `handle_file_finder_key` 新增 `(KeyCode::Char('f'), KeyModifiers::CONTROL) => finder.page_down()` 与 `(KeyCode::Char('b'), KeyModifiers::CONTROL) => finder.page_up()`；
  - `handle_command_palette_key` 新增 `Ctrl+J`/`Ctrl+K` → `select_next()`/`select_prev()`，以及 `Ctrl+F`/`Ctrl+B` → `page_down()`/`page_up()`。
- `page_down()`/`page_up()` 仅由 `Ctrl+F`/`Ctrl+B` 调用；`PageUp`/`PageDown` 在按键处理中循环调用 `select_prev()`/`select_next()` 10 次，保持原有固定 10 行步长，本次不改变其既有 key-ledger 行为。
- 这些快捷键在 `key_input.rs` 的模态分发中优先交给打开的控制器，因此不会落到全局 `Ctrl+J`（终端面板）、`Ctrl+K`（chord leader）、`Ctrl+F`（编辑器查找）或 `Ctrl+B`（侧栏开关）。

### 2.2 Command Palette footer / 标题标注

- `quick_input::Input` 新增 `page_nav: bool`，footer 的候选组合扩展为 `(nav, page, modes)`：
  - nav：`0` 仅箭头、`1` 紧凑 `Ctrl+J/K`、`2` 完整 `Ctrl+J/Ctrl+K`；
  - page：`0` 无、`1` 紧凑 `Ctrl+F/B page`、`2` 完整 `Ctrl+F/Ctrl+B page`；
  - modes：沿用 Go to File 的 `0`–`3` 模式提示档位。
- Command Palette 的 surfaces 卡片传入 `ctrl_jk_nav: true, page_nav: true, mode_hints: false`：在 84 列卡片（120 列终端）中 footer 完整显示
  `↑↓ Ctrl+J/Ctrl+K navigate  Ctrl+F/Ctrl+B page   ↵ run   esc close`（65 列）。
  卡片变窄时依次降级：`Ctrl+F/Ctrl+B` → `Ctrl+F/B page`，再降 `Ctrl+J/K`，最后丢弃 page 提示，始终保留 `↵ run` 与 `esc close`。
- Go to File 保持 `ctrl_jk_nav: true, page_nav: false, mode_hints: true`：它的 84 列 footer 已被 `Ctrl+J/Ctrl+K navigate` 和 `@ symbol > cmd # workspace : line` 占满，翻页键不重复塞入该行，而是由 F1 与 `docs/KEYBINDINGS.md` 标注。
- boxed 主题的 Command Palette 标题更新为
  `Command Palette — Esc to close, ↑/↓ or Ctrl+J/K to navigate, Enter to run`；
  对应更新 `src/i18n.rs` 的可翻译表、`assets/i18n/de.json`、`assets/i18n/es.json` 和 `src/app/tests/settings.rs` 的德语测试目录。
- `src/widgets/shortcuts.rs` 的 Quick Open / Command Palette 描述补充 `Ctrl+J/K navigate, Ctrl+F/B page to its first row`。

## 3. 边界与影响

- 仅识别无 Shift/Alt 的 `Ctrl+F` / `Ctrl+B`（与 `Ctrl+J` / `Ctrl+K` 一致）；普通字母仍输入查询。
- 翻页大小随终端高度和结果数量变化（卡片可见列表行数）；翻页后选中行位于新页第一行并置顶（`selected == scroll`）；视口已到末尾（`scroll + step >= len`）按 `Ctrl+F`、`scroll == 0` 按 `Ctrl+B` 保持当前选择不动；方向键或 `Ctrl+J`/`Ctrl+K` 滚动后翻页仍从当前视口顶行推进一页。
- 模态控制器拥有键盘，以上快捷键不会触发背后的编辑器、侧栏或终端动作；`Esc` 关闭行为不变。
- 命令面板打开时 `Ctrl+K` 不再布防 chord leader（此前也不进入全局 leader，但现在是选上一项）。
- 影响的 golden：
  - `src/app/tests/golden/command-palette.txt`：仅第 14 行 footer 及对应样式区间更新为带 `Ctrl+J/Ctrl+K navigate` 与 `Ctrl+F/Ctrl+B page` 的文案；
  - `src/app/tests/golden/key-ledger.txt`：仅 palette 上下文的 `ctrl+f`、`ctrl+j`、`ctrl+k ctrl+f`、`ctrl+k ctrl+j` 四条记录由 `-` 更新为新选中项（`Ctrl+F` 页向下、`Ctrl+J` 下一项），其余未变（手写替换，避免 blessing 顺带重排既有 `shift+tab` 基线）；
  - `src/app/tests/golden/quick-open.txt` 不变（Go to File footer 本次不变）。
- 顺带修复 `:` 模式下的边缘状态（见 `docs/QUICK_OPEN_PREFIX.md`）：修饰键 Backspace 以文本方式删掉前导 `:` 后清除 `line_prefix`，之后普通 Backspace 仍可回 Go to File。

## 4. 回归验证

1. **真实 PTY（最新构建二进制）**：
   - `cargo build --bin croft`
   - `python3 docs/quick_input_nav_pty_test.py`：通过，覆盖 surfaces（Croft Loch）与 boxed（Croft Black）：
     - Go to File 输入 `file` 得到 30 个结果：`Ctrl+F` 第一次翻到下一页第一行（surfaces 列表高 13 行故为 `file14.rs`，boxed 列表高 14 行故为 `file15.rs`），该行位于列表顶部原第一行的屏幕行 `y0`；第二次翻到最后一页第一行（`file27.rs` / `file29.rs`）仍在顶部；第三次在最后一页保持该选择不动；`Ctrl+B` 依次回到上一页第一行与 `file01.rs`，均在顶部且内容与之前一致；
     - 随后从 `file01.rs` 连按 20 次 `Ctrl+J` 使选中行滚到列表底部（渲染已将视口滚下），再按 `Ctrl+F`：选中的是紧随其后的下一个文件（`file22.rs`）且位于列表顶部 `y0`，验证翻页以视口顶行而不以 `selected / page` 为基准；
     - Command Palette 中 `Ctrl+J` 下移一行、`Ctrl+K` 回到原行；`Ctrl+F` 两次分别翻到后续页第一行且都位于列表顶部 `py0`，`Ctrl+B` 两次分别回到上一页第一行与初始第一行 `py0`；
     - surfaces 命令面板 footer 包含 `Ctrl+J/Ctrl+K navigate` 与 `Ctrl+F/Ctrl+B page`；boxed 标题包含 `↑/↓ or Ctrl+J/K to navigate`；
   - `python3 docs/quick_open_nav_highlight_pty_test.py`：truecolor 与 16 色两轮通过；
   - `python3 docs/quick_open_prefix_pty_test.py`：boxed 与 surfaces 两轮通过（含更新后的 boxed Command Palette 标题）。
2. **定向单元测试（清除 SSH 环境变量后运行）**：
   - `widgets::quick_input`：**18 passed, 0 failed**（新增 `footer_advertises_navigation_and_page_keys_for_the_command_palette`）；
   - `widgets::command_palette`：**8 passed, 0 failed**（`page_movement_uses_the_visible_rows_and_clamps` 断言翻页后 `selected == scroll` 为新页第一行、首尾边界，以及 `selected=7, scroll=1` 时 `Ctrl+F` 到 8、`selected=6, scroll=6` 时 `Ctrl+B` 回 0 的视口顶行回归；另断言 footer 标注）；
   - `widgets::file_finder`：**20 passed, 0 failed, 1 ignored**（与 `app::tests::palette` 共同覆盖 `FileFinder::page_down`/`page_up` 的新语义）；
   - `widgets::list_picker`：**7 passed, 0 failed**；
   - `widgets::shortcuts`：**15 passed, 0 failed**；
   - `i18n::`：**7 passed, 0 failed**；
   - `app::tests::palette`：**43 passed, 0 failed**（`quick_open_ctrl_f_and_ctrl_b_page_through_results` 与 `command_palette_ctrl_j_k_and_page_keys_move_the_selection` 断言翻页后高亮新页第一行并置顶；新增 `quick_open_paging_uses_the_scrolled_viewport_top` 与 `command_palette_paging_uses_the_scrolled_viewport_top`，在按键间真实 `draw` 后覆盖 `Ctrl+J` 滚到底再 `Ctrl+F`、`Ctrl+F` 后按 `↑`/`Ctrl+K` 再 `Ctrl+B` 两条审查指出的脱节路径；`:` 模式修饰键 Backspace 后仍可回退的断言保留）；
   - `app::tests::keybindings`：**47 passed, 0 failed**；
   - `app::tests::key_ledger`：**21 passed, 0 failed**（页面翻页定位调整不改变 `key-ledger.txt`，本轮复跑 palette 上下文测试通过）；
   - `app::tests::settings::chrome_titles_palette_and_prompts_come_from_the_catalog`：**1 passed, 0 failed**；
   - `app::tests::golden`：**28 passed, 0 failed**（翻页定位与视口基准调整均不刷新任何 golden：第 3 节记录的首轮 footer/ledger 更新保持不变，`command-palette.txt`、`key-ledger.txt`、`quick-open.txt` 均未再变）。
3. **脚本检查**：
   - `python3 scripts/release.py check 340971a88 HEAD`：通过；
   - `python3 scripts/check_doc_ownership.py 340971a88 HEAD`：通过。
4. **验证顺序**：
   - 本次严格按 `AGENTS.md`：先 `cargo build --bin croft` 构建最新二进制，再运行真实 PTY 脚本通过，之后才运行定向测试、key-ledger 与 golden。首轮 footer/ledger 改动按要求先 PTY 后测试并仅刷新对应 golden；第二轮翻页定位调整（选中新页第一行并置顶）重新构建最新二进制后，真实 PTY 脚本按新断言（`y1 == y0`、连续翻页到末页保持第一行置顶）通过；第三轮按审查反馈把翻页基准从 `selected / step` 改为视口顶行 `scroll` 后，重新构建最新二进制并先跑真实 PTY（含 `Ctrl+J` 连按 20 次滚到底再 `Ctrl+F` 落到下一个结果顶行），之后运行定向测试（`app::tests::palette` 含新增滚动后翻页回归测试共 43 passed）、palette key-ledger 与 golden，均通过且无需刷新 golden。

## 5. 扩展到 Go to Symbol 与其他选择器窗口

### 5.1 纳入范围

同一类带列表的选择器窗口全部接入 `Ctrl+J`/`Ctrl+K` 行导航与 `Ctrl+F`/`Ctrl+B` 视口翻页：

- 无分组列表：`SymbolPicker`（Go to Symbol in Editor）、`WorkspaceSymbolPicker`（Go to Symbol in Workspace）、`ProcessPicker`（Attach to Python Process）、`ZoxideJump`（Jump / Add Folder to Workspace）、`BranchPicker`（Checkout / Create Branch）。
- 带分组标题/分隔符的列表：`ListPicker`（Quick Fix、Color Theme、Settings、Stash 等所有列表选择器）、`PathPicker`（Open File / Open Folder）。
- 复用 `ContextMenu` 的 Go to References / Go to Implementations 位置选择器：在 `handle_menu_key` 中把 `Ctrl+J`/`Ctrl+K` 映射到 `move_cursor`，把 `Ctrl+F`/`Ctrl+B` 映射到新增的 `ContextMenu::page_viewport`（视口顶行基准 + `page_start_row`）。
- Go to Line（`:` 模式的 `InputPrompt`）是单行输入、Go to Definition/Declaration/Type Definition 直接跳转，不存在列表，无需导航。

### 5.2 共享翻页 helper 与视口基准

`src/widgets/picker_rows.rs` 增加：

- `page_rows(last_inner_height)`：可见页行数取上次渲染的列表高度，首帧前回退 10（与 FileFinder/CommandPalette 原有行为一致）。
- `page_down_row(scroll, page, len)` / `page_up_row(scroll, page, len)`：以视口顶行 `scroll` 为基准加减一页；`target >= len` 或 `scroll == 0` 时保持不动。FileFinder、CommandPalette 与原实现等价地复用这两个 helper。
- `PageRow`（`Selectable(sel_idx)` / `Header` / `Other`）与 `page_start_row(display, target)`：在混合了分组标题、分隔符、提示行的显示行列表中，从 `target` 起找到首个可选项；若它正上方紧邻分组标题，则把标题作为新页第一行（标题置顶、其下首个可选项高亮），其余非可选行（分隔符、Note）跳过。

各无分组 picker 的 `page_down`/`page_up` 与 FileFinder 相同：`selected = scroll = target`，新页第一行置顶高亮，尾页保持完整逻辑（`target < len` 才移动）。

`ListPicker` / `PathPicker` 的 `scroll` 是**显示行**偏移（含组头/分隔符/Note），而 `selected` 是匹配项/统一项索引，因此：

- `ListPicker` 以 `last_list.height` 为可见行数；`PathPicker` 以 `last_rows.height` 为可见行数。
- 翻页时将目标限制在最后一屏内：`max_scroll = display.len() - visible`；`scroll >= max_scroll` 时 `Ctrl+F` 不动，否则 `target = min(scroll + visible, max_scroll)`（`Ctrl+B` 为 `target = scroll - visible`），再用 `page_start_row` 落到首个可选项并保留紧邻组头。
- 边界防卡死：若 `target` 正好是 `max_scroll`、而紧邻 `display[target]` 上方的组头会让页顶回退到 `max_scroll - 1`（或单行视口使页顶回到当前 `scroll`），则直接以 `target` 为页顶并选中该处可选项；渲染的 `sync_scroll_for_display` 在 `scroll == max_scroll` 时也不再为顶行组头/分隔符回退（`scroll < max_scroll` 时才保留原回退行为），保证最后一行可见且下一次 `Ctrl+F` 不会重复原页。`ContextMenu::page_viewport` 对同一情形（头行在 `max_top - 1`）采用相同回退逻辑。
- 结果：新页以首个可选项（或其紧邻分组标题）开头，高亮落在首个可选项；底部屏幕与逐行滚动时的 `sync_scroll_for_display` 上限保持一致。
- 初始未渲染时高度 0 由 `page_rows(0)=10` 处理；进行中的输入过滤会重置 `scroll/selected`，不影响翻页。

### 5.3 按键接入

各模态 handler 都在 `key_input.rs` 的模态分发中优先于全局键，新增精确的 `KeyModifiers::CONTROL` 匹配：

- `handle_go_to_symbol_key`、`handle_workspace_symbols_key`、`handle_process_picker_key`、`handle_branch_picker_key`、`handle_zoxide_jump_key`：`Ctrl+J`→`select_next`、`Ctrl+K`→`select_prev`、`Ctrl+F`→`page_down`、`Ctrl+B`→`page_up`；原有 `PageUp`/`PageDown` 保持循环 10 次 `select_prev`/`select_next`。
- `handle_path_picker_key`：在 `match key.code` 前拦截 `CONTROL` 字母键做同样四件事。
- `handle_list_picker_key`：同样四键，并置 `selection_maybe_changed`，颜色主题选择器翻页也实时预览新选中主题。
- `handle_menu_key`（位置选择器/普通菜单）：`Ctrl+J`/`Ctrl+K` 调用 `move_cursor`；`Ctrl+F`/`Ctrl+B` 调用 `page_viewport`——以菜单当前层 `scroll` 为顶行，向下目标 `min(scroll + step, len - step)`、向上 `scroll - step`，用 `PageRow`/`page_start_row` 跳过分割线与标题并保留标题，选中新页首个可选条目并同步 `scroll`/`submenu_scroll`。
- `key_input.rs` 的 `Cmd+K` leader 布防在菜单模态分发之前，因此在非 vim 编辑器等 `Ctrl+K` 会进入 leader 的焦点下，给 `context_menu.is_some()` 且精确 `Ctrl+K` 的情况放行：让该键落到菜单模态分发而不是布防 leader；`handle_menu_key` 收到后按上一行处理，也不会残留等待中的 leader 状态。
- 由于模态优先，选择器内的这些组合键不会触发全局 `Ctrl+J`（终端面板）、`Ctrl+K`（leader）、`Ctrl+F`（编辑器查找）或 `Ctrl+B`（侧栏）。

### 5.4 界面标注

- `SymbolPicker` 标题：`Go to Symbol — ↑/↓ Ctrl+J/K navigate, Ctrl+F/B page, Enter go, : line, Esc close`。
- `WorkspaceSymbolPicker` 标题：`Go to Symbol in Workspace — ↑↓ Ctrl+J/K nav, Ctrl+F/B page, Enter go, Alt+Enter tab, Esc`。
- `ProcessPicker` 标题：`Attach to Python Process — ↑/↓ Ctrl+J/K, Ctrl+F/B page, Enter attach, Esc close`。
- `BranchPicker` 标题：`Checkout / Create Branch — ↑/↓ Ctrl+J/K, Ctrl+F/B page, Enter, Esc`。
- `ZoxideJump` 标题：`Jump (zoxide) — ↑↓ Ctrl+J/K, Ctrl+F/B page, Enter go, Esc`；Add Folder 模式为 `Add Folder to Workspace — ↑↓ Ctrl+J/K, Ctrl+F/B page, Enter add, Esc`。
- `ListPicker`：boxed 标题改为 `{title} — ↑↓ Ctrl+J/K, Ctrl+F/B page, Enter select, Esc`；surfaces 卡片传入 `ctrl_jk_nav: true, page_nav: true`（`mode_hints: false`），footer 自动按宽度降级显示导航与翻页提示。
- `PathPicker`：Suggestions 标题更新为保留原说明的 `Suggestions  N matches · ↑↓ Ctrl+J/K · Ctrl+F/B page · Tab cycle · Enter complete`（`N matches` 按单复数变化），底部提示更新为 `↑↓ Ctrl+J/K choose · Ctrl+F/B page · Tab · Enter · Esc`。
- `src/widgets/shortcuts.rs` 与 `docs/KEYBINDINGS.md` 同步补充 Go to Symbol、zoxide、Quick Fix、Attach to Python Process、branch picker 与 References/Implementations 选择器的导航说明；F1 与文档写明的 `PageUp`/`PageDown` 固定 10 行步长不变。
- 标题变长后，`render_symbol_picker`、`render_workspace_symbols`、`render_process_picker`、`render_branch_picker`、`render_list_picker` 在 `framed_overlays()` 分支重绘标题时都按 `rect.width.saturating_sub(2)` 截断 `set_span`，不会越过边框覆盖弹窗旁的背景。
- 以上标题并非经 `tr()` 翻译的字符串，未新增 i18n key；`assets/i18n/*` 无需改动。

### 5.5 测试与验证

- Widget 单元测试（`cargo test --bin croft page_`：**42 passed, 0 failed**）：
  - `picker_rows::tests::page_start_row_keeps_a_group_header_with_its_first_item`：组头前置、组中命中、分割/提示行跳过与末尾边界。
  - `symbol_picker`、`workspace_symbols`、`process_picker`、`zoxide_jump`、`branch_picker` 各新增 `page_movement_uses_the_rendered_viewport_top`：翻页到新页首行、`Ctrl+B` 返回、`selected/scroll` 分离时以 `scroll` 为基准、末页/首页钳制。
  - `list_picker` 新增分组翻页（Beta 组头 + 首个 item 置顶高亮、末页钳制）、`page_down_at_the_last_window_does_not_stick_on_a_group_header`（末页组头不再卡死，渲染回退也不会覆盖末页窗口）与 boxed 标题 / surfaces footer 导航标注测试；`widgets::list_picker`：**10 passed, 0 failed**。
  - `path_picker` 新增无查询翻页（Current folder 组头保持）、带 suggestions 翻页（跳过分隔符、Current folder 组头保持）与 `page_down_at_the_last_window_does_not_stick_on_the_folder_header` 测试；`widgets::path_picker`：**20 passed, 0 failed**。
  - 标题截断回归 `long_title_is_clipped`（symbol/workspace/process/branch 四个 picker，外加 `list_picker` 的框内断言）全部通过（**4 passed, 0 failed**）。
- 整机测试 `src/app/tests/palette.rs`：**48 passed, 0 failed**：
  - `symbol_pickers_answer_ctrl_j_k_and_page_keys`（Go to Symbol Editor/Workspace）
  - `process_branch_and_zoxide_pickers_answer_ctrl_j_k_and_page_keys`
  - `list_and_path_pickers_answer_ctrl_j_k_and_page_keys`
  - `location_picker_menu_answers_ctrl_j_k_and_page_keys`（Go to References/Implementations 菜单）
  - `menu_paging_does_not_stick_on_a_header_at_the_last_window`（`ContextMenu::page_viewport` 在末尾窗口遇到头行时仍推进到 `max_top`，渲染后保持且再次 `Ctrl+F` 不动）
  这些测试在按键间调用 `draw(&mut app, 120, 40)`，用实际记录的列表高度计算页大小并断言按键路由不会触发全局快捷键。
- 真实 PTY 测试：新增并扩展 `docs/picker_nav_pty_test.py`，在最新构建的二进制中通过，覆盖：
  - 分别用 surfaces（默认）与 boxed（`theme: black`）打开 Go to Symbol（`Ctrl+P` → `@`）与 Checkout / Create Branch（命令面板 `Git: Checkout to…`），验证 `Ctrl+J`/`Ctrl+K` 上下移动、`Ctrl+F`/`Ctrl+B` 翻页置顶新页首行、末页保持不变，以及标题中列出导航键；
  - 同样两种主题下的 ListPicker（命令面板 `Git: View Stash…`，30 个 stash）：`Ctrl+J`/`Ctrl+K` 逐行移动，`Ctrl+F` 逐页选中新页首项（`stash@{7}` → `stash@{14}` → `stash@{21}` → `stash@{23}`）并显示末项 `stash@{29}`，末页再次 `Ctrl+F` 不动，`Ctrl+B` 回到第一页；
  - 分组 ListPicker（命令面板 `Preferences: Color Theme`）：`Ctrl+F` 持续翻页并稳定停留在包含 `High Contrast Light` 的最后一页，再按 `Ctrl+F` 画面不变，`Ctrl+B` 能翻回上一页；
  - PathPicker（`File` 菜单 → `Open File…`，20 行终端和 8 个文件，列表比视口多一行）：初始看不到 `file07.txt`，`Ctrl+F` 必须到达末页窗口使 `file07.txt` 可见并把 `..` 置顶选中（验证 Current folder 组头不会把末页卡回上一行），再次 `Ctrl+F` 不动，`Ctrl+B` 回到带 `Current folder` 标题的第一页；
  - 以 `vim_mode: false` 的编辑器用 `Shift+F10` 打开右键菜单，验证 `Ctrl+J`/`Ctrl+K` 移动选中行且 `Ctrl+K` 不会布防全局 leader；
  - 既有三个 quick-input PTY 脚本（`quick_input_nav_pty_test.py`、`quick_open_nav_highlight_pty_test.py`、`quick_open_prefix_pty_test.py`）复跑通过。
- 其他相关回归：`widgets::` 全量、`app::tests::golden`、`app::tests::keybindings`、`app::tests::key_ledger`、`app::tests::settings`、`app::tests::menus`、`app::tests::popups`、`app::tests::explorer`、`app::tests::scm` 与 `i18n::` 均通过（`app::tests::debug` 中需要本机 `lldb-dap` 的两项因环境未安装 LLVM 而失败，与本次改动无关）。
- 验证顺序按 `AGENTS.md`：每次改动后先 `cargo build --bin croft`，运行 `python3 docs/picker_nav_pty_test.py` 与既有三个 quick-input PTY 脚本通过，再运行定向单元/集成/golden 测试与文档/release 检查。

## 6. `Alt+N` / `Alt+P` 循环导航

### 6.1 行为

在原有的 `Ctrl+J`/`Ctrl+K`（到两端停住）之外新增两条循环导航键：

- `Alt+N`：选中下一项；当选中项是最后一项时，下一次回到第一项。
- `Alt+P`：选中上一项；当选中项是第一项时，下一次回到最后一项。

空列表（或过滤后无匹配）按键无操作；只有一项时选中项不变；带分组标题或分隔符的列表只在这两者之间循环，`ListPicker` 的分组标题仍随其首个条目显示；`ContextMenu` 在顶层及已打开的子菜单当前层内跳过 `Separator` / `Header`，并且不关闭菜单。带滚动视口的 picker 在循环到看不见的行时，由渲染时的滚动同步把选中行带入视野。

### 6.2 按键接入与范围

- 为每个列表组件新增 `select_next_wrapped()` / `select_prev_wrapped()`：`CommandPalette`、`FileFinder`、`SymbolPicker`、`WorkspaceSymbolPicker`、`ProcessPicker`、`BranchPicker`、`ZoxideJump`、`PathPicker`、`ListPicker`、`HistoryPopup`、`SettingsEditor`；`ContextMenu` 新增 `move_cursor_wrapped(down)`。
- 在各模态 handler 中拦截 `KeyModifiers::ALT` 的 `n`/`p`：
  - `src/app/commands.rs`（Command Palette）
  - `src/app/search.rs`（Go to File）
  - `src/app/language_servers/go_to_symbol.rs` 与 `workspace_symbols.rs`
  - `src/app/debugger/attach.rs`
  - `src/app/explorer.rs`（zoxide jump）
  - `src/app/path_picker.rs`
  - `src/app/scm.rs`（Checkout / Create Branch）
  - `src/app/prompts.rs`（ListPicker，含颜色主题实时预览）
  - `src/app/terminal_tools.rs`（命令历史弹窗；在普通字符输入分支之前拦截，避免 `n`/`p` 被写进查询）
  - `src/app/settings.rs`（Settings editor）
  - `src/app/menus.rs`（`ContextMenu`，顶层与子菜单）
- 这些按键都在 picker/菜单自己的模态分发中处理，因此不会到达背后的编辑器/终端/侧栏；Search 侧栏输入框的 `Alt+P`（Preserve Case）不受影响（没有打开任何 picker 时仍由 `handle_search_key` → `search_toggle_for_key` 处理）。`Ctrl+J/K`、菜单内的 `Alt+J/K`/`Ctrl+J/K` 及 `Ctrl+F/B` 的既有行为保持不变（仍在两端停住，不循环）。
- 编辑器内已有的 `Alt+J`/`Alt+K` 标签页切换（循环）不变；`Alt+N/P` 不绑定到编辑器动作。

### 6.3 界面与文档

- `src/widgets/shortcuts.rs` 的 Quick Open、Command Palette、Go to Symbol、zoxide、Quick Fix、References/Implementations、Attach to Python Process、菜单导航与 `Alt+J/K` 描述补充 `Alt+N/P` 循环说明。
- `docs/KEYBINDINGS.md` 同步补充各选择器、Path picker、Branch picker、References、Attach 与右键菜单段落。
- 编辑器右键菜单显示 `Find in Files` 时该行位于第一项、`Show Definition` 第二项，并按平台显示 `Ctrl+Alt+F`（macOS `⌥⌘F`），见 `docs/EDITOR_CONTEXT_MENU.md`。

### 6.4 测试与验证

- Widget 单元测试：`wrapped_navigation_cycles_both_ends` 覆盖命令面板、文件查找、Go to Symbol、Workspace Symbols、进程选择、分支选择、zoxide、路径选择、ListPicker、命令历史与 Settings editor（首→尾、尾→首、单项与空列表）。
- App 集成测试：`app::tests::palette::alt_n_and_alt_p_wrap_in_every_picker` 通过真实 `handle_key` 路由验证所有 picker handler 并断言查询文本不被 `n`/`p` 污染；`app::tests::menus::alt_n_and_alt_p_wrap_the_open_context_menu` 覆盖跳过分隔符/标题、顶层与子菜单内回绕；`app::tests::keybindings` 增加菜单快捷键显示为 `⌥⌘F` / `Ctrl+Alt+F` 的断言。
- 真实 PTY 测试：`python3 docs/alt_n_p_wrap_pty_test.py`（最新 `cargo build --bin croft` 后运行）在 surfaces 与 boxed 两种主题下覆盖 Go to Symbol、Go to File、Command Palette、stash ListPicker；在默认主题（vim off）下覆盖编辑器右键菜单（`Alt+N/P` 单步与首尾回绕，并断言首行为 `Find in Files` 且快捷键区域显示 `Ctrl+Alt+F`、第二行为 `Show Definition`、第三行为 `Go to Definition`）；并验证 Search 侧栏 `Alt+P` 仍切换 Preserve Case on/off。
- key-ledger：Command Palette 上下文中 `alt+p` 从“输入字符 p”变为“选中上一项（回绕到最后一项）”，对应行已在 `src/app/tests/golden/key-ledger.txt` 中更新。
