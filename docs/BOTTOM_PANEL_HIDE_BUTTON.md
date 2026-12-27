# 底部面板新增“向下箭头”隐藏按钮

本文记录在底部面板（PROBLEMS / OUTPUT / TERMINAL / PORTS / CAPTURES）标题栏右侧、现有最大化/还原箭头左侧增加一个向下箭头按钮，点击后隐藏整个底部面板的实现方案、边界、风险与回归测试。相关代码与文档：

- 面板命中区定义：`src/app/mod.rs::PanelHitAreas`
- 面板 tab 行绘制与右侧控件：`src/app/bottom_panel.rs::paint_panel_tabs` / `paint_panel_actions`
- 面板图标与终端 pane 标签：`src/app/terminal_panes.rs`（`PANEL_MAXIMIZE_LABEL`、`PANEL_RESTORE_LABEL` 等）
- 面板按钮点击：`src/app/mouse_input.rs`
- 终端标题按钮布局：`src/app/frame.rs`（`header_slot`）
- 面板显隐状态与命令：`App::cycle_terminal_panel()`（`Ctrl+J` 三态循环）、`App::toggle_terminal()`（命令面板 `View: Toggle Terminal`、布局菜单/图标的显隐切换）、`App::hide_terminal()`（面板隐藏按钮）、`show_terminal`、`terminal_maximized`
- 相关文档：`docs/KEYBINDINGS.md`（第 1208 行附近的面板按钮表格）、`docs/LAYOUT.md`
- 测试：`src/app/tests/terminal_panes.rs`、`src/app/tests/terminal.rs`、`src/app/tests/golden/*.txt`
- 真实 PTY 回归：`docs/bottom_panel_hide_pty_test.py`（复用 `docs/vim_pty_test.py` 的 `RealCroftPty`）

## 1. 需求

截图显示底部面板标题栏（`PROBLEMS 51  OUTPUT  TERMINAL  PORTS  CAPTURES`），最右侧已有绿色高亮的向上箭头 `▴`（最大化/还原面板）。需求是在其左侧（截图红框处）增加一个**向下的箭头**（`▾`），点击后**不显示整个底部面板**。

## 2. 现状（调研结论）

- 面板 tab 行最右侧由 `paint_panel_actions` 从右向左依次放置：
  1. `maximize_button`：`PANEL_MAXIMIZE_LABEL = " \u{eab7} "`（icon fallback 渲染为 `▴`）；面板已最大化时为 `PANEL_RESTORE_LABEL = " \u{eab4} "`（`▾`，向下箭头还原）。点击调用 `toggle_terminal_maximize()`（与 `Ctrl+Shift+J` 等价）。
  2. `focus_button`：仅当 `bottom_panel_tab == Terminal` 且 terminals.len() > 1 时，位于 `maximize_button` 左侧，`⛶` 图标。
- `PanelHitAreas`（`src/app/mod.rs`）记录每个按钮/标签的本帧命中矩形；每帧开始时 `panel_hits.reset()` 清空（`src/app/frame.rs:1298`）。面板隐藏时不会绘制 tab 行，命中矩形保持为空。
- `mouse_input.rs` 在 splitter 拖动判断之前按顺序检查面板控件：`maximize_button` → `focus_button` → 各 tab → 视图内容。
- 隐藏整个底部面板的动作是 `hide_terminal()`：`show_terminal = false`；若处于最大化则清 `terminal_maximized`，若焦点在 Terminal 则回到 Editor。显示面板使用 `show_terminal_pane()`：`show_terminal = true`、`terminal_maximized = false`，并聚焦 Terminal。
- `Ctrl+J`（`is_terminal_toggle_key`）调用 `cycle_terminal_panel()`，在正常分屏 → 终端最大化 → 隐藏（最小化）→ 正常分屏三态间循环；命令面板 `View: Toggle Terminal`、布局菜单 `Toggle Panel` 与右上角布局图标仍调用 `toggle_terminal()`，保持显隐两态。
- `frame.rs` 的 `header_slot` 在面板只有单个终端时，把终端的 `+` / `∨` 按钮放在最后一个 tab 与面板最右控件之间的空隙里，当前右边界是 `maximize_button.x + 1`；在 `maximize_button` 左侧新增按钮后，这个槽位必须相应左移，避免覆盖新按钮。
- `docs/KEYBINDINGS.md` 第 1208 行已有向上 chevron 按钮说明；第 1209 行是 `⛶` 按钮说明。
- golden：`src/app/tests/golden/` 下有 46 个文件在面板 tab 行出现 `▴`（`workbench*.txt`、`confirm-*.txt`、`settings-editor.txt` 等），新增按钮会改变这些行；需按实际输出更新并复核。

