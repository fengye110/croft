# Go to File 输入提示符与命令面板 `>` 模式回退

状态：**已实现**（用户确认后的最终行为见第 7 节；2026-12-23 扩展到 `@`/`#`/`:`，见第 8 节；同日所有命令面板入口的 `>` 退格回退见第 9 节，第 7 节第 2 条的直接入口限制已被更新）

本文记录 Go to File（`Ctrl+P` / `Cmd+P`）输入框前缀提示符的调整，以及从 Go to File 输入 `>` 进入命令面板后，用退格删除 `>` 并退回 Go to File 的实现方案、边界、风险与回归验证方式。

相关代码与文档：

- 输入处理与模式切换：`src/app/search.rs`（`handle_file_finder_key`、`follow_quick_open_prefix`、`open_file_finder`）
- 命令面板按键处理：`src/app/commands.rs`（`open_command_palette`、`handle_command_palette_key`）
- 粘贴路径：`src/app/editor_input.rs`（`paste_into_popup` 中的 `file_finder` 分支）
- boxed 主题绘制：`src/widgets/file_finder.rs::render_file_finder`、`src/widgets/command_palette.rs::render_command_palette`
- surfaces（Croft Loch）主题绘制：`src/widgets/file_finder.rs::render_finder_card`、`src/widgets/command_palette.rs::render_palette_card`、`src/widgets/quick_input.rs`
- 键位文档：`docs/KEYBINDINGS.md`、`docs/LAYOUT.md`

## 1. 需求

1. `Ctrl+P` 打开 Go to File 时，输入框左侧**不显示 `>` 提示符**（用户截图红框处；图中是 boxed 主题的 `> ` 前缀）。结果列表选中行的 `> ` 指示符不受影响。
2. 在 Go to File 输入 `>` 时**切换到命令面板**（保持现有行为，包括 `>` 之后的文本带入命令面板查询）。
3. 命令面板中的 `>` 是可删除的模式前缀：按退格键（Backspace）删除 `>` 后**切回 Go to File 面板**。
4. 该行为适用于所有打开命令面板的入口：`Ctrl+Shift+P`、设置齿轮菜单、编辑器右键菜单等（后续扩展见第 9 节；Esc 仍直接关闭）。

## 2. 改造前状态（调研结论）

- **boxed 主题**：
  - Go to File 在 `render_file_finder`（`src/widgets/file_finder.rs` 约 1495-1507 行）把 `"> "` 以 `PROMPT` 色作为固定 span 画在查询文本前，**无论是否处于文件搜索模式都显示 `>`**。这正是截图红框中的字符。
  - 命令面板在 `render_command_palette`（`src/widgets/command_palette.rs` 约 382-394 行）同样固定画 `"> "`。
- **surfaces 主题（Croft Loch / Present）**：
  - Go to File 通过 `quick_input` 卡片绘制 `glyph: "›"`（`src/widgets/file_finder.rs` 约 1651 行）；命令面板绘制 `glyph: ">"`（`src/widgets/command_palette.rs` 约 513 行）。
- **模式切换**：`App::follow_quick_open_prefix`（`src/app/search.rs` 约 967-997 行）在每次 Go to File 键入/粘贴后检查 `query` 首字符：
  - `>` 时 `close_file_finder()` → `open_command_palette()` → `palette.set_query(rest)`；`>` 本身被消费，不进入 CommandPalette 的 `query`；粘贴 `>toggle` 时 `toggle` 成为命令面板查询。
  - `#`、`@`、`:` 也走同一入口（本次不改动）。
- **命令面板退格**：`App::handle_command_palette_key`（`src/app/commands.rs` 约 578-608 行）的 `Backspace` 只调用 `palette.pop_char()`；当 `query` 为空或光标在 0 时无任何变化，不会回到 Go to File。
- 命令面板的 `>` 前缀是绘制层的固定字形，不属于 `query` 字段；不能把 `>` 塞进 `query` 来实现退格，否则会改变直接打开命令面板、过滤匹配与既有测试。

