# Settings (gear) menu

Status: **implemented**.

## Goal

The activity-bar settings gear (the gear above the bottom of the activity bar)
opens a small menu. It offers **Color Theme**, **Customize Layout**, a
**Show GitLens** quick toggle for the existing inline-blame setting,
**Command Palette**, **Help** and **Update**.

## Behaviour

Gear click → menu rows, in order:

1. **Color Theme** — shortcut hint `⌘K ⌘T` (`Ctrl+K Ctrl+T` off macOS); opens
   the searchable theme picker.
2. **Customize Layout** — opens the Customize Layout popup.
3. **Show GitLens: on/off** — a quick entry for the existing
   `disable_inline_blame` setting, whose label names the current state.
   Choosing it runs the existing palette command `Git: Toggle Inline Blame`
   through `MenuAction::RunCommand(Command::ToggleInlineBlame)`, closes the
   menu, flips the annotation and status (`Inline Blame: on/off`), and
   persists `disable_inline_blame`. It shares state with the Settings hub's
   `Git: Inline Blame` row, Settings editor's `disable_inline_blame` switch
   and the Command Palette command.
4. **Command Palette** — shortcut hint `⌘⇧P` (`Ctrl+Shift+P` off macOS,
   rendered by `platform_shortcut_for`); closes the menu and opens the command
   palette through the existing `MenuAction::ShowCommandPalette` dispatch
   (`App::open_command_palette`), exactly like the chord.
5. **Help** — shortcut hint `F1`; closes the menu and opens the Keyboard
   Shortcuts modal through `MenuAction::ShowShortcuts` →
   `App::open_shortcuts_modal()`, exactly like `F1` (status
   `Shortcuts: Esc to close`).
6. **Update** — runs `MenuAction::CheckForUpdates` (palette "Update").

The menu is anchored to the gear's right edge, opens upward when there is not
enough room below, and marks the gear active while open (existing behaviour).
Choosing any row closes the menu before dispatching its action.

## Implementation

* `src/app/workbench.rs::open_settings_menu`: builds the
  `ContextMenu::flat` rows. `Show GitLens: {on|off}` uses
  `MenuAction::RunCommand(Command::ToggleInlineBlame)`; `menu_action_command`
  and `menu_hint` (`src/app/menus.rs`) resolve its user-bound chord, and
  `dispatch_menu_action` runs `run_command`, which reaches the existing
  `App::toggle_inline_blame()` without a duplicate `MenuAction` or dispatch
  arm. The state is read when the menu opens, so a reopening menu names the
  state the toggle left behind.
  `ShowCommandPalette` required no new `MenuAction`; `Help` adds
  `MenuAction::ShowShortcuts` (`src/app/mod.rs`), whose `shortcut_for` returns
  `Some("F1")` and whose `dispatch_menu_action` calls
  `self.open_shortcuts_modal()`. `"Help"` is listed in
  `src/i18n.rs::TRANSLATABLE`.
* `src/app/menus.rs`: `MenuAction::ShowCommandPalette` already maps to
  `shortcut_for(...) = Some("⌘⇧P")` and dispatches to
  `self.open_command_palette()`.
* Docs: `docs/KEYBINDINGS.md` (gear click row), `docs/LAYOUT.md` (activity bar
  gear menu), `docs/ARCHITECTURE.md` (workbench description) updated.

## Edge cases and risks

* Menu height grows by one row; `menu_rect` clamps the bottom-anchored menu on
  short terminals, and keyboard navigation (`↑`/`↓`/`Enter`/`Esc`) and mouse
  row hit-testing use the shared `ContextMenu` path, so no extra geometry code
  is needed.
* Menu label `Command Palette` and `ShowCommandPalette` shortcut hint must stay
  in sync with the palette command; the existing shortcut comes from
  `shortcut_for`, so both macOS and Linux hints stay consistent.
* Existing tests that asserted the exact gear-menu rows must include the new
  row; the gear-menu test also exercises opening the palette from the row.

