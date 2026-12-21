# Bug and test-trap log

Cross-cutting traps found while locating, building, testing or running croft.
Each entry records the symptom, root cause, fix, blast radius and how to
reproduce/regress.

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
