# Bug and test-trap log

Cross-cutting traps found while locating, building, testing or running croft.
Each entry records the symptom, root cause, fix, blast radius and how to
reproduce/regress.

## 2026-12-22: baseline test/format traps found while landing Open Recent

Four pre-existing traps surfaced while verifying File → Open Recent. The
follow-up review pass fixed the three test failures and kept the rustfmt
prevention rule; details and regression commands below.

### Baseline `typing_with_images_on_does_not_stream_images_per_keystroke` re-sends icon images

- **Symptom:** `cargo test --test cli typing_with_images_on_does_not_stream_images_per_keystroke`
  fails with `20 keystrokes wrote 57430 bytes: images are being re-sent per
  frame`; the other 24 CLI integration tests pass.
- **Root cause:** this predates Open Recent: the same test fails on a clean
  detached-HEAD worktree (`57361 bytes`). Baseline commit `8064c490e`
  ("render icons from a bundled atlas without Nerd Fonts", 2026-12-21) added
  the iTerm2 icon-strip picture path. On the first keystroke the file turns
  dirty: the tab's close icon (`✕`, codicon U+EA8C) slot disappears and a text
  `●` replaces it. `src/app/icon_strips.rs::iterm_shape_changed` treated any
  vanished run as a shape change and called `reset_sent()`, arming the
  `icon_strips.clear` latch; the main loop's `consume_any_image_clear` then ran
  `terminal.clear()` (`\x1b[2J`) and `forget_sent_images()`, re-sending every
  inline picture on screen (33 images, ~45 KB on that one key).
- **Fix (review pass):** removed the full-screen wipe for vanished/changed
  runs. `flush_iterm_icon_strips` now drops vanished sent keys and rewrites
  only their still-blank cells in place with the current cell style (`?25l` +
  save/restore cursor), which evicts iTerm2's cached cell-buffer pictures;
  non-blank cells were already rewritten by ratatui's diff. Unchanged runs
  keep their cache; full-screen wipes remain only for geometry changes
  (resize / font zoom) primed in `prime_icon_strip_clear`. See
  `docs/ICONS.md`.
- **Blast radius:** iTerm2/WezTerm cell-buffer icon strips
  (`src/app/icon_strips.rs`, `sgr_for_cell` in `src/app/inline_images.rs`);
  Kitty's separate-layer strips are unaffected. The CLI budget test now
  passes.