## 3. 行为定义

### 3.1 Go to File 输入框不显示 `>` / `›`

- **boxed 主题**：Go to File 输入行前两格保留空白占位（原 `"> "` 改为 `"  "`），不显示 `>`；查询文字与光标列位置保持不变（继续与结果行两格缩进对齐）。
- **surfaces 主题**：Go to File 卡片的输入 glyph 置空（仍保留 `GLYPH_COL` / `TEXT_COL` 两列占位），不显示 `›`；结果图标、查询起点、`caret` 位置保持不变。
- 其它快速输入不变：命令面板保留 `>`，Go to Symbol 保留 `@ `，列表选择器保留 `›`。
- 结果列表选中行前缀 `> `（boxed）/选中条（Loch）保持不变。

### 3.2 命令面板退格删除 `>` 回到 Go to File

- Go to File 中输入/粘贴 `>` 仍立即切到命令面板；命令面板仍绘制 `>` 前缀，`>` 之后的内容作为命令面板查询。
- 命令面板的 `>` 前缀在**所有**入口下都可删除：`CommandPalette` 不再保留入口标志（原 `return_to_file_finder` 字段已移除，见第 9 节）；无论从 Go to File 的 `>`、`Ctrl+Shift+P`、设置齿轮菜单、编辑器右键菜单、欢迎页还是其它调用 `open_command_palette()` 的路径打开，`Backspace` 行为一致。
- 当光标位于查询文本开头（`palette.cursor == 0`）且按的是**无修饰键**的 `Backspace` 时：
  - 视为删除模式前缀 `>`：关闭命令面板并调用 `open_file_finder()` 回到 Go to File；
  - 当前命令面板 `query`（`>` 之后的文本）原样带入 Go to File 作为文件查询（空则保持空查询）；
  - 带入后立即走一次 `follow_quick_open_prefix()`，让带回文本遵守与 Go to File 键入相同的模式路由：若 `query` 以 `#`/`>`/`@`/`:` 开头，会按正常 Quick Open 规则继续切换（例如带回 `>foo` 会重新进入命令面板且查询为 `foo`），不会在 Go to File 里留下无法路由的模式前缀；
  - 状态栏由 `open_file_finder()` 恢复为 `Go to File: N files indexed — Esc to close`。
- 光标不在开头（`cursor > 0`）：`Backspace` 仍按原逻辑删除 `query` 中光标前一个字符；删到 `cursor == 0` 后再按一次 `Backspace` 才触发回退。
- 带修饰键的 `Backspace`（`Ctrl`/`Cmd`/`Alt`+Backspace 等）不删除模式前缀，继续走原有 `palette.pop_char()` 文本删除行为（光标在 0 时无操作）。
- 所有入口（包括 `Ctrl+Shift+P`、设置菜单、编辑器右键菜单）统一按上述规则回退；`Esc` 仍直接关闭当前命令面板，不回退到 Go to File。
- `Delete` 键语义不变（仅删光标后方文本）。

## 4. 实现要点

1. `src/widgets/file_finder.rs`
   - `render_file_finder`（boxed）：将输入行首个 `Span::styled("> ", ...)` 替换为两格空白 `Span::raw("  ")`（不再使用 `PROMPT` 色）。
   - `render_finder_card`（surfaces）：`Input { glyph: "\u{203a}", ... }` 改为 `glyph: ""`。
2. `src/widgets/quick_input.rs`：更新 `Input.glyph` 字段注释，说明 glyph 由调用方提供、可为空（Go to File 为空）。
3. `src/widgets/command_palette.rs`
   - 最终实现（第 9 节）不需要入口标志字段：`>` 在所有入口都由同一个 `CommandPalette` 绘制。
   - 其余过滤、渲染、光标逻辑不变。
4. `src/app/search.rs::follow_quick_open_prefix`
   - `'>'` 分支在 `open_command_palette()` 后只调用 `palette.set_query(rest)`。