## Verification

* Unit/integration tests: `cargo test clicking_gear_actions_and_sponsor_palette_command`
  (gear menu rows/actions including Command Palette, shortcut hint off macOS,
  Enter on Color Theme still opens the theme picker, choosing Command Palette
  opens `app.command_palette`) and `cargo test locale_template`.
* Live launch: start croft in a PTY, click the settings gear, confirm the menu
  shows `Color Theme    Ctrl+K Ctrl+T`, `Customize Layout`, and
  `Command Palette    Ctrl+Shift+P` (Linux), then click/Enter the Command
  Palette row and confirm the palette opens and the menu closes.

## 追加 Help 菜单项（与 F1 效果一致）— 实现与验证结果（2026-12-22）

### 目标

齿轮菜单（设置菜单）在现有三行之后追加一行 **Help**（右侧提示 `F1`）；
选择该行后面板关闭菜单并执行与按 `F1` 完全相同的动作：打开 Keyboard
Shortcuts 速查表 modal（`ShortcutsModal`），状态栏显示
`Shortcuts: Esc to close`；随后按 `Esc` / `q` / `F1` 关闭。

### 现状

* 齿轮菜单由 `src/app/workbench.rs::open_settings_menu` 构造，追加前为三行：
  `Color Theme`（`OpenThemePicker`）、`Customize Layout`（`OpenCustomizeLayout`）、
  `Command Palette`（`ShowCommandPalette`）；现在第四行为 `Help`（`ShowShortcuts`）。
* `F1`（`src/app/key_input.rs:1413`）直接调用
  `App::open_shortcuts_modal()`（`src/app/settings.rs`），与命令面板命令
  `Cmd::KeyboardShortcuts`（`Help: Keyboard Shortcuts Reference`，默认 F1）打开同一个 modal。
* `MenuAction` 在 `src/app/mod.rs` 中定义；`shortcut_for`
  （`src/app/menus.rs`）为穷尽 match，必须为每个新 action 显式给出快捷键提示或
  `None`；`dispatch_menu_action` 负责执行菜单行。

### 行为定义

1. 打开齿轮菜单时显示四行（顺序）：
   1. `Color Theme`
   2. `Customize Layout`
   3. `Command Palette`
   4. `Help`（快捷键提示 `F1`）
2. 选择 `Help`（鼠标点击或键盘 `↑`/`↓` + `Enter`）：
   * 先按既有菜单路径关闭菜单（`dismiss_context_menu()`）；
   * 再调用 `self.open_shortcuts_modal()`，与 F1 调用同一个函数；
   * 若 modal 已打开则保持既有幂等行为（不重复创建）；打开时状态为
     `Shortcuts: Esc to close`；
   * 关闭快捷键 modal 的按键（`Esc`、`q`、`F1`）行为不变。
3. 不改变菜单中其它三行的顺序、文本与动作；不新增命令面板命令或全局键位；
   `F1` 仍由既有键位/F1 快捷键表负责。

### 实现要点

1. `src/app/mod.rs`：`MenuAction` 新增 `ShowShortcuts`（带注释：settings gear →
   "Help"，打开 F1 的 Keyboard Shortcuts modal）。
2. `src/app/workbench.rs::open_settings_menu`：在 rows 末尾追加
   `(String::from("Help"), MenuAction::ShowShortcuts)`。
3. `src/app/menus.rs`：
   * `shortcut_for` 新增 `MenuAction::ShowShortcuts => Some("F1")`；
   * `dispatch_menu_action` 新增 `MenuAction::ShowShortcuts => self.open_shortcuts_modal()`；
   * `menu_action_command` 保持 `_ => None` 即可（`menu_hint` 会回退到
     `platform_shortcut_for` 显示 `F1`；F1 不受平台修饰键转换影响）。
4. `src/app/tests/mod.rs::menu_row_actions`：把 `MenuAction::ShowShortcuts` 加入
   已遍历菜单行，保证 `every_shortcut_the_menus_advertise_is_on_a_walked_menu_row`
   能识别 `F1` 菜单提示。
