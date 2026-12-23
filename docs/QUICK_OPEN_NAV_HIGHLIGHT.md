# Quick Open 导航与整行高亮

状态：**已实现**

本文记录 Ctrl+P 文件查找（Go to File / Quick Open）的调整：追加 `Ctrl+J`/`Ctrl+K` 结果导航，在 16 色终端下让当前选中结果整行高亮（而不是只剩左侧强调竖条），以及在 footer 末尾追加模式切换说明（`@`/`>`/`#`/`:`）。模式前缀退格回 Go to File 的行为见 `docs/QUICK_OPEN_PREFIX.md`。

相关代码与文档：

- 按键处理：`src/app/search.rs`（`handle_file_finder_key`）
- Quick Open 渲染：`src/widgets/file_finder.rs`（`render_file_finder`、`render_finder_card`）
- 共用快速输入卡片：`src/widgets/quick_input.rs`（`paint_row`、`paint_row_at_depth`、`Input::mode_hints`）
- 选中行色带：`src/widgets/surface.rs`（`paint_selected_row`、`paint_selected_row_at_depth`、`selected_row_fill_at_depth`）
- 色深与可读前景：`src/color_depth.rs`（`ColorDepth::fit`、`fit_buffer`、`readable_fg_against`）
- 键位文档：`docs/KEYBINDINGS.md`、`src/widgets/shortcuts.rs`
- 模式前缀与退格回退：`docs/QUICK_OPEN_PREFIX.md`
- Command Palette 行/页导航与 footer 标注：`docs/QUICK_INPUT_NAVIGATION.md`
- 真实 PTY 验证：`docs/quick_open_nav_highlight_pty_test.py`、`docs/quick_open_prefix_pty_test.py`

## 1. 需求

1. `Ctrl+P` 打开文件查找后，`Ctrl+J` 选中下一项，`Ctrl+K` 选中上一项；到达首尾时保持不越界，且不触发全局快捷键（`Ctrl+J` 切换终端面板、`Ctrl+K` 进入 chord leader）。Go to File 的导航提示（surfaces 卡片 footer 与 boxed 标题）同步显示 `Ctrl+J` / `Ctrl+K`。
2. 当前选中的结果整行高亮（从卡片左边缘到右边缘），而不是只有左侧 `▎` 竖条或仅文字范围带背景。
3. 16 色终端（`TERM=xterm` 且无 `COLORTERM`，例如用户截图环境）下整行高亮必须可见，并且行内文件名、目录、图标等前景保持可读。
4. Go to File 的 surfaces 卡片 footer 末尾在宽度允许时追加模式切换说明：`@ symbol`（Go to Symbol）、`> command`（Command Palette）、`# workspace`（Workspace Symbols）、`: line`（Go to Line）；宽度不足时按优先级降级，不挤掉 `↵ open` 与 `esc close`。

## 2. 根因

- 文件查找的结果列表在 surfaces 主题下由 `quick_input::paint_row` 绘制。选中行原先调用 `surface::paint_selected_row(..., t.raised, true)`，色带颜色来自 `selected_row_fill` = `lerp_rgb(base, accent, 0.24)`（按下时）。
- 在 `ColorDepth::Ansi16` 下，这个 24% 强调色混合色与卡片底色 `t.raised()` 都被量化到同一个 ANSI 槽（深色主题均为 ANSI Black），整行背景因此与卡片体融为一体，只剩 `▎` 的强调色（拟合为 ANSI Cyan）可见，正是用户截图中的效果。
- boxed 主题的旧实现也只给选中行的文字 span 设置了背景，行尾空白区域不会铺满整行。

## 3. 实现要点

### 3.1 `Ctrl+J` / `Ctrl+K` 与 footer 模式提示

- `App::handle_file_finder_key` 增加两个匹配分支：
  - `(KeyCode::Char('j'), KeyModifiers::CONTROL)` → `finder.select_next()`
  - `(KeyCode::Char('k'), KeyModifiers::CONTROL)` → `finder.select_prev()`