5. `src/app/commands.rs::handle_command_palette_key`
   - `Backspace` 分支：当 `key.modifiers.is_empty() && palette.cursor == 0` 时记录回退标记；否则调用 `palette.pop_char()`（保持带修饰键 Backspace 的既有文本删除行为）。
   - 为避免在 match 内同时持有 `palette` 可变借用又调用 `&mut self` 方法，用局部 `bool` 标记，在 match 结束后执行回退：
     - 取出当前 `query`（`self.command_palette.as_ref().map(|p| p.query.clone())`）；
     - `self.close_command_palette()`；
     - `self.open_file_finder()`；
     - `query` 非空时 `self.file_finder.as_mut()` 调用 `set_query(&query)`（光标落在末尾）；
     - 随后调用 `self.follow_quick_open_prefix()`，使带回的文本与在 Go to File 键入走同一套前缀路由，避免残留 `>`/`#`/`@`/`:` 开头的不一致状态。
6. 同步文档：`docs/KEYBINDINGS.md`（`Ctrl+p`/`Cmd+p` 及其 `>` 模式行）、`docs/LAYOUT.md`（Command Palette 段）补充 Go to File 无提示符及退格回退说明。
7. 回归测试与记录：新增 `app::tests::palette::command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file`、`widgets::file_finder::tests::boxed_finder_has_no_prompt_glyph`，更新 Loch 渲染断言与 `src/app/tests/golden/quick-open.txt`，新增真实 PTY 脚本 `docs/quick_open_prefix_pty_test.py`；SSH 环境导致的既有 scrim 测试失败记录在 `docs/bug.md`。

## 5. 边界条件与风险

- **仅首字符触发模式切换**：后续 `@`/`>`（如文件名 `b@>`）留在 Go to File，既有 `#1010`/`#1306` 行为与测试必须保持。
- **粘贴 `>toggle`**：`toggle` 带入命令面板；连续退格删完 `toggle` 后仍在命令面板，再按一次退格才回 Go to File（空查询）。若光标移到开头直接退格，则 `toggle` 作为文件查询带回 Go to File（与"删除前缀、保留文本"的语义一致）。
- **带回的查询自身以模式前缀开头**（如命令面板中查询 `>foo` 后在开头按退格）：回退到 Go to File 后立即再走 `follow_quick_open_prefix()`，于是按普通 Quick Open 规则重新进入命令面板且查询为 `foo`（`#foo` → workspace symbols 的 `foo`、`@foo` → Go to Symbol 的 `foo`、`:12` → 跳行）；不会停留在 Go to File 显示 `>foo` 的中间状态，也不会在下一次按键时意外切换。
- **修饰键 Backspace**：只有无修饰键 Backspace 才删除模式前缀；`Ctrl+Backspace` 等继续按原有 `pop_char()` 行为处理。
- **影响范围**：最初仅 Go to File 与命令面板；后续需求已将 `@`（Go to Symbol）、`#`（workspace symbols）、`:`（跳行）也纳入退格回退（见第 8 节），列表选择器仍不变。
- **直接打开命令面板**：`Ctrl+Shift+P`、设置菜单、编辑器右键菜单等直接入口同样把 `>` 当作可删除模式前缀（第 9 节），空查询/开头按 `Backspace` 回 Go to File；`Esc` 仍直接关闭。
- **重建 Finder**：回退通过 `open_file_finder()` 新建 `FileFinder`（空查询时列表在顶部、选中第一项），与重新按 `Ctrl+P` 打开的语义一致。
- **主题与 golden**：
  - boxed 主题（`black`、`dark-blue`、`light` 等）与 surfaces 主题（`loch`、`present`）的 Go to File 输入行都变化。
  - Loch 的 golden `src/app/tests/golden/quick-open.txt` 第 05 行 `› re` 会变为两空格 + `re`（光标列不变）；`widgets::file_finder` 的 Loch 渲染断言需同步更新。
- 不新增命令面板命令或键位；无 i18n 文案变化；不改 `query` 内容语义。