5. `src/i18n.rs`：将 `"Help"` 加入 `TRANSLATABLE`（源码扫描测试要求所有界面字面量
   在翻译模板列表中，否则 `locale_template` 测试失败）。
6. 文档：`docs/KEYBINDINGS.md`（齿轮点击行提到 Help/F1）、`docs/LAYOUT.md`（gear menu
   列表）、`docs/ARCHITECTURE.md`（workbench gear menu 描述）同步更新；本文件记录实现
   与验证结果。

### 回归验证（2026-12-22，全部通过）

1. **实现层测试**（已更新 `src/app/tests/settings.rs::clicking_gear_actions_and_sponsor_palette_command`）：
   * 在 SSH 会话中运行该测试时，既有的 sponsor heart 断言会因 `App::new` 判定
     `session.is_remote` 而失败（见 `docs/bug.md` 2026-12-22）；去除 SSH 环境变量后运行：
     ```bash
     env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY -u SSH_AUTH_SOCK \
       cargo test --bin croft -- --test-threads=4 \
       clicking_gear_actions_and_sponsor_palette_command
     ```
     结果 `1 passed; 0 failed`：齿轮菜单四行顺序/动作包含 `MenuAction::ShowShortcuts`，
     labels 末尾为 `"Help"`；`platform_shortcut_for(&MenuAction::ShowShortcuts, false)`
     为 `Some("F1")`；键盘 `↓`×3 + `Enter` 选中 Help 后菜单关闭、
     `app.shortcuts_modal.is_some()`、状态为 `"Shortcuts: Esc to close"`；`Esc` 关闭后
     真实 `F1` 打开同一 modal 并再次关闭。
   * `every_shortcut_the_menus_advertise_is_on_a_walked_menu_row`：结果 `1 passed; 0 failed`。
   * `cargo test --bin croft -- --test-threads=4 i18n::tests`：结果 `7 passed; 0 failed`
     （含 `built_in_catalogs_and_translatable_list_invariants` 与 `locale_template`）。
   * `backticked_keys_read_as_the_chords_they_spell` 与
     `every_palette_chord_is_on_the_f1_sheet_and_in_the_docs`：各 `1 passed; 0 failed`。
2. **真实环境 PTY 测试**（主验收，新增 `docs/settings_menu_help_pty_test.py`）：
   ```bash
   cargo build --bin croft
   python3 docs/settings_menu_help_pty_test.py
   ```
   * 结果：`SETTINGS MENU HELP REAL-ENVIRONMENT PTY TEST PASSED!`，退出码 0，耗时约 3 秒。
   * 启动真实 `croft`（`zen=False`、`rows=40, cols=120`，打开 `root.txt`）；在无图片协议的
     PTY 中活动栏图标由 `icon_render` 转为 fallback 字符：底部齿轮为 `*`
     （不是 PUA `\u{eb51}`，见 `docs/bug.md`）。
   * 真实 SGR 鼠标左键点击齿轮后，屏幕弹出四行菜单：
     `Color Theme  Ctrl + K  Ctrl + T`、`Customize Layout`、
     `Command Palette  Ctrl + Shift + P`、`Help  F1`；脚本断言四行顺序与 `Help` 行含 `F1`。
   * 真实鼠标点击 `Help` 行：菜单关闭（`Customize Layout` 从屏幕消失），出现
     `Shortcuts — / to search` 标题与状态 `Shortcuts: Esc to close`。
   * `Esc` 关闭 modal 后，重新点击齿轮并用键盘 `↓`×3 + `Enter` 选择 `Help`，同样打开 modal；
     `Esc` 关闭后再用真实 `F1` 字节（`\x1bOP`）打开同一 modal，`F1` 再次关闭。
   * 收尾断言 `root.txt` 内容仍为 `settings-help-file\n`，`:qa!` 退出码 0。
   * 测试思路与脚本入口已记录在 `docs/VIM_TESTING.md`。