- **Regression:**
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --test cli typing_with_images_on_does_not_stream_images_per_keystroke`;
  unit tests
  `app::tests::icons::iterm2_vanished_run_with_text_overdraw_does_not_wipe_or_resend`,
  `iterm2_vanished_blank_cell_is_rewritten_and_other_runs_stay_cached`,
  `iterm2_resize_is_primed_before_the_frame_clear`,
  `iterm2_resize_wipes_once_then_repaints_instead_of_looping`.

### Baseline `Find in Files` right-click row misses its translation and menu test update

- **Symptom:** `cargo test --test cli locale_template_lists_every_string_croft_translates`
  fails with `1 string(s) croft translates are missing from the template; add
  them to i18n::TRANSLATABLE: "Find in Files" (app/right_click.rs)`, and
  `app::tests::menus::editor_context_menu_clipboard_and_palette_actions`
  panics at `src/app/tests/menus.rs:325` with
  `tail = ["---", "Find in Files", "---", "Command Palette"]` instead of
  `["Copy", "Paste", "---", "Command Palette"]`.
- **Root cause:** the editor right-click menu's `"Find in Files"` row
  (`src/app/right_click.rs`) is present in this baseline but was never added
  to `i18n::TRANSLATABLE`, and the older `tail.take(4)` assertion in the
  menus test was not shifted for the inserted row.
- **Fix (review pass):** added `"Find in Files"` to `i18n::TRANSLATABLE` and
  widened the menus test tail to the six rows
  `["Copy", "Paste", "---", "Find in Files", "---", "Command Palette"]`. Both
  tests pass.
- **Blast radius:** that locale-template integration test and one editor
  context-menu assertion; runtime menus are unaffected.
- **Regression:** run `cargo test --test cli locale_template_lists_every_string_croft_translates`
  and `cargo test --bin croft app::tests::menus::editor_context_menu_clipboard_and_palette_actions`.

### Key-ledger records `shift+backtab` while current parsing spells `shift+tab`

- **Symptom:** the `every_advertised_chord_does_what_the_ledger_says_*` tests
  fail with lines like `- editor | shift+backtab | ...` / `+ editor | shift+tab
  | ...`, and `every_listed_chord_runs_its_command` reports
  `dedent_lines [Shift+Tab]` as not pressed in every context.
- **Root cause:** `src/app/tests/golden/key-ledger.txt` stores the chord
  spelling `shift+backtab` for Shift+Tab, but the current key-event spelling
  path (`Chord::from_event` / `spell`) emits `shift+tab`; the ledger was stale
  relative to the baseline keymap code. `selection | cmd+e` also lacked
  `sel=-`: toggling Vim mode with Cmd+E while a selection exists now clears
  that selection.
- **Fix (review pass):** rewrote the eight `shift+backtab` rows to `shift+tab`
  and updated `selection | cmd+e` to
  `sel=- status="vim mode on" +vim`. No production keymap change.
- **Blast radius:** key-ledger snapshot tests only; the shortcuts themselves
  behave the same.
- **Regression:** run
  `cargo test --bin croft app::tests::key_ledger`; the Open Recent-specific
  `every_shortcut_the_menus_advertise_is_on_a_walked_menu_row` passes too.

### `rustfmt` on `src/app/mod.rs` recurses into sibling modules; baseline is not fully rustfmt-clean

- **Symptom:** `cargo fmt --all -- --check` reports diffs in untouched files
  such as `src/app/editor_input.rs`; running `rustfmt src/app/mod.rs` would
  rewrite every child module under `src/app/` (because rustfmt follows `mod`
  declarations by default).
- **Root cause:** the baseline tree is not fully rustfmt-1.9-clean and the
  module file is a tree root.
- **Fix/prevention:** format only the files worked on, with child recursion
  disabled: `rustfmt --edition 2024 --config skip_children=true
  src/app/mod.rs ...` (or `rustfmt --check` the same way). Do not run
  `cargo fmt --all` or bare `rustfmt` on a module root in this tree. The
  review pass left the unrelated baseline formatting diffs untouched and
  verified every changed file with this command.
- **Blast radius:** formatting churn across unrelated files; no runtime effect.
- **Regression:** `git status --short` after formatting should list only the
  intended files, and `rustfmt --edition 2024 --config skip_children=true
  --check <changed files>` should be silent.

### Review-pass findings in Open Recent (fixed in the same pass)

- `RecentFile.version` was never checked: a store written by a newer schema
  would be parsed and overwritten. `load_checked` now rejects a version newer
  than `STORE_VERSION` as an error (reads as empty, writes/clear refuse);
  regression
  `recent::tests::future_store_versions_read_empty_and_are_never_overwritten`.
- SSH `path: Some("")` and `None` displayed the same `[SSH: host]` row but
  deduped apart when a pre-existing store already held the empty spelling.
  `record_at` normalizes empty to `None` and `same_target` compares empty as
  `None`; regression
  `recent::tests::an_empty_ssh_path_records_as_no_path_and_dedupes`,
  `recent::tests::a_stored_empty_ssh_path_dedupes_with_no_path`.
- `App::new`'s test build used a pid-only temp `recent.json` path that could
  read a stale file from an earlier run with the same pid; it now uses
  `crate::recent::store_path()` (the test build's isolated
  `paths::config_dir()`), still overridable via `App::recent_path`.
- Selecting a recent row whose path exists but is not a folder/file now says
  `Recent path is not a folder` / `Recent workspace path is not a file`
  instead of `no longer exists`; missing targets keep the old notice.
- Added `recent_records_re_roots_but_not_the_tour_scratch_workspace` covering
  re-root recording and the tour's `without_terminal_sync` no-record path.

### `scripts/check_arch_content.py` default base reports the removed `src/termux.rs` row

- **Symptom:** `python3 scripts/check_arch_content.py` exits 1 with
  `src/termux.rs: row gone from the tree entirely`; running it against `HEAD`
  prints `every shortened module has a prose section; no rows dropped` (exit 0).
- **Root cause:** the script defaults to `origin/main` (`0.2.280`), which
  predates the 2026-12-21 removal of the Termux font installer and its
  `docs/ARCHITECTURE.md` tree row; this branch (`develop`) correctly has the
  row gone. The Open Recent edits only add a `recent.rs` row.
- **Fix / handling:** no script or doc change; verify with
  `python3 scripts/check_arch_content.py HEAD` when checking a working-tree
  change on this branch.

## 2026-12-21: existing full-suite failures found while landing the icon work

Full run: `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test` on this
CentOS 7.9 host: 4886 passed, 7 failed, 48 ignored. Two failures are the
environment missing `lldb-dap` (`debug::*`), two are parallel-load flakes that
pass alone (`widgets::diff::tests::a_lockfile_sized_change_is_diffed_within_the_deadline`,
`app::tests::agents::new_navigator_conversation_uses_the_effective_local_address_and_respects_the_owner`),
and three reproduce on their own. A second full run after fixing the three
below gave 4889 passed / 4 failed: the two `lldb-dap` ones, `widgets::diff`
again (5 s deadline measured 6.8 s under the full parallel suite; 0.9 s
alone), and `collab::tests::probe_relay_alive_coordinates_with_shutdown_under_bind_lock`
(`probe_relay_alive` returned false under load; it passes 5/5 alone in
0.01 s). A third full run after the icon follow-up fixes gave 4891 passed /
5 failed: the same two `lldb-dap` failures plus three timer/load flakes
(`widgets::diff` at 14.6 s,
`dap::transport::tests::disconnect_teardown_ends_launched_debuggee_with_answering_and_silent_adapters`
"dropping must not block the UI thread", and
`history::tests::a_slow_writer_keeps_its_staging_file_however_old_it_looks`),
all three of which pass alone (2.2 s, <0.1 s and 0.9 s). None of the icon,
golden, tick-budget, popup, key-ledger or fish tests failed. These
timer-sensitive tests are load flakes, unrelated to the icon work.

### `popups::every_picture_waits_for_every_popup` assumed no SSH hosts

- **Symptom:** `with no pop-up open every picture shows` gets
  `[false, false, false, true]`; the SSH empty-state clear latch is armed
  although no pop-up is open.
- **Root cause:** `App::new` builds `RemotePanel` with
  `discover_ssh_targets()`, which reads the developer's `~/.ssh/config`. This
  host has real `Host` entries, so `remote.targets` is non-empty and
  `flush_ssh_empty_state_overlay` decides the empty-state illustration must
  hide (`hide_and_request_clear`), latching a clear. A clean CI host has no
  `~/.ssh/config`, so the test only passed there.
- **Fix:** `app_with_pictures` clears `app.remote.targets` after
  `set_sidebar_view(SidebarView::Remote)`; the test is about picture flushes,
  not the developer's host list.
- **Blast radius:** test-only (`src/app/tests/popups.rs`); production remote
  discovery is unchanged.
- **Regression:** run
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --bin croft app::tests::popups::every_picture_waits_for_every_popup`.
  It must pass with `~/.ssh/config` containing hosts.