## 6. 回归验证（计划与结果）

1. **现有测试保持通过**：
   - `app::tests::palette::quick_open_prefixes_route_to_pickers_and_go_to_line`（`>` 切入命令面板且 query 为空）。
   - `app::tests::files::quick_open_opens_pinned_by_default_and_honors_quick_open_preview_setting`（后续 `@`/`>` 不切模式）。
2. **新增 app 测试**（`src/app/tests/palette.rs::command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file`）：
   - `Ctrl+P` → 输入 `>`：断言 `file_finder.is_none()`、`command_palette.is_some()`、`palette.query == ""`（初版还断言 `palette.return_to_file_finder == true`；第 9 节已移除该入口字段，所有入口统一支持回退）。
   - 按 `Backspace`：断言 `command_palette.is_none()`、`file_finder.is_some()`、`finder.query == ""`。
   - 再 `Ctrl+P` → 输入 `>` → 在命令面板输入 `abc` → 删空 → 再按 `Backspace`：回到 Go to File 空查询。
   - 非空查询（`alpha`）→ `Home` → `Backspace`：回到 Go to File，`finder.query == "alpha"`、`cursor` 在末尾、`results` 仅含按 `alpha` 过滤的结果。
   - 带修饰键的 `Ctrl+Backspace` 在查询开头不回退，仍在命令面板且查询不变。
   - 命令面板查询 `>foo` → `Home` → `Backspace`：回退后按前缀路由重新进入命令面板，`palette.query == "foo"`、`file_finder.is_none()`。
   - `handle_paste(">toggle")` → `palette.query == "toggle"`；退格 6 次后 `palette.query == ""` 且仍在命令面板；第 7 次退格回到 Go to File 且 `finder.query == ""`。
   - `Ctrl+Shift+P` 直接打开命令面板 → 空查询按 `Backspace`：返回 Go to File（第 9 节改为所有入口统一支持回退；原实现为保持不动）。
3. **widget 渲染测试**：
   - 在 `src/widgets/file_finder.rs` 测试中补充 boxed 主题（`Theme::BLACK`）渲染：空查询与带查询时输入行都不含 `>`，查询文本可见；结果选中行仍以 `> ` 开头。
   - 更新 `croft_loch_finder_rows_read_like_the_explorer`：输入行断言不再包含 `›`，并确认 `main` 仍从原列开始、`last_caret` 不变。
4. **golden 更新**：
   - 用 `CROFT_BLESS=1 cargo test --bin croft -- app::tests::golden::quick_open_with_a_typed_query` 重新 blessing `src/app/tests/golden/quick-open.txt`，检查 diff 仅输入行 `›` 变空白；再不带 `CROFT_BLESS` 复跑通过。
   - 确认没有顺带改写其它 golden 行（参考 `docs/bug.md` 中 key-ledger 的既有 diff 陷阱）。
5. **相关测试集合**：
   - `cargo test --bin croft app::tests::palette`
   - `cargo test --bin croft widgets::file_finder`
   - `cargo test --bin croft widgets::command_palette`
   - `cargo test --bin croft widgets::quick_input`
   - `cargo test --bin croft app::tests::golden`
   - 全量：`env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test`（`docs/bug.md` 记录的 `lldb-dap` 缺失与 timer flake 需区分）。
6. **真实 PTY 回归**：`docs/quick_open_prefix_pty_test.py`（复用 `docs/vim_pty_test.py::RealCroftPty`）：
   - 分别以 `theme: "black"`（boxed，复现用户截图）与默认 `loch`（surfaces）启动；
   - 发送 `Ctrl+P`，断言 Go to File 输入行不含 `>`（boxed）/`›`（Loch）；
   - 发送 `>`，断言进入 Command Palette 并显示其 `>` 提示符；
   - 发送 `Backspace`，断言回到 Go to File 且提示符仍不显示；
   - 在命令面板输入 `gamma` 后逐字退格，再按一次退格，验证先删文本再删前缀回退；
   - 成功路径退出时断言 croft 退出码为 0；断言失败时仅 `close()` 清理，不覆盖原始失败信息；
   - 运行方式：`cargo build --bin croft` 后 `python3 docs/quick_open_prefix_pty_test.py`。