- 文件查找打开时按键在 `handle_key` 最前层就被交给 `handle_file_finder_key`，所以 `Ctrl+J` 不会落入全局终端面板切换，`Ctrl+K` 也不会布防 `Cmd+K` chord leader。
- 选择索引的钳制逻辑沿用 `FileFinder::select_next`/`select_prev`。
- 导航提示与模式提示：`quick_input::Input` 新增 `ctrl_jk_nav` 与 `mode_hints`，只有 Go to File 同时传 `true`（Command Palette 也启用 `ctrl_jk_nav` 与 `page_nav`，见 `docs/QUICK_INPUT_NAVIGATION.md`）。
  - 84 列宽的卡片（120 列终端）的 footer 显示 `↑↓ Ctrl+J/Ctrl+K navigate  ↵ open  esc close  @ symbol > cmd # workspace : line`（`Ctrl+J`/`Ctrl+K`/`@`/`>`/`#`/`:` 使用按键前景色，说明文字 muted）。
  - 更宽（100 列卡片）显示完整标签 `@ symbol  > command  # workspace  : line`；更窄时按 `Ctrl+J/Ctrl+K` → `↑↓/Ctrl+J/K`、模式标签 → 裸模式按键 `@ # > :` 的顺序降级，最后在放不下时才舍弃模式说明，始终不挤掉 `↵ open` 与 `esc close`。
  - 这些模式提示只出现在 Go to File；命令面板在本次改动时传 `mode_hints: false` 保持原有 3 空格间距与文案（后续 Command Palette 导航/翻页改动为其增加 `Ctrl+J/Ctrl+K` 与 `Ctrl+F/Ctrl+B` 提示，见 `docs/QUICK_INPUT_NAVIGATION.md`）；列表选择器随后也启用 `ctrl_jk_nav: true, page_nav: true`（`mode_hints: false`），其 footer 改为滚动/翻页提示（见 `docs/QUICK_INPUT_NAVIGATION.md` 第 5 节）。boxed 主题的 Go to File 标题同步改为 `↑/↓ or Ctrl+J/K to navigate`。

### 3.2 色深感知的整行色带

- `src/widgets/surface.rs` 新增：
  - `ansi16_band(base, light)`：16 色高亮带的唯一规则来源——深色主题使用 `Color::Blue`，浅色主题根据拟合后的底色选择与其区分的浅色 ANSI 槽（`Grey`/`White`）。`ansi16_surface_band(t, base)` 在它之上按 `Tones::lift` 判定浅/深色，供 surfaces 主题调用。
  - `selected_row_fill_at_depth(t, base, focused, depth)`：TrueColor/Ansi256 仍返回原来的 `selected_row_fill` 混合色；Ansi16 下调用 `ansi16_surface_band(t, rgb_color(base))`，保证选中行色带不会和卡片底色拟合到同一槽。
  - `paint_selected_row_at_depth(...) -> Color`：按上述色带铺满整行并保留左侧 `ROW_BAR`，返回实际使用的背景色，供调用方重算行内前景。
  - 原 `paint_selected_row` 委托到 Ansi16 感知函数并传 `TrueColor`，既有调用方行为不变。
  - `src/widgets/file_tree/drawing.rs` 的 `ansi16_row_bg` 改为委托 `surface::ansi16_surface_band(t, t.chrome())`，与 Quick Open 共用同一 16 色色带来源。
- `src/widgets/quick_input.rs` 新增 `paint_row_at_depth(...)`：
  - 选中行先调用 `surface::paint_selected_row_at_depth` 铺满卡片整行（左右边缘与行尾空白都有背景）。
  - Ansi16 下把该行 glyph、label、trail 以及超长截断的 `…` 统一经 `ColorDepth::readable_fg_against(..., MIN_TEXT_CONTRAST)` 重新选前景色，保证在 ANSI Blue/浅色带上仍满足 4.5:1 可读性；未选中的行保持卡片体。
  - 原 `paint_row` 委托到该函数并传 `ColorDepth::TrueColor`，保持命令面板、列表选择器等既有调用方不变。
- `src/widgets/file_finder.rs`：
  - `render_file_finder` 增加 `color_depth: ColorDepth` 参数，由 `App::render_file_finder` 传入 `self.color_depth`。
  - surfaces 分支的 `render_finder_card` 改为调用 `qi::paint_row_at_depth(..., color_depth)`。
  - boxed 分支在 Ansi16 下复用 `surface::ansi16_band(theme.ui(picker_colours::BODY), theme.is_light())` 选择与弹窗底色区分的 ANSI 带，前景经 `readable_fg_against` 选色；同时先对选中行整行 `buf.set_style` 铺底色，再绘制文字 span，保证行尾也是整行高亮。
  - 回归测试 `boxed_finder_selected_row_bands_the_full_width_at_every_depth` 覆盖深色/浅色 boxed 主题在真彩色与 16 色下选中行从列表左内边到右内边整行铺底（含路径之后的空白格）。