3. **golden**：齿轮菜单未出现在任何 golden 场景，未发生 golden/key-ledger 变化。

### 边界与风险

* 菜单多一行后高度 +1；`menu_rect` 负责底部弹出时的屏幕 clamp，键盘与鼠标命中沿用
  `ContextMenu`，无需额外几何代码。
* `shortcut_for` 穷尽 match：遗漏新 arm 会编译失败，这是预期的保护。
* 新增标签 `Help` 必须加入 `TRANSLATABLE`，且不能与命令面板标题冲突（命令面板标题为
  `Help: Keyboard Shortcuts Reference`，不等于 `Help`）。
* 与 F1 的一致性依赖共用 `open_shortcuts_modal()`，不复制 modal 初始化逻辑。
* 点击 `Help` 行不应影响编辑器内容或当前标签；真实 PTY 测试断言文件内容未变、退出正常。

## 追加 Show GitLens 快速入口与 inline blame 120 列对齐 — 实现与验证结果（2026-12-23）

### 目标

1. GitLens 风格 inline blame 统一对齐到从文本区左边缘起 **120 个显示 cell**
   的位置；如果当前行显示宽度**超过 120 列**，则放在行尾后 **2 列**的位置。
   正好 120 列的行不算超过，仍对齐固定列。
2. 齿轮菜单追加 `Show GitLens: on/off` 快速入口；沿用现有
   `disable_inline_blame` 开关（不新增配置字段）。

### 实现要点

1. `src/widgets/editor/render.rs::paint_row_overlays`：
   * `const BLAME_COLUMN: usize = 120;`
   * 判断是否超过 120 列用**整行绘制宽度**：`cells_before(raw, line_len)` 加上
     本行所有 inlay span 的宽度（`row_inlay_spans(line_idx)`：LSP inlay hints、
     颜色色块、行尾 SARIF step mark，含锚定在 `line_len` 的尾随 span）；
   * 未超过：`start_x = frame.text_x + BLAME_COLUMN as u16`；
   * 超过：`start_x = frame.text_x + row_cells.cell(line_len) as u16 + 2`
     （`row_cells.cell(line_len)` 已包含锚定在 `line_len` 的 hint）；
   * 宽度按显示 cells 计（`\t` 按当前 Tab Size 展开、宽字符占 2 列），不是字符数；
   * 只改 inline blame，不改同处的 debugger inline values / CodeLens；
   * `blame_span`（悬浮/点击命中区）直接使用新 `start_x`，右边界裁剪逻辑不变。
2. `src/app/workbench.rs::open_settings_menu`：
   * 在 `Customize Layout` 与 `Command Palette` 之间插入
     `format!("Show GitLens: {on|off}")`，动作是
     `MenuAction::RunCommand(Command::ToggleInlineBlame)`；
   * 不新增 `MenuAction`；`menu_hint` 会显示用户为 `toggle_inline_blame`
     绑定的快捷键（如有），`dispatch_menu_action` 统一走 `run_command` →
     `App::toggle_inline_blame()`，写入同一个 `disable_inline_blame` 字段并同步
     `editor.blame_enabled` 与状态栏。

### 测试覆盖

* 新增单测 `widgets::editor::tests::inline_blame_aligns_at_120_cells_or_two_past_a_longer_line`：
  Tab Size 4 与 2 下短行（含 `\t` 与宽字符 `中`）都对齐固定 120 列且前面全为空格；
  正好 120 列的行在固定列；40 个 Tab 在 Tab Size 4 下为 160 显示列（仅 40 字符），
  超过 120 列后从行尾后 2 列开始；正文 100 列 + 行尾 30 列 inlay hint（锚定 `line_len`）
  使绘制宽度为 130 列，标注从 132 列开始而不覆盖 hint；正文 100 列 + 行尾 24 列
  SARIF step mark 使绘制宽度为 124 列，标注从 126 列开始；`blame_commit_at`
  命中区跟随起点。