### `key_ledger::every_shortcut_the_menus_advertise_is_on_a_walked_menu_row` missed the new File menu

- **Symptom:** `not reached: ["⌃Q"]`. `shortcut_for(MenuAction::Quit)` returns
  `⌃Q` but no walked menu row reaches `Quit`.
- **Root cause:** the activity-bar File menu (added in `feat(activity-bar): add
  File menu and shared path picker`) lists `Exit` (`MenuAction::Quit`), but
  `menu_row_actions` in `src/app/tests/mod.rs` never walked that menu.
- **Fix:** `menu_row_actions` includes the File menu's actions
  (`OpenFileDialog`, `OpenFolderDialog`, `Quit`); the two dialog actions have
  no shortcut and `Quit` is now reached.
- **Blast radius:** test-only (`src/app/tests/mod.rs`); the File menu itself is
  untouched.
- **Regression:** run
  `cargo test --bin croft app::tests::key_ledger::every_shortcut_the_menus_advertise_is_on_a_walked_menu_row`.

### fish integration left croft's dir in `XDG_DATA_DIRS`

- **Symptom:** `widgets::terminal::tests::fish_integration_restores_xdg_dirs_and_yields_single_native_marks`
  fails with `XDG_DATA_DIRS still carries the injection dir: DIRS=<dir> DIRS=/usr/local/share ...`
  even though `CROFT_FISH_XDG_DATA_DIR` was erased (`SI_CLEAN` was printed).