## 3. 行为定义

1. **位置与图标**
   - 在面板 tab 行右侧、现有最大化/还原按钮的**左侧**，增加一个与现有按钮同槽宽的向下箭头按钮：`PANEL_HIDE_LABEL = " \u{eab4} "`（3 格，含首尾留白；与 `PANEL_RESTORE_LABEL` 使用同一个 chevron-down 图标，icon fallback 下显示为 `▾`）。
   - 从右向左的顺序为：`maximize_button`（最右）→ `hide_button`（新，紧邻其左）→ `focus_button`（仅多终端且 Terminal tab，位于 hide 左侧）。在 `PROBLEMS` 等非终端 tab 上通常只看到 `▾ ▴`（或 `▾ ▴` 中的 hover 效果）。
   - 在所有底部面板 tab（PROBLEMS / OUTPUT / TERMINAL / PORTS / CAPTURES）上都显示，与最大化按钮一致。
   - 沿用现有按钮 hover 样式（`action_style` / 主题 hover 规则），不新增 tooltip。
2. **点击效果**
   - 点击 `hide_button` 调用 `hide_terminal()`：`show_terminal` 变为 `false`，底部面板整体消失（tab 行和内容区都隐藏，编辑器/其他区域重新占满）。
   - 附带效果：若面板处于最大化，`terminal_maximized` 被清除；若点击时焦点在面板（`Pane::Terminal`），焦点回到编辑器。若点击时焦点在编辑器，焦点不动。
   - 按钮只在面板可见时绘制，因此点击它时 `show_terminal` 必为 `true`；之后通过 `Ctrl+J`（在隐藏态按一次进入正常分屏）或右上角布局面板图标（`▭`）重新显示面板，回到原来的分屏高度（因最大化状态被清除）。
3. **窄窗口与边界**
   - 沿用 `paint_panel_actions` 的空位规则：若左侧空间不足以容纳按钮（`x > tabs_end` 条件失败），该按钮的 rect 为空且不绘制，不会覆盖最后一个 tab。
   - 当面板已最大化时，右侧 `maximize_button` 显示 `▾`（还原），新按钮在其左侧也显示 `▾`（隐藏）；两者功能由位置与点击区分：右=恢复分屏，左=隐藏整个面板。这是按“向下箭头隐藏面板”的要求保留的行为，后续若需视觉区分可再调整图标。
   - 隐藏面板后下一帧 `panel_hits.reset()` 清空 `hide_button`，不会残留点击命中区。
   - 最大化/非最大化、有无多终端时，点击命中优先级与其他面板按钮一致，且在 splitter 拖动判断之前。

## 4. 实现要点

1. `src/app/mod.rs`：`PanelHitAreas` 新增 `hide_button: Rect` 字段，并在 `reset()` 的解构与清零数组中加入（借助穷尽解构避免遗漏）。
2. `src/app/terminal_panes.rs`：新增常量
   ```rust
   pub(super) const PANEL_HIDE_LABEL: &str = " \u{eab4} ";
   ```
   放在 `PANEL_MAXIMIZE_LABEL` / `PANEL_RESTORE_LABEL` 附近，注释说明它是面板 tab 行最右侧隐藏整个面板的向下箭头。
3. `src/app/bottom_panel.rs::paint_panel_actions`：
   - 放置 `maximize_button` 后，用同一 `place()` 放置 `self.panel_hits.hide_button = place(PANEL_HIDE_LABEL);`；
   - `focus_button` 的条件保持“仅 Terminal tab 且多终端”，并追加 `!self.panel_hits.hide_button.is_empty()`，位于 hide 左侧；
   - 更新函数注释：从右到左顺序为 maximize/restore → hide → focus。
4. `src/app/frame.rs`：`header_slot` 的右边界改为面板实际最左控件：
   - 若 `!self.panel_hits.hide_button.is_empty()`，用 `hide_button.x + 1`；否则回退 `maximize_button.x + 1`（极窄屏 hide 放不下时仍保持旧布局）；
   - 同步更新注释（`+`/`∨` 紧邻 hide 按钮的 padding，而非直接紧邻 maximize）与槽宽 `need` 的判断。