- surfaces 主题在 256 色和真彩色下保持原有颜色与文字样式；boxed 主题的选中行在真彩色下颜色与文字样式不变，但也改为整行铺底（原实现只给文字 span 铺背景）。现有 golden 没有覆盖 boxed Quick Open 选中行的场景，因此无需刷新。

## 4. 边界条件与风险

- 仅 `Go to File`（`Ctrl+P`）接入 `color_depth`；Command Palette、列表选择器等其他 `quick_input` 调用方继续走 `paint_row`（TrueColor 默认行为），避免扩大本次界面影响。后续如需统一 16 色适配，可直接改用 `paint_row_at_depth`。
- 16 色深色 surfaces 主题选中行使用 ANSI Blue、浅色 surfaces 主题使用与卡片不同的 `White`/`Gray` 槽；行内图标与文字颜色经 `readable_fg_against` 选色，避免深灰目录/图标在蓝底上不可读。
- `Ctrl+J`/`Ctrl+K` 在文件查找中是普通（无 Shift/Alt/Super 修饰）的 `Ctrl` 组合；`Ctrl+Shift+J` 等不会触发导航。`Ctrl+J` 是否到达 `Char('j') + CONTROL` 在 raw 模式下由 crossterm 解析 LF（0x0A）得出。
- 不新增命令注册表项或全局快捷键广告；本次改动时 key-ledger 不变、`src/app/tests/golden/quick-open.txt` 刷新 footer 行、`command-palette.txt` 不变（后续 Command Palette 导航/翻页改动刷新了 `command-palette.txt` 与 `key-ledger.txt`，见 `docs/QUICK_INPUT_NAVIGATION.md`）。F1 的 Quick Open 描述与 `docs/KEYBINDINGS.md` 同步说明导航键。

## 5. 回归验证

1. **真实 PTY（最新构建二进制）**：
   - `cargo build --bin croft`
   - `python3 docs/quick_open_nav_highlight_pty_test.py`
   - 结果：通过，覆盖 truecolor 与 `TERM=xterm`（无 `COLORTERM`，16 色）两轮：
     - 打开 `Ctrl+P` 后输入 `a`，读取选中行；选中行左侧为 `▎` 且从卡片左边缘到右边缘每一格的背景一致；
     - truecolor 下选中行整行背景为 `#rrggbb` 且不同于未选中行；16 色下整行背景为 `ansi4`（ANSI Blue），未选中行为 `ansi0`；
     - `Ctrl+J` 下移一行、`Ctrl+K` 上移一行，整行色带和文字一起移动，旧行恢复卡片底色；首尾钳制且不关闭查找、不切换终端面板；
     - footer 包含 `Ctrl+J/Ctrl+K navigate` 与 `@ symbol`、`> cmd`、`# workspace`、`: line`；
     - 16 色下选中行 `▎` 前景（强调色拟合）不同于色带，保持可见；选中行中的文件名、目录 `src` 与图标逐格计算 WCAG 对比度，均 ≥ 4.5:1。
   - 统一 16 色色带规则后另行运行 `python3 docs/explorer_keyboard_pty_test.py`（覆盖 Explorer 16 色活动/聚焦/失焦选中行），同样通过。
   - footer 模式提示与 `@`/`#`/`:` 退格回退追加后：`python3 docs/quick_open_prefix_pty_test.py`（boxed + surfaces 两轮）通过，覆盖 `@` 文本删除再删前缀、`#` 空退格、`:` 数字删除再删 `:` 均回到 Go to File；`python3 docs/quick_open_nav_highlight_pty_test.py` 复跑通过。