- **Root cause:** fish only treats variable names ending in `PATH` as path
  lists, so the inherited `XDG_DATA_DIRS` is **one** colon-joined string
  element. `FISH_INTEGRATION` looked for `$CROFT_FISH_XDG_DATA_DIR` with an
  element-wise `contains --index`, which missed; the subsequent
  `set --global --export --path XDG_DATA_DIRS $XDG_DATA_DIRS` then split the
  whole string into list elements and kept the injection dir first. (In fish
  4.0.0, `set -S XDG_DATA_DIRS` shows 1 element for `a:b:c`.)
- **Fix:** the restore block in `src/shell_integration.rs` (`FISH_INTEGRATION`)
  splits `$XDG_DATA_DIRS` on `:`, removes croft's dir if present, and re-joins
  the remaining entries with `:` (or erases the variable when empty). This
  works whether the inherited value is one colon-joined string or a path-list
  variable.
- **Blast radius:** every croft-spawned fish pane; the script is rewritten on
  next spawn because `ensure_fish_integration` writes only on content drift.
  Other shells are unaffected.
- **Regression:** run the failing test (fish 4.0.0 installed), or in fish:
  `env XDG_DATA_DIRS='<dir>:/usr/local/share:/usr/share' CROFT_FISH_XDG_DATA_DIR=<dir> fish --no-config -c 'source <croft.fish>; echo $XDG_DATA_DIRS'`
  → `/usr/local/share:/usr/share`.

### Parallel-only flake: navigator reset test

- **Symptom:** in one full run
  `app::tests::agents::new_navigator_conversation_uses_the_effective_local_address_and_respects_the_owner`
  panicked at `src/app/tests/agents.rs:609` (`thinking_popup` not cleared);
  the same test passes when run alone.
- **Status:** not reproduced after the first sighting: the test passes alone,
  in the module-level parallel run (`185 passed`, with `pair::`, `collab::`
  and `session::` tests alongside), and in the second full run. The reset path
  was checked for the usual parallel poisons: `CollabChannel::env_config()` is
  hermetic under `cfg(test)` (`None`), the host lock/history live under the
  test's tempdir, and the only process-env mutators in tests are unrelated
  (`CROFT_RELAY_KEY` under its own lock, `CROFT_TEST_SUBST_VAR`, `PATH`).
  The assertion at `src/app/tests/agents.rs:609` now prints `app.status` so a
  future recurrence names the early return (record/guest/lock/history).

## 2026-12-21: key-ledger blessing rewrites unrelated Shift+Tab and Cmd+E rows

- **Symptom:** while adding `search_word_under_cursor`, blessing
  `every_advertised_chord_does_what_the_ledger_says*` rewrote the eight
  contexts' `shift+backtab` rows to `shift+tab` and added `sel=-` to
  `selection | cmd+e`. Re-running the eight tests without `CROFT_BLESS=1`
  fails only on those rows.
- **Root cause:** the current tree already (de)serializes Shift+Tab as
  `shift+tab` rather than the older `shift+backtab` spelling kept in
  `src/app/tests/golden/key-ledger.txt`, and toggling Vim mode with Cmd+E
  while a selection exists now clears that selection. Both pre-date the
  `search_word_under_cursor` work, which touches neither key spelling nor
  selection clearing.
- **Fix / handling:** kept only the six expected `Command Palette: 437
  commands` → `438 commands` rows in `key-ledger.txt`, reverted the
  unrelated bless churn in that file, and made no production change for
  those rows.