5. `src/app/mouse_input.rs`：在 `maximize_button` 命中检查之后、`focus_button` 之前加入：
   ```rust
   if rect_contains(self.panel_hits.hide_button, m.column, m.row) {
       self.hide_terminal();
       return;
   }
   ```
   保持面板控件优先于 splitter 拖动的顺序。
6. 文档与测试同步：见下节与第 6 节；实现完成后在本文件补充“验证结果”。

## 5. 边界与风险

- **与 `maximize_button` 的图标重复**：面板最大化时两个按钮都显示 `▾`（左边隐藏、右边还原）；位置不同且 hover 区域分离，点击不会串。若后续需要区分，可更换 hide 图标或 tooltip（本次按需求使用向下箭头）。
- **单终端 tab 行按钮重叠风险**：`frame.rs` 的 `header_slot` 原本贴着 `maximize_button` 计算右边界；不调整会把 `+`/`∨` 画到新 `hide_button` 上并抢占点击，因此必须同步改为最左控件边界，并更新 `croft_loch_hangs_a_lone_terminals_buttons_on_the_tab_row` 测试。
- **窄宽度下按钮让位**：`place()` 自带“不能越过最后 tab 的右边界”的保护；`panel_row_controls_visibility_narrow_clipping_and_one_row_window` 需覆盖 `hide_button`，确认它在窄屏/一行窗口下为空、不会覆盖 tab。
- **隐藏后的状态清理**：直接复用 `hide_terminal()`，不手写 `show_terminal = false`，以确保 `terminal_maximized` 清除与焦点回收逻辑一致；面板隐藏后命中区由 `panel_hits.reset()` 清空。
- **键盘通道**：已有 `Ctrl+J` 和命令面板 `View: Toggle Terminal`；本按钮只新增鼠标入口，不新增命令/快捷键，不需要改命令注册表或 key-ledger 广告键位。
- **golden 范围**：约 46 个 golden 含面板行 `▴`；仅更新实际受影响的面板行，逐行复核 diff；`docs/bug.md` 记录的既有 golden 基线差异与 bless 副作用不要带入本次改动。
- **真实 PTY 环境**：`--zen` 会隐藏底部面板（CLI 语义，见 `src/cli.rs`），真实 PTY 测试不能用 `RealCroftPty` 默认的 `--zen` 启动；需要给 `RealCroftPty` 增加可选 `zen=False`（默认保持 `True` 不影响已有 Vim 套件）。定位按钮时不能与 PROBLEMS 工具条的 `All ▾` 混淆：应在含 `PROBLEMS`/`OUTPUT`/`TERMINAL` 的 tab 行上，找最右侧 `▴` 左侧的 `▾`。

## 6. 计划回归验证

实现完成后按以下方式验证，并把结果补记到本文档：

1. **Rust 单元测试**：
   - 在 `src/app/tests/terminal_panes.rs` 新增测试（如 `panel_hide_chevron_hides_the_panel_and_restores_focus`）：
     - 在 Terminal 与 PROBLEMS 等 tab、分屏与最大化状态下渲染，断言 `hide_button` 位于 `maximize_button` 左侧且与 `terminal_tab` 同一行，图标为 `\u{eab4}`（`▾`）；
     - 通过真实 `handle_mouse(Down(Left))` 点击 `hide_button`，断言 `!app.show_terminal`、`app.terminal_maximized == false`，若焦点原在 Terminal 则焦点回到 `Pane::Editor`；重新渲染后 `hide_button` 为空（`Rect::default()`）；
     - 再通过 `Ctrl+J`（`cycle_terminal_panel()`）显示面板，断言 `hide_button` 重新出现。
   - 更新既有布局断言：
     - `chevron_round_trip`：核对 `focus_button`、`hide_button`、`maximize_button` 从左到右的位置关系与最大化/还原图标；
     - `panel_row_controls_visibility_narrow_clipping_and_one_row_window`：把 `hide_button` 加入不重叠/隐藏/窄宽/一行窗口断言；
     - `croft_loch_hangs_a_lone_terminals_buttons_on_the_tab_row`：改为 `add.right() == hide_button.x`，并单独断言 `hide_button` 与 `maximize_button` 相邻关系；
     - `tests/terminal.rs` 中面板 hits 相关断言按新按钮补齐。
   - 定向命令示例：`cargo test --bin croft -- --test-threads=4 app::tests::terminal_panes`、`app::tests::terminal`。
2. **golden 更新**：
   - 跑 golden 相关测试，用 bless 仅更新面板 tab 行的 `▾` 新增（或按测试框架提供的定向更新方式），人工复核 46 个含 `▴` 的文件（以及窄屏 golden 是否因空间不足不显示新按钮）；不引入无关差异。