7. **本次验证记录（2026-12-22，含 review 修复后复跑）**：
   - review 修复：带修饰键的 Backspace 不再删除模式前缀；回退带回的 query 经 `follow_quick_open_prefix` 统一路由，避免 Go to File 残留模式前缀；补充带回过滤/cursor、修饰键 Backspace、带回 `>` 前缀重新路由及 boxed 带查询渲染断言；PTY 脚本成功路径断言退出码为 0、失败时仅 `close()` 清理；`docs/KEYBINDINGS.md` 措辞改为 no prompt glyph。
   - `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --bin croft -- app::tests::palette widgets::file_finder widgets::command_palette widgets::quick_input app::tests::golden app::tests::files::quick_open` → **105 passed, 0 failed, 1 ignored**（含新增修饰键、带回过滤与带回前缀场景；golden 场景通过）。
   - `CROFT_BLESS=1 cargo test --bin croft -- app::tests::golden::quick_open_with_a_typed_query` 更新 `src/app/tests/golden/quick-open.txt`；diff 仅去掉输入行 `›`（及对应 accent 样式区间），光标位置 `caret: row 5 col 24` 不变；不带 `CROFT_BLESS` 复跑通过。
   - 真实 PTY：`python3 docs/quick_open_prefix_pty_test.py` → **通过**（Croft Black boxed 与 Croft Loch surfaces 两轮：Go to File 无提示符、`>` 切入 Command Palette、Backspace 删前缀回 Go to File、先删文本再删前缀均符合预期；成功退出断言 rc == 0）。
   - 全量 `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --bin croft` 在首次实现后运行（review 修复后未复跑全量）：**4938 passed, 16 failed, 48 ignored**；16 项均为与本次改动无关的既有/环境问题：`lldb-dap` 缺失 2 项、key_ledger 既有 `shift+backtab` 基线 9 项（`docs/bug.md` 已记录）、`tick::the_background_pass_keeps_its_order`（既有 `expire_vim_remap` 差异）、`command_registry::tests::commands_without_a_chord_never_grow_in_number`（既有 286 > 275 上限）、`app::tests::menus::editor_context_menu_clipboard_and_palette_actions`（未触及菜单/剪贴板代码）及 timer/load flake 2 项（`dap::transport`、`widgets::diff`）。未出现与 Go to File / Command Palette 相关的失败。
   - 环境陷阱：在带有 `SSH_CONNECTION` 的 shell 中运行 `app::tests::palette::quick_open_theme_and_scrim_rendering` 会因状态栏 `Persistence off` pill 的既有 scrim 断言而失败，需清除 SSH 环境变量运行；详见 `docs/bug.md`。

## 7. 用户确认结果（已按此实现）

1. **两个主题都去掉 Go to File 提示符**：boxed 主题去 `>`（留两格空白），surfaces 主题（Croft Loch / Present）去 `›`（`glyph` 置空，保留占位）。
2. **退格回退仅限从 Go to File 输入 `>` 进入的命令面板**（`return_to_file_finder == true`）；`Ctrl+Shift+P`、菜单、欢迎页、tour 直接打开的命令面板保持原有行为（空查询/开头按退格无操作）。（后续已按同一规则扩展到 `@`/`#`/`:`，见第 8 节；第 7 节第 2 条描述初版限制，已被第 9 节取代。）
3. **光标在命令面板开头（`cursor == 0`）按退格时，剩余查询文本带入 Go to File**（等价于删除前缀 `>`）：例如 `>abc` 切到命令面板后，光标移到开头按退格回到 Go to File 且查询为 `abc`；查询为空时回到空查询 Go to File。该退格仅限无修饰键的 Backspace；带回文本随后走 `follow_quick_open_prefix()` 的统一前缀路由（见第 3.2、5 节）。