- **Blast radius:** the eight `every_advertised_chord_does_what_the_ledger_says*`
  key-ledger tests fail on this baseline for those pre-existing diffs only;
  the new command count is correct (the failure lists carry no
  `ctrl+shift+p` diff, and `commands.txt` plus `command-palette.txt` pass).
- **Regression:** run
  `cargo test --bin croft -- --test-threads=4 every_advertised_chord_does_what_the_ledger_says`.
  Once the saved ledger catches up with the existing Shift+Tab spelling and
  Cmd+E selection clearing, these tests should pass again.

## 2026-12-22: Explorer j/k + Ctrl+O 与底部面板隐藏按钮的踩坑记录

### `Pane` 未实现 `Debug`，测试不能用 `assert_eq!` 断言焦点

- **现象**：新增 Explorer / 面板测试中的
  `assert_eq!(app.focus, Pane::Editor)` 编译失败：
  `error[E0277]: app::Pane doesn't implement Debug`（5 处）。
- **根因**：`src/app/mod.rs::Pane` 没有实现 `Debug`。
- **修复**：测试改用 `assert!(app.focus == Pane::Editor)`（含带消息形式）；
  未修改生产类型。
- **影响边界**：仅测试代码；任何对 `Pane` 使用 `assert_eq!` 的新测试都会遇到。
- **复现/回归**：把焦点断言写成 `assert_eq!(app.focus, Pane::Editor)` 后运行
  `cargo test --bin croft` 会编译失败；运行
  `cargo test --bin croft -- --test-threads=4 tree_o_activates`（修订前叫
  `tree_ctrl_o`）与 `panel_hide_chevron` 可回归修复后的断言。

### `open_pinned` 的“新固定标签”语义不在 `Editor::pinned`

- **现象**：`tree_ctrl_o_activates_like_enter_and_enter_keeps_its_behavior`
  （后改名 `tree_o_activates_like_enter_and_enter_keeps_its_behavior`）
  在 `assert!(app.editor.pinned, "Ctrl+Enter opens a pinned tab")` 失败。
- **根因**：`EditorTabs::open_pinned_with` 通过 `preview = false` 表示非预览
  （固定）标签；`Editor::pinned` 是独立的 tab 固定标志，不由 `open_pinned`
  设置。
- **修复**：测试改为断言 `!app.editor.preview`（普通 `Enter` 打开时为
  `preview == true`）。
- **影响边界**：仅测试断言；`Ctrl+Enter` 的生产行为不变。
- **复现/回归**：
  `cargo test --bin croft -- --test-threads=4 tree_o_activates`。

### 真实 PTY 测试 Explorer / 底部面板：不要用 `--zen`，且 F6 先经过终端

- **现象**：用 `RealCroftPty` 默认的 `--zen` 启动时 Explorer 与底部面板都不
  绘制；不传 `--zen` 时从编辑器按一次 `F6` 到的是 Terminal（底部面板默认
  可见），随后发送 `j` 会进入 shell（屏幕出现 `/bin/sh: 1: j: not found`）。
- **根因**：`src/cli.rs` 的 `--zen` 是“启动聚焦编辑器并隐藏 Explorer 和
  底部面板”；`cycle_focus` 顺序为 `Editor -> Terminal -> Tree`，Terminal
  可见时需要两次 `F6` 才到 Explorer。
- **修复/预防**：`docs/vim_pty_test.py::RealCroftPty` 新增可选
  `zen: bool = True`（默认保持已有套件行为）；Explorer/面板 PTY 脚本传
  `zen=False`，并用 `wait_contains("EXPLORER ▔")` 确认树焦点后再发送树内
  按键。
- **影响边界**：真实 PTY UI 回归脚本；生产按键路由未改。
- **复现/回归**：`python3 docs/explorer_keyboard_pty_test.py`、
  `python3 docs/bottom_panel_hide_pty_test.py`；若沿用 `--zen` 会找不到
  Explorer 或面板。

### 真实 PTY Vim Suite 6 一次性时序 flake（2026-12-22）

