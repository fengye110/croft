# Quick Open 与 Command Palette 导航与翻页

状态：**已实现**

本文记录 Go to File（`Ctrl+P`，占位符 `Search files by name`）与 Command Palette（`Ctrl+Shift+P`，或在 Go to File 输入 `>`）的行/页导航调整：`Ctrl+F` 向下翻一页、`Ctrl+B` 向上翻一页并选中新页的第一行，以及 Command Palette 的 `Ctrl+J`/`Ctrl+K` 行导航和界面用法标注。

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