2. **定向单元测试**（清除 SSH 环境变量后运行）：
   - `cargo test --bin croft widgets::file_tree`：**45 passed, 0 failed**（统一 `ansi16_row_bg` 委托后复跑）。
   - `cargo test --bin croft widgets::file_finder`：**20 passed, 0 failed, 1 ignored**（含深色/浅色 surfaces 16 色整行色带与前景对比度测试，以及深/浅色 boxed 主题真彩色/16 色整行铺底测试；2026-12-23 复跑）。
   - `cargo test --bin croft widgets::quick_input`：**18 passed, 0 failed**（含 footer 模式提示的宽/中/窄三档测试与后续新增的 Command Palette 翻页 footer 测试）。
   - `cargo test --bin croft widgets::surface`：**11 passed, 0 failed**（新增 `selected_row_at_16_colours_uses_a_visible_ansi_band`）。
   - `cargo test --bin croft widgets::command_palette`：**8 passed, 0 failed**。
   - `cargo test --bin croft widgets::list_picker`：**7 passed, 0 failed**。
   - `cargo test --bin croft app::tests::palette`：**41 passed, 0 failed**（含 `quick_open_ctrl_j_and_ctrl_k_move_the_selection`、`quick_open_symbol_prefixes_backspace_return_to_go_to_file` 与后续新增的翻页/Command Palette 导航测试）。
   - `cargo test --bin croft app::tests::keybindings`：**47 passed, 0 failed**。
   - `cargo test --bin croft app::tests::key_ledger`：**21 passed, 0 failed**。
3. **golden**：
   - `cargo test --bin croft app::tests::golden`：**28 passed, 0 failed**；已用 `CROFT_BLESS=1 cargo test --bin croft app::tests::golden::quick_open_with_a_typed_query` 仅刷新 `src/app/tests/golden/quick-open.txt` 第 10 行 footer 及其样式区间（当时 `command-palette.txt` 未变；后续 Command Palette 导航/翻页改动刷新了 `command-palette.txt` 与 `key-ledger.txt`，见 `docs/QUICK_INPUT_NAVIGATION.md`）。
4. **格式**：
   - 已用 `rustfmt --edition 2024` 格式化此前改动的 `src/widgets/file_finder.rs`、`src/widgets/surface.rs`、`src/widgets/file_tree/drawing.rs`，以及本次改动的 `src/widgets/quick_input.rs`、`src/widgets/symbol_picker.rs`、`src/widgets/workspace_symbols.rs`、`src/app/search.rs`、`src/app/commands.rs`、`src/app/language_servers/go_to_symbol.rs`、`src/app/language_servers/workspace_symbols.rs`、`src/app/tests/palette.rs`；`rustfmt --check` 对本次改动文件无差异（仓库其他文件存在既有格式差异，未改动）。
5. **真实 PTY 说明**：
   - 脚本使用 `docs/vim_pty_test.py` 的 `RealCroftPty`，`TERM=xterm` 分支通过 `env_overrides={"TERM": "xterm", "COLORTERM": None}` 触发 `ColorDepth::Ansi16`，按键直接发送原始字节 `Ctrl+P`（0x10）、`Ctrl+J`（0x0A）、`Ctrl+K`（0x0B）。
6. **验证顺序说明（如实记录）**：
   - 本次首次实现时，先运行了一轮定向单元测试（`widgets::file_finder`、`widgets::surface`、`app::tests::palette::quick_open`），之后才首次构建并运行 `docs/quick_open_nav_highlight_pty_test.py`；这不符合 `AGENTS.md` 要求的“真实 PTY 验证通过前不运行相关定向测试”。
   - 此后在补充 boxed 主题回归测试并完成最终提交前，已改为先重新 `cargo build --bin croft` 并运行真实 PTY 测试通过，再执行定向测试与 golden 检查。
   - 随后抽取统一 `surface::ansi16_band`/`ansi16_surface_band` 规则时，同样先重新构建最新二进制并运行 `docs/quick_open_nav_highlight_pty_test.py` 与 `docs/explorer_keyboard_pty_test.py` 通过，再执行上面的 `widgets::file_tree`、`widgets::file_finder`、`widgets::surface`、`widgets::quick_input` 定向测试与 `app::tests::golden` 检查。
   - footer Ctrl+J/K 与模式提示、`@`/`#`/`:` 回退改动时：先 `cargo build --bin croft`，再运行真实 PTY `docs/quick_open_nav_highlight_pty_test.py` 与 `docs/quick_open_prefix_pty_test.py` 通过，之后才运行 `widgets::quick_input`、`widgets::file_finder`、`widgets::command_palette`、`widgets::list_picker`、`app::tests::palette`、`app::tests::golden` 等定向测试。后续改动继续严格保持“先最新二进制真实 PTY 验证通过，再运行定向/全量回归测试”的顺序。