* 新增单测 `app::tests::settings::gear_menu_show_gitlens_quick_toggle_syncs_inline_blame`：
  菜单项标签与 `RunCommand(ToggleInlineBlame)` 动作、切换后菜单关闭 / 状态栏 /
  `editor.blame_enabled`、再次打开显示 `off`、恢复 `on`，以及 Settings hub
  的 `Git: Inline Blame` 行同步。
* 更新既有测试的行顺序与导航次数：
  `clicking_gear_actions_and_sponsor_palette_command`（6 行菜单，
  Command Palette 3 次 Down、Help 4 次 Down）与
  `command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file`。
* 更新 `docs/settings_menu_help_pty_test.py` 为 6 行菜单断言与 4 次 Down 到 Help。
* 新增 `docs/inline_blame_gitlens_pty_test.py`（真实 PTY）覆盖上述两条需求。
* 为容纳固定 120 列，将依赖命中/绘制 blame 的应用测试画布宽度从 120 改为 300：
  `inline_blame_paints_cursor_line_and_toggles_with_provenance_lens`、
  `inline_blame_line_commands_and_hover_card`、
  `a_blame_card_for_a_commit_no_longer_under_the_pointer_is_dropped`。

### 验证结果

* `cargo build --bin croft`：成功。
* 真实 PTY（最新构建二进制）：
  * `python3 docs/inline_blame_gitlens_pty_test.py`：通过
    (`INLINE BLAME GITLENS REAL-ENVIRONMENT PTY TEST PASSED!`)。
    覆盖：真实 git 仓库 blame；41 列短行对齐 120 列（`;` 到作者间隔 79 格），
    真实点击状态栏 `Tab Size: 4` → `Tab Size: 2` 后短行仍为 79 格；向下移动到
    160 列长行时 `;` 到作者间隔 2 格；40 个 Tab + `;` 在 Tab Size 2 下为 81 显示列
    （间隔 39 格），切回 Tab Size 4 后为 161 列（间隔 2 格）；真实点击齿轮菜单
    `Show GitLens: on` 后标注消失、状态 `Inline Blame: off`、`config.json` 持久化
    `disable_inline_blame: true`；重开菜单显示 `Show GitLens: off` 并切回；
    第二个真实进程以保存的配置启动时无标注、菜单显示 off，点击后标注恢复为短行
    固定 120 列（间隔 79 格）；文件内容未变、退出码 0。
  * `python3 docs/settings_menu_help_pty_test.py`：通过
    (`SETTINGS MENU HELP REAL-ENVIRONMENT PTY TEST PASSED!`)。
* 定向单元/集成测试（`env -u SSH_* cargo test --bin croft -- --test-threads=4 ...`）：
  `cargo test ... blame`（17 个与 blame 相关的测试全部通过，含上述新增 120 列 / inlay hint /
  SARIF step mark 用例）、`gear_menu_show_gitlens_quick_toggle_syncs_inline_blame`、
  `clicking_gear_actions_and_sponsor_palette_command`、
  `command_palette_backspace_deletes_the_prefix_and_returns_to_go_to_file`、
  `settings_hub_lists_toggles_provenance_and_layer_rows`、
  `settings_hub_toggle_preserves_filter_and_selected_row`：全部通过。
  （在 SSH 环境下运行齿轮/赞助测试需按 `docs/bug.md` 去掉 `SSH_*` 环境变量。）

### 边界与风险

* 文本区窄于 120 列时，固定 120 列的标注会被右边界裁剪（沿用既有裁剪逻辑）；
  超过 120 列的长行仍紧贴行尾后两列，不受固定列影响。
* `Show GitLens` 是动态标签（带 on/off），沿用 Settings hub 动态标签的做法；
  不新增翻译条目。
* 菜单多一行后高度 +1，`menu_rect` 及键盘/鼠标命中沿用 `ContextMenu`。