3. **真实 PTY 测试**（新增 `docs/bottom_panel_hide_pty_test.py`，真实 `croft` 二进制 + 真实 SGR 鼠标事件）：
   - 不传 `--zen` 启动，打开工作区中的文件（编辑器可见、底部面板可见），等待屏幕出现 `PROBLEMS`/`TERMINAL` tab 行；
   - 在 tab 行定位最右 `▴` 左侧的 `▾` 按钮（避免匹配 `All ▾`），发送真实 SGR 左键按下/释放事件（`\x1b[<0;col;rowM` / `m`）；
   - 断言面板 tab 行（`PROBLEMS`/`OUTPUT`/`TERMINAL`/`PORTS`/`CAPTURES`）消失，编辑器内容仍在；如有焦点断言需求，可用编辑器移动键观察状态栏 `Ln/Col` 变化确认焦点回到编辑器；
   - 发送 `Ctrl+J` 重新显示面板，断言 tab 行与新 `▾` 按钮重新出现，再次点击可再次隐藏；
   - 脚本退出码 0，文件内容未被修改。
4. **文档与回归性测试**：
   - 更新 `docs/KEYBINDINGS.md` 第 1208 行附近：新增 `Click the down chevron (left of the up chevron on the panel's tab row) | Hide the whole bottom panel. Shown on every panel tab`；同步 `docs/LAYOUT.md` 面板控件说明（如有必要）；
   - 跑 `every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`、`backticked_keys_read_as_the_chords_they_spell`、`keyboard_routes` 相关测试，以及 `git diff` 范围检查（不覆盖仓库中已有的未提交改动，包括 `docs/EXPLORER_KEYBOARD.md` 等）。

## 7. 实现与验证结果（2026-12-22）

- **代码落地**：
  - `src/app/mod.rs`：`PanelHitAreas` 新增 `hide_button: Rect`，并加入 `reset()` 的穷尽解构与清零；
  - `src/app/terminal_panes.rs`：新增 `PANEL_HIDE_LABEL = " \u{eab4} "`；
  - `src/app/bottom_panel.rs::paint_panel_actions`：在 `maximize_button` 左侧 `place(PANEL_HIDE_LABEL)` 得到 `hide_button`，`focus_button` 条件增加 `!hide_button.is_empty()`；
  - `src/app/frame.rs`：单终端 tab 行 `header_slot` 的右边界改为最左面板控件（优先 `hide_button.x`，否则回退 `maximize_button.x`）+1，避免 `+`/`∨` 覆盖 hide；
  - `src/app/mouse_input.rs`：`hide_button` 命中时调用 `toggle_terminal()` 并返回（位于 splitter 拖动处理与 `focus_button` 检查之前/相邻的既有面板控件分支内）；
  - 测试：`src/app/tests/terminal_panes.rs` 更新 `chevron_round_trip`（三按钮位置及 `▾` glyph）、`panel_row_controls_visibility_narrow_clipping_and_one_row_window`（加入 hide 的隐藏/窄宽/一行窗口断言）、`croft_loch_hangs_a_lone_terminals_buttons_on_the_tab_row`（`+` 紧邻 hide），新增 `panel_hide_chevron_hides_the_panel_and_restores_focus`；`src/app/tests/terminal.rs` 增加 hide hit 断言；
  - 文档：`docs/KEYBINDINGS.md`（Terminal 表格新增 down chevron 行，`⛶` 行改为“left of the chevrons”）、`docs/LAYOUT.md`（Pane management 增加 Hide the panel 条目）。
- **通过的定向测试**：
  - `panel_row_controls_visibility_narrow_clipping_and_one_row_window`；
  - `panel_hide_chevron_hides_the_panel_and_restores_focus`（Terminal / PROBLEMS、分屏与最大化状态、点击隐藏、焦点回收、重新显示）；
  - `whole_panel_maximize_chevron_chord_drag_and_file_open_restore`（含 `chevron_round_trip`）；
  - `croft_loch_hangs_a_lone_terminals_buttons_on_the_tab_row`。