## 8. 后续扩展：`@` / `#` / `:` 前缀退格也回到 Go to File（2026-12-23）

### 8.1 需求

1. Go to File 的 surfaces footer 末尾在宽度允许时追加模式切换说明（`@ symbol`、`> command`、`# workspace`、`: line`）；实现见 `docs/QUICK_OPEN_NAV_HIGHLIGHT.md`。
2. 从 Go to File 输入 `@` 跳到 Go to Symbol 后，删除 `@` 前缀应回到 Go to File；其他模式切换（`#` Workspace Symbols、`:` Go to Line，以及原有的 `>` Command Palette）也同样支持。

### 8.2 行为定义

- **共用回退**：抽取 `App::back_to_file_finder(&carried)`（`src/app/search.rs`）：`open_file_finder()` → 若 `carried` 非空则 `finder.set_query(carried)` → `follow_quick_open_prefix()`。命令面板、Go to Symbol、Workspace Symbols 三条回退路径共用这一路由；携带文本若本身以 `@`/`#`/`>`/`:` 开头，会按 Quick Open 前缀规则继续切换。
- **`@`（Go to Symbol）**：`SymbolPicker` 新增 `return_to_file_finder`，仅在 `follow_quick_open_prefix` 的 `@` 分支置 `true`。无修饰 Backspace 且光标在查询开头（`cursor == 0`，空查询或非空查询开头）时视为删除 `@` 前缀，关闭 picker 并把其余查询带回 Go to File（与命令面板 `>` 语义一致）。查询中先删除文字，删到开头后再按一次才回退。
- **`#`（Workspace Symbols）**：`WorkspaceSymbolPicker` 新增 `return_to_file_finder`，仅在 `#` 分支置 `true`。无修饰 Backspace 且 `cursor == 0` 时回退；其余情况先删文字并照常 requery。
- **`:`（Go to Line）**：仍由 Go to Symbol 的 line mode 承载；`SymbolPicker` 新增 `line_prefix` 标记，仅在 `:` 分支置 `true`。无修饰 Backspace 在 `cursor == 1` 且查询以 `:` 开头时（光标紧跟 `:`，或已删光数字只剩 `:`）删除 `:` 并回退；无修饰 Delete 在 `cursor == 0` 且查询以 `:` 开头时同样删除 `:` 并回退。携带删除 `:` 后的剩余文本回 Go to File（例如 `:12` 在 `:` 后按退格 → Go to File 查询 `12`；删到只剩 `:` 再删 → 空查询）。在 Go to Symbol 中用户自己输入的 `:`（`line_prefix == false`）仍只是切换 Go to Line，删掉它留在 Go to Symbol，不回退。
- **直接打开不触发**：`Ctrl+Shift+O` 打开的 Go to Symbol、命令面板打开的 Workspace Symbols 等直接路径 `return_to_file_finder == false`；空查询/开头按退格保持原行为（不关闭、不回退）。
- **修饰键**：`Ctrl`/`Alt`/`Cmd`+Backspace 不触发前缀回退，继续走 `pop_char()` 文本删除；在 `:` 模式中若文本删除删掉了前导 `:`（例如查询仅为 `:` 时按修饰键 Backspace），会清除 `line_prefix` 来源标志，之后在空查询处按普通 Backspace 仍会回到 Go to File，不会卡在 Go to Symbol。`Esc` 仍是关闭当前 picker。
- **两个主题**：行为一致；boxed 的 Go to File 标题保留 `↑/↓ or Ctrl+J/K to navigate, Enter to open`，surfaces 的 footer 模式说明见 `docs/QUICK_OPEN_NAV_HIGHLIGHT.md`。

### 8.3 涉及改动