- **现象**：在一次 `python3 docs/vim_pty_test.py` 运行中，Suite 6
  （Marks / `gf` / `Ctrl+^` / splits）失败：`first.txt` 第 2 行实际为
  `line2_mark_MARKw`，下一行为 `ggA_ALT`（期望第 2 行为
  `line2_mark_MARK`、`second.txt` 第 1 行为 `sec1_ALT`）。
- **根因/状态**：同一条命令立即重跑，10/10 套件全部通过。本次代码改动不
  涉及 Vim marks、`gf`、`Ctrl+^` 或文件切换；该次运行的脚本按键 settle
  较短（如 `settle=0.06`），`Ctrl+^` 前后发生按键/文件切换竞态。未修改
  脚本或生产代码。
- **影响边界**：真实 PTY 回归脚本偶发；不影响 Vim 生产行为。
- **复现/回归**：运行 `python3 docs/vim_pty_test.py`；若 Suite 6 失败，
  重跑完整 10 套件确认（本次重跑通过）。

### 真实 PTY 中活动栏齿轮不是 PUA 字形，而是 icon_render fallback `*`

- **现象**：`docs/settings_menu_help_pty_test.py` 等待活动栏齿轮 PUA 字符
  `\u{eb51}`（`ACTIVITY_SETTINGS`）超时；实际屏幕中 sponsor heart 显示为
  `♥`，其下方一行齿轮显示为 `*`。
- **根因**：`src/icon_render.rs::transform_buffer` 在 ratatui 出帧后把 PUA 图标
  token 替换为非 PUA fallback 字符（无图片协议终端或 atlas 未就绪时）：
  `0xEB05 => '♥'`、`0xEB51 => '*'`。`screen_text()` 看到的是 fallback，
  不是 `icons.rs` 的常量字符。
- **修复/预防**：真实 PTY 脚本按 fallback 字符定位活动栏图标：先找 `♥`，再在
  其下方 1～3 行找 `*`；不要等待或匹配 PUA codepoint。
- **影响边界**：所有复用 `RealCroftPty` 的文本屏幕断言；生产渲染不变。
- **复现/回归**：运行 `python3 docs/settings_menu_help_pty_test.py`（通过）。

### PTY 齿轮菜单快捷键提示按 keycap chips 渲染（`Ctrl + K   Ctrl + T`）

- **现象**：按 `Ctrl+K Ctrl+T` / `Ctrl+Shift+P` 精确匹配真实菜单行失败，屏幕
  实际为 `Color Theme    Ctrl + K   Ctrl + T`、`Command Palette    Ctrl + Shift + P`
  （`Help` 行仍是 `F1`）。
- **根因**：`menu_hint` 经 `keymap.chord_for`/`platform_shortcut_for` 返回与 F1 表
  一致的提示；真实主题把修饰键组合按 keycap chips 绘制，每个键之间有空格。
- **修复/预防**：脚本只按行标签查找菜单行（`Color Theme`、`Customize Layout`、
  `Command Palette`、`Help`），并单独断言 `Help` 行含 `F1`；不要断言提示的具体
  空格排版。
- **影响边界**：仅真实 PTY 文本断言；菜单渲染与快捷键提示本身不变。
- **复现/回归**：`python3 docs/settings_menu_help_pty_test.py`。

### SSH 会话下 `clicking_gear_and_sponsor_heart_actions_and_palette_command` 的既有 heart 断言失败

- **现象**：该测试在 sponsor heart 处失败：
  `left: "Running remotely without a browser relay: https://github.com/sponsors/vitali87"`
  vs `right: "Open https://github.com/sponsors/vitali87"`；本次未改动 heart 逻辑。
- **根因**：当前 shell 带有 `SSH_CONNECTION`/`SSH_CLIENT`/`SSH_TTY`，`App::new`
  将会话判为 remote（`session.is_remote == true`），`open_web_url` 走远程分支；
  本地/无 SSH 环境下才走测试 inert 分支并显示 `Open ...`。
- **修复/预防**：在 SSH 会话里运行该测试前清除 SSH 环境变量：
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY -u SSH_AUTH_SOCK cargo test ...`；
  不需要修改生产行为或测试期望。
- **影响边界**：仅测试运行环境；远程会话的用户行为是有意设计。
- **复现/回归**：
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY -u SSH_AUTH_SOCK cargo test --bin croft -- --test-threads=4 clicking_gear_and_sponsor_heart_actions_and_palette_command`
  （通过）。