- **golden**：46 个含面板 tab 行 `▴` 的 golden（`workbench*.txt`、`confirm-*.txt`、`scm-menu-*.txt`、`settings-editor.txt` 等）按实际输出更新为新增 `▾` 及对应样式段；只复制了本次运行生成且有预期差异的 46 个 actual 文件（`target/golden-actual` 另有 33 个旧残留未使用）。复跑 `cargo test --bin croft -- --test-threads=4 app::tests::golden`：**28 passed; 0 failed**。
- **真实 PTY**：新增 `docs/bottom_panel_hide_pty_test.py`（`RealCroftPty(..., zen=False)`，真实 `croft` 二进制 + 真实 xterm SGR 鼠标事件）：
  - 在 PROBLEMS 面板 tab 行、最右侧 `▴` 左侧定位新 `▾`；
  - 真实 SGR 左键点击后断言 `PROBLEMS` 消失，`OUTPUT`/`TERMINAL`/`PORTS`/`CAPTURES` 也消失，编辑器内容 `panel-file` 保留；
  - 真实 `Ctrl+J`（`\x0a`）恢复面板并再次定位 `▾`；
  - 面板聚焦时再次真实点击 `▾`：面板隐藏、`l` 使状态栏 `Ln 1, Col 2`（焦点回编辑器），文件未修改，退出码 0；
  - 结果：`BOTTOM PANEL HIDE REAL-ENVIRONMENT PTY TEST PASSED!`。
- **回归**：`python3 docs/vim_pty_test.py` 10 套 Vim 真实 PTY 套件全部通过（见 `docs/bug.md` 关于首跑 Suite 6 一次性 flake 的记录）。
- **模块级回归**：`app::tests::explorer` 56 passed, 0 failed；`app::tests::terminal`（含 `terminal_panes`）118 passed, 0 failed, 1 ignored；8 个 `every_advertised_chord_does_what_the_ledger_says*` 上下文测试仍只为既有基线差异（8 处 `shift+backtab`→`shift+tab`、1 处 `selection | cmd+e` 多 `sel=-`，见 `docs/bug.md` 2026-12-21）失败，没有本次新增的面板按钮键位或其他差异。

## 8. 2026-12-28 更新：`Ctrl+J` 改为三态循环

- `App::cycle_terminal_panel()`（`src/app/bottom_panel.rs`）按 `Ctrl+J` 在 **图1 正常分屏 → 图2 终端最大化 → 图3 隐藏（最小化）→ 图1 正常分屏** 间循环；隐藏态进入正常分屏，最大化态进入隐藏，正常分屏进入最大化。
- 状态仍由 `show_terminal` 与 `terminal_maximized` 派生，不新增独立枚举字段；`focus_pane(Pane::Editor)` 在最大化时清 `terminal_maximized` 的既有路径保持不变。
- `hide_terminal()` 抽出隐藏动作（清最大化、焦点从终端回编辑器），供 `cycle_terminal_panel()`、隐藏按钮与二态 `toggle_terminal()` 复用；`toggle_terminal()` 保持两态，继续服务命令面板 `View: Toggle Terminal`、布局菜单 `Toggle Panel` 与右上角布局图标。
- `Ctrl+Shift+J` 与面板最大化按钮继续调用 `toggle_terminal_maximize()`，语义不变。
- 关闭最后一个终端的拒绝提示由 `"Cannot close the last terminal; press Ctrl+J to hide"` 改为 `"Cannot close the last terminal; press Ctrl+J to cycle the terminal panel"`，避免三态下“按一次即隐藏”的误导；同步更新 `src/app/tests/golden/key-ledger.txt` 的 3 处输出。
- 验证：真实 PTY 脚本 `docs/toggle_terminal_cycle_pty_test.py` 覆盖三态循环（`0x0a`、kitty CSI-u、xterm modifyOtherKeys=2 三种编码及 kitty Repeat/Release）、焦点变化、初始隐藏、与 `Ctrl+Shift+J` 组合、隐藏按钮只隐藏与最后终端提示文案，已通过；受影响的 `docs/bottom_panel_hide_pty_test.py`、`docs/terminal_find_keys_pty_test.py`、`docs/terminal_ctrl_p_pty_test.py` 已同步并全部通过（后两者改为按两次 `Ctrl+J` 才到隐藏态）。
- 定向单测：`src/app/tests/layout.rs` 新增 `ctrl_j_cycles_terminal_panel_split_maximized_hidden`、`ctrl_j_from_initial_hidden_enters_normal_split`、`toggle_terminal_command_stays_two_state`；`src/app/tests/terminal_panes.rs` 更新最后终端提示断言；`app::tests::key_ledger` 的 8 个上下文 ledger 测试、`app::tests::golden`（28 passed）、`app::tests::keybindings`（49 passed）与 `ctrl_j` 过滤的 9 个测试均通过。