- `src/widgets/quick_input.rs`：`Input` 新增 `mode_hints`；Go to File footer 末尾追加 `@ symbol > cmd # workspace : line`（更宽卡片显示完整标签，窄卡片按 `↑↓/Ctrl+J/K` → `@ # > :` 降级，始终不挤掉 Enter/Esc），补充对应单测。
- `src/widgets/symbol_picker.rs`：新增 `return_to_file_finder`、`line_prefix` 字段。
- `src/widgets/workspace_symbols.rs`：新增 `return_to_file_finder` 字段。
- `src/app/search.rs`：`follow_quick_open_prefix` 为各 picker 设置返回标记，新增 `back_to_file_finder`；`src/app/commands.rs` 的命令面板回退改用它。
- `src/app/language_servers/go_to_symbol.rs`、`src/app/language_servers/workspace_symbols.rs`：处理退格/删除模式前缀并回退。
- `src/app/tests/palette.rs`：新增 `quick_open_symbol_prefixes_backspace_return_to_go_to_file`，覆盖 `@`/`#`/`:`、先删文本、非空查询在开头退格携带整个 query 回退（`@alpha`、`#main`）、修饰键、`:` 模式下修饰键 Backspace 删掉前导 `:` 后清除 `line_prefix` 且随后普通 Backspace 仍可回退、直接打开不触发、Go to Symbol 内键入 `:` 不回退、`:12` 删除 `:` 携带 `12`、Delete 删除 `:` 等。
- `docs/quick_open_prefix_pty_test.py`：真实 PTY 覆盖 boxed/surfaces 两主题的 `@`/`#`/`:` 回退；`docs/quick_open_nav_highlight_pty_test.py` 断言 footer 模式说明。
- `src/app/tests/golden/quick-open.txt`：仅刷新第 10 行 footer 及其样式区间，`command-palette.txt` 未变。
- `docs/KEYBINDINGS.md`、`src/release_notes/unreleased/quick-open-nav-highlight.md`：同步说明。

### 8.4 验证记录（2026-12-23）

- 先 `cargo build --bin croft` 构建最新二进制，再真实 PTY：
  - `python3 docs/quick_open_prefix_pty_test.py`：通过（boxed Croft Black 与 surfaces Croft Loch 两轮；`>`、`@`、`#`、`:` 的前缀退格回退与先删文本均通过，退出码 0）。
  - `python3 docs/quick_open_nav_highlight_pty_test.py`：通过（truecolor 与 16 色两轮；footer 断言包含 `Ctrl+J/Ctrl+K navigate` 与 `@ symbol`、`> cmd`、`# workspace`、`: line`）。
- 真实 PTY 通过后才运行定向测试（清除 SSH 环境变量）：
  - `cargo test --bin croft widgets::quick_input`：**18 passed, 0 failed**。
  - `cargo test --bin croft widgets::file_finder`：**20 passed, 1 ignored**。
  - `cargo test --bin croft widgets::command_palette`：**8 passed, 0 failed**。
  - `cargo test --bin croft widgets::list_picker`：**7 passed, 0 failed**。
  - `cargo test --bin croft app::tests::palette`：**41 passed, 0 failed**（含 `quick_open_symbol_prefixes_backspace_return_to_go_to_file` 及后续翻页/Command Palette 导航测试；`:` 模式下修饰键 Backspace 删掉前导 `:` 后清除 `line_prefix` 的回归场景也已覆盖）。
  - `cargo test --bin croft app::tests::golden`：**28 passed, 0 failed**（本次前缀改动仅刷新 `quick-open.txt` footer 行及样式；后续翻页改动刷新 `command-palette.txt` 与 `key-ledger.txt`，见 `docs/QUICK_INPUT_NAVIGATION.md`）。
- 验证顺序：本次严格遵守 `AGENTS.md`：先在真实 PTY 验证最新二进制通过，再运行定向测试与 golden；首轮 golden 仅 `quick-open` 场景因 footer 文案变化失败，仅 bless `app::tests::golden::quick_open_with_a_typed_query` 后复跑整个 golden 通过。

## 9. 后续需求：所有命令面板入口都支持退格删除 `>` 回 Go to File（2026-12-23）

### 9.1 需求