### `app::tests::keybindings` 并行首跑两个 Cmd+K 状态测试偶发失败

- **现象**：运行 `cargo test --bin croft -- --test-threads=4 app::tests::keybindings` 时，
  `cmd_k_leader_wait_display_modifier_passthrough_and_focus_loss`（状态栏等待文本断言）
  与 `the_cmd_k_status_lines_are_translated` 失败，同批其余 45 项通过。
- **根因/状态**：两个测试单独用 `--test-threads=1` 运行均通过；完整模块用
  `--test-threads=4` 重跑为 **47 passed, 0 failed**。两测试共享渲染/全局
  i18n 测试目录（`with_test_catalog`），并行时与同模块其它测试产生全局状态竞态；
  与本次 Explorer `o` 键改动无关（未触及 Cmd+K、状态栏或 i18n 路径）。未改生产代码。
- **影响边界**：仅该模块并行测试的偶发 flake。
- **复现/回归**：
  `cargo test --bin croft -- --test-threads=1 cmd_k_leader_wait_display_modifier_passthrough_and_focus_loss`
  与 `cargo test --bin croft -- --test-threads=1 the_cmd_k_status_lines_are_translated`；
  或重跑 `cargo test --bin croft -- --test-threads=4 app::tests::keybindings`。

### F1 面板缺少裸 `PageUp` / `PageDown` 条目导致 `widgets::shortcuts` 既有测试失败

- **现象**：`cargo test --bin croft -- --test-threads=4 widgets::shortcuts` 中
  `every_palette_keybinding_hint_is_listed_in_the_shortcuts_panel` 失败：
  `these palette key hints are not on the F1 panel (add a ShortcutEntry): PageUp: PageUp; PageDown: PageDown`。
- **根因**：之前把 `PageUp` / `PageDown` 注册为命令（`command_registry.rs` 中
  hint 为 `PageUp` / `PageDown`），并在 `docs/KEYBINDINGS.md` 已记录；但 F1 面板
  `Editor: text` 分组只有旧写法 `PgUp / PgDn`，检查器按字面 chord 名匹配，未把
  `PgUp` 归一化为 `PageUp`。该失败在 HEAD 即存在，与本次 Explorer `o` 改动无关。
- **修复**：把该 F1 条目的 `keys` 从 `"PgUp / PgDn"` 改为
  `"PageUp / PageDown"`（键位规范化后与 palette hint 一致，`key-ledger` 的广告
  键集合不变，不产生 golden 变化）。
- **影响边界**：仅 F1 面板显示文本；无生产逻辑/键位路由改动。
- **复现/回归**：
  `cargo test --bin croft -- --test-threads=4 widgets::shortcuts`（通过）。

### SSH 会话下 `quick_open_theme_and_scrim_rendering` 的既有 scrim 断言失败

- **现象**：`app::tests::palette::quick_open_theme_and_scrim_rendering` 失败：
  `nothing behind the card gets brighter (18): dimmed " " Rgb(111, 72, 28) / lit " " Rgb(18, 19, 20)`；
  本次改动前该测试逻辑与状态栏渲染未动。
- **根因**：当前 shell 带有 `SSH_CONNECTION`/`SSH_CLIENT`/`SSH_TTY`，`App::new`
  将会话判为 remote 且没有持久化标记，状态栏因此绘制橙底深字的
  `⚠ Persistence off: install dtach` pill；`dim_backdrop` 把深色前景与压暗的
  橙色背景混合后，前景亮度反而升高，触发测试里“卡片外不能变亮”的检查。
  本地/无 SSH 环境没有该 pill，测试通过；与本需求无关。
- **修复/预防**：运行该测试或全量测试前清除 SSH 环境变量：
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test ...`；不改生产行为
  或测试期望。
- **影响边界**：仅测试运行环境。
- **复现/回归**：
  `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY cargo test --bin croft -- app::tests::palette::quick_open_theme_and_scrim_rendering`
  （通过）。
