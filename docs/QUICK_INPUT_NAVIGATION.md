# Quick Open 与 Command Palette 导航与翻页

状态：**已实现**

本文记录 Go to File（`Ctrl+P`，占位符 `Search files by name`）与 Command Palette（`Ctrl+Shift+P`，或在 Go to File 输入 `>`）的行/页导航调整：`Ctrl+F` 向下翻一页、`Ctrl+B` 向上翻一页，以及 Command Palette 的 `Ctrl+J`/`Ctrl+K` 行导航和界面用法标注。

相关代码与文档：

- 文件查找按键与翻页：`src/app/search.rs`（`handle_file_finder_key`）、`src/widgets/file_finder.rs`（`page_down`、`page_up`）
- 命令面板按键与翻页：`src/app/commands.rs`（`handle_command_palette_key`）、`src/widgets/command_palette.rs`（`page_down`、`page_up`、标题）
- 卡片 footer 与按键标注：`src/widgets/quick_input.rs`（`Input::page_nav`、`Input::ctrl_jk_nav`）
- 键位与 F1 描述：`docs/KEYBINDINGS.md`、`src/widgets/shortcuts.rs`
- 标题本地化：`src/i18n.rs`、`assets/i18n/de.json`、`assets/i18n/es.json`
- 真实 PTY 验证：`docs/quick_input_nav_pty_test.py`
- 相关文档：`docs/QUICK_OPEN_NAV_HIGHLIGHT.md`（Go to File footer 与 16 色高亮）、`docs/QUICK_OPEN_PREFIX.md`（模式前缀退格回 Go to File）

## 1. 需求

1. Go to File（`Search files by name`）和 Command Palette 中：
   - `Ctrl+F` 向下翻一页结果；
   - `Ctrl+B` 向上翻一页结果。
2. Command Palette 也支持 `Ctrl+J` 选中下一项、`Ctrl+K` 选中上一项，并在用法提示中标注：
   - surfaces 卡片 footer 显示 `↑↓ Ctrl+J/Ctrl+K navigate  Ctrl+F/Ctrl+B page   ↵ run   esc close`；
   - boxed 标题显示 `Command Palette — Esc to close, ↑/↓ or Ctrl+J/K to navigate, Enter to run`；
   - F1 快捷键参考与 `docs/KEYBINDINGS.md` 同步说明。

## 2. 实现要点

### 2.1 翻页步长与边界

- `FileFinder` 和 `CommandPalette` 各新增 `page_down()` / `page_up()`：
  - 一页步长取上一次渲染记录的可见列表行数 `last_inner_height`；第一帧渲染前 `last_inner_height == 0` 时回退为 10 行；
  - 选择索引钳制在 `[0, results.len() - 1]`，空结果时不动；
  - 滚动位置仍由现有渲染逻辑根据 `selected`、`scroll` 和可见行数修正，翻页后选中行保持在可视区内。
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
- `src/widgets/shortcuts.rs` 的 Quick Open / Command Palette 描述补充 `Ctrl+J/K navigate, Ctrl+F/B page`。

## 3. 边界与影响

- 仅识别无 Shift/Alt 的 `Ctrl+F` / `Ctrl+B`（与 `Ctrl+J` / `Ctrl+K` 一致）；普通字母仍输入查询。
- 翻页大小随终端高度和结果数量变化（卡片可见列表行数）；结果不足一页时一次性移到最后/最前并钳制。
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
     - Go to File 输入 `file` 得到 30 个结果，`Ctrl+F` 一次跨多行翻到页底（选中 `file14.rs`/`file15.rs`，非相邻行），`Ctrl+B` 回到 `file01.rs` 与原来的选中行；
     - Command Palette 中 `Ctrl+J` 下移一行、`Ctrl+K` 回到原行，`Ctrl+F` 向下翻页、`Ctrl+B` 回到原行；
     - surfaces 命令面板 footer 包含 `Ctrl+J/Ctrl+K navigate` 与 `Ctrl+F/Ctrl+B page`；boxed 标题包含 `↑/↓ or Ctrl+J/K to navigate`；
   - `python3 docs/quick_open_nav_highlight_pty_test.py`：truecolor 与 16 色两轮通过；
   - `python3 docs/quick_open_prefix_pty_test.py`：boxed 与 surfaces 两轮通过（含更新后的 boxed Command Palette 标题）。
2. **定向单元测试（清除 SSH 环境变量后运行）**：
   - `widgets::quick_input`：**18 passed, 0 failed**（新增 `footer_advertises_navigation_and_page_keys_for_the_command_palette`）；
   - `widgets::command_palette`：**8 passed, 0 failed**（新增 `page_movement_uses_the_visible_rows_and_clamps`，并断言 footer 标注）；
   - `widgets::file_finder`：**20 passed, 0 failed, 1 ignored**；
   - `widgets::list_picker`：**7 passed, 0 failed**；
   - `widgets::shortcuts`：**15 passed, 0 failed**；
   - `i18n::`：**7 passed, 0 failed**；
   - `app::tests::palette`：**41 passed, 0 failed**（新增 `quick_open_ctrl_f_and_ctrl_b_page_through_results`、`command_palette_ctrl_j_k_and_page_keys_move_the_selection`，并补充 `:` 模式修饰键 Backspace 后仍可回退的断言）；
   - `app::tests::keybindings`：**47 passed, 0 failed**；
   - `app::tests::key_ledger`：**21 passed, 0 failed**；
   - `app::tests::settings::chrome_titles_palette_and_prompts_come_from_the_catalog`：**1 passed, 0 failed**；
   - `app::tests::golden`：**28 passed, 0 failed**（刷新 `command-palette.txt` footer 后；`quick-open.txt` 未改）。
3. **脚本检查**：
   - `python3 scripts/release.py check 340971a88 HEAD`：通过；
   - `python3 scripts/check_doc_ownership.py 340971a88 HEAD`：通过。
4. **验证顺序**：
   - 本次严格按 `AGENTS.md`：先 `cargo build --bin croft` 构建最新二进制，再运行真实 PTY 脚本通过，之后才运行定向测试、key-ledger 与 golden；首轮 golden 仅 `command-palette` 场景因 footer 文案变化失败，仅 bless `app::tests::golden::command_palette_with_a_typed_query` 后复跑整个 golden 通过。