通过设置齿轮菜单、编辑器右键菜单、`Ctrl+Shift+P` 或欢迎页等直接打开 Command Palette 时，输入框显示的 `>` 与从 Go to File 输入 `>` 进入时视觉相同，也应一样可删除：在查询文本开头按无修饰键 `Backspace` 删除 `>`，关闭命令面板并回到 Go to File（携带剩余查询并走 `follow_quick_open_prefix` 路由）。

### 9.2 实现

- 移除 `CommandPalette.return_to_file_finder` 入口标志：所有命令面板共享同一套行为，不再区分来自 Go to File 的 `>` 还是直接打开。
- `src/app/commands.rs::handle_command_palette_key` 的 `Backspace` 分支改为 `m.is_empty() && palette.cursor == 0` 时回退；带修饰键 `Backspace` 仍走 `pop_char()`；`Delete` 与 `Esc` 不变。
- `src/app/search.rs::follow_quick_open_prefix` 的 `'>'` 分支只调用 `palette.set_query(rest)`。
- 回退沿用 `App::back_to_file_finder(&carried)`：打开 Go to File → 带入剩余查询 → `follow_quick_open_prefix()` 统一路由（例如在查询 `>foo` 开头退格后会重新进入命令面板且查询为 `foo`，与之前一致）。

### 9.3 测试与文档

- `src/app/tests/palette.rs::command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file`：原先“`Ctrl+Shift+P` 直接打开空 Backspace 保持不动”的断言改为回退到 Go to File；新增设置齿轮菜单（`open_settings_menu` → Down ×2 → Enter → Command Palette）打开后 `Backspace` 回退的断言；原有 `>`、携带查询、修饰键与带回前缀路由的断言保留。
- `docs/quick_open_prefix_pty_test.py`：更新说明并新增：
  - boxed 与 surfaces 主题：关闭 Go to File 后发送 CSI-u `Ctrl+Shift+P`（`\x1b[112;6u`）直接打开命令面板，验证 `>` 提示存在，按 `Backspace` 回到 Go to File；
  - `exercise_menu_palettes`：非 vim 编辑器真实 SGR 右键打开上下文菜单并点击 `Command Palette`，确认命令面板打开且 `Backspace` 回到 Go to File（`Ctrl+Q` 退出）；在 40 行终端点击设置齿轮菜单的 `Command Palette` 行，确认同样行为。
- 文档同步：`docs/KEYBINDINGS.md` 的 Command Palette 行、`docs/LAYOUT.md` 的 Quick Open modes 行、`src/release_notes/unreleased/command-palette-prefix.md`。
- 验证记录（最新构建二进制）：
  - 先 `cargo build --bin croft`，再 `python3 docs/quick_open_prefix_pty_test.py`：通过（boxed Croft Black、surfaces Croft Loch、Right-click Command Palette、Settings menu Command Palette 全部 ok）。
  - 真实 PTY 通过后（清除 SSH 环境变量）：`cargo test --bin croft command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file` → **1 passed**；`cargo test --bin croft app::tests::palette` → **48 passed**；`cargo test --bin croft widgets::command_palette` → **8 passed**；`cargo test --bin croft app::tests::golden` → **28 passed**；`cargo test --bin croft app::tests::menus` → **7 passed**。本需求不改变任何渲染，渲染 golden 无需刷新；但键位 ledger 记录按键效果，因此 `src/app/tests/golden/key-ledger.txt` 的 `palette | backspace | -` 已更新为新效果 `status="Go to File: 3 files indexed — Esc to close" -palette +quick_open("" @0 > ".vscode/launch.json")`（精确手工替换，避免 bless 顺带重排其它基线），并重跑全部 `cargo test --bin croft app::tests::key_ledger` → **21 passed, 0 failed**。
  - `git diff --check`、本次改动 Rust 文件的 `rustfmt --edition 2024 --check`、`python3 scripts/release.py check 340971a88 HEAD` 与 `python3 scripts/check_doc_ownership.py 340971a88 HEAD` 检查通过。
