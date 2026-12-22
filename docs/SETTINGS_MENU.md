# Settings (gear) menu

Status: **implemented**.

## Goal

The activity-bar settings gear (the gear above the bottom of the activity bar)
opens a small menu. Besides **Color Theme** and **Customize Layout**, it now
also offers **Command Palette** so the palette can be reached from the gear
menu as well as from its keyboard shortcut.

## Behaviour

Gear click → menu rows, in order:

1. **Color Theme** — shortcut hint `⌘K ⌘T` (`Ctrl+K Ctrl+T` off macOS); opens
   the searchable theme picker.
2. **Customize Layout** — opens the Customize Layout popup.
3. **Command Palette** — shortcut hint `⌘⇧P` (`Ctrl+Shift+P` off macOS,
   rendered by `platform_shortcut_for`); closes the menu and opens the command
   palette through the existing `MenuAction::ShowCommandPalette` dispatch
   (`App::open_command_palette`), exactly like the chord.
4. **Help** — shortcut hint `F1`; closes the menu and opens the Keyboard
   Shortcuts modal through `MenuAction::ShowShortcuts` →
   `App::open_shortcuts_modal()`, exactly like `F1` (status
   `Shortcuts: Esc to close`).

The menu is anchored to the gear's right edge, opens upward when there is not
enough room below, and marks the gear active while open (existing behaviour).
Choosing any row closes the menu before dispatching its action.

## Implementation

* `src/app/workbench.rs::open_settings_menu`: appends
  `(String::from("Command Palette"), MenuAction::ShowCommandPalette)` and
  `(String::from("Help"), MenuAction::ShowShortcuts)` to the
  `ContextMenu::flat` rows. `ShowCommandPalette` needed no new `MenuAction`;
  `Help` adds `MenuAction::ShowShortcuts` (`src/app/mod.rs`), whose
  `shortcut_for` returns `Some("F1")` and whose `dispatch_menu_action` calls
  `self.open_shortcuts_modal()` (`src/app/menus.rs`). `"Help"` is listed in
  `src/i18n.rs::TRANSLATABLE`.
* `src/app/menus.rs`: `MenuAction::ShowCommandPalette` already maps to
  `shortcut_for(...) = Some("⌘⇧P")` and dispatches to
  `self.open_command_palette()`.
* `src/i18n.rs`: `"Command Palette"` is already in `TRANSLATABLE`, so the
  locale-template scan stays satisfied.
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

* Unit/integration tests: `cargo test clicking_gear_and_sponsor_heart_actions_and_palette_command`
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

1. **实现层测试**（已更新 `src/app/tests/settings.rs::clicking_gear_and_sponsor_heart_actions_and_palette_command`）：
   * 在 SSH 会话中运行该测试时，既有的 sponsor heart 断言会因 `App::new` 判定
     `session.is_remote` 而失败（见 `docs/bug.md` 2026-12-22）；去除 SSH 环境变量后运行：
     ```bash
     env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY -u SSH_AUTH_SOCK \
       cargo test --bin croft -- --test-threads=4 \
       clicking_gear_and_sponsor_heart_actions_and_palette_command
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
     PTY 中活动栏图标由 `icon_render` 转为 fallback 字符：sponsor heart 为 `♥`，
     其下方一行的齿轮为 `*`（不是 PUA `\u{eb51}`，见 `docs/bug.md`）。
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
