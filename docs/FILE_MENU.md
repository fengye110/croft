# File menu and path picker

Status: **implemented**.

Implementation summary:

* `src/app/workbench.rs` adds `ActivityIcon::FileMenu` at slot 0 with the
  codicon `file` glyph, `File` tooltip, Kitty/ iTerm2 image id
  `KITTY_ID_FILE_MENU`, selected state driven by the live menu, and
  `open_file_menu()` building the `Open File…` / `Open Folder…` / `Open Recent`
  submenu / `Exit` rows.
* `src/app/menus.rs` maps `MenuAction::{OpenFileDialog, OpenFolderDialog,
  OpenRecent, ClearRecent, Quit}`.
* `src/recent.rs` owns the recent-workspace store (local folders,
  `.code-workspace` files and SSH workspaces) and label helpers;
  `src/app/recent.rs` owns the submenu rows, reopening and clearing.
* `src/widgets/path_picker.rs` owns `PathPickerMode`, `PathPicker`, rendering,
  hit targets and pure listing/completion helpers; `src/app/path_picker.rs`
  owns the background `jobs::Latest` lister/completer, key/mouse/paste
  handling, polling and workspace switching.
* `src/app/popups.rs` registers `Popup::PathPicker`; `key_input.rs`,
  `editor_input.rs`, `mouse_input.rs`, `frame.rs`, `tick.rs`,
  `inline_images.rs`, `explorer.rs` and `i18n.rs` are wired up.
* Tests: widget unit tests in `src/widgets/path_picker.rs` and app
  integration tests in `src/app/tests/file_menu.rs` (background jobs settled
  through `test_budget::await_spawned`). The key-ledger walker
  (`menu_row_actions` in `src/app/tests/mod.rs`) also includes the File menu's
  `OpenFileDialog`, `OpenFolderDialog`, `OpenRecent`, `ClearRecent` and `Quit`
  rows, so `shortcut_for(MenuAction::Quit) == "⌃Q"` is reached by
  `every_shortcut_the_menus_advertise_is_on_a_walked_menu_row`.

## Goal

Add a **File** icon at the top of the activity bar, directly above the Explorer
icon. Clicking it opens a small menu with these actions:

1. **Open File…** — choose and open a file from any directory on disk.
2. **Open Folder…** — choose a folder and switch the workspace to it.
3. **Open Recent ▸** — a submenu of recently opened folders, `.code-workspace`
   files and SSH workspaces, newest first, with **Reopen Closed Editor** at the
   top and **Clear Recently Opened** at the bottom.
4. **Exit** — end the croft process, exactly as `Ctrl+Q` does.

The menu labels follow croft's existing English UI and go through `i18n::tr`
like the other context-menu rows.

## Interaction

### Activity-bar icon and menu

* A new top slot is inserted above Explorer; the Explorer, Search, Source
  Control, Run and Debug, Remote, Extensions, Testing and CodeQL icons all
  move down by one icon slot.
* The icon is a single-page file glyph (codicon `file`, U+EA7B), distinct from
  the Explorer's stacked-files glyph. Its tooltip reads `File`.
* Clicking the icon opens a `MenuLook::Panel` context menu anchored to the
  icon's right edge (same origin rule as the settings gear). It lists
  `Open File…`, `Open Folder…`, the `Open Recent` submenu, a separator, and
  `Exit` with the `Ctrl+Q` accelerator hint.
* While the menu is open, the File icon renders in its selected/active state.
  Esc, clicking outside, or choosing a row closes the menu.
* Choosing a row closes the menu first, then dispatches its action.

### Shared path picker layout

Both Open File and Open Folder use one centered modal `PathPicker` whose
layout follows the reference dialog:

```
╭─ Open Folder — type a path with auto-complete, or click a folder ─────────────────────╮
│  [🔍 /root/y                                             (×)]                        │
│  Suggestions   3 matches · ↑↓ Ctrl+J/K · Ctrl+F/B page · Tab cycle · Enter complete  │
│    📁 yaoj           ~/yaoj                                                          │
│    📁 .sisyphus      ~/.sisyphus                 ← highlighted                       │
│    📁 .electron-gyp  ~/.electron-gyp                                                 │
│  ─────────────────────────────────────────────────────────────────────               │
│  Current folder  ~  (/root) · click a folder to open it                              │
│    › 📁 .agents   › 📁 .android   › 📁 .bun   › 📁 .cache   ...                      │
│  ─────────────────────────────────────────────────────────────────────               │
│  ↑↓ Ctrl+J/K choose · Ctrl+F/B page · Tab · Enter · Esc                              │
│                                          [ Cancel ]  [ Select Folder ]               │
╰────────────────────────────────────────────────────────────────────────────────────────╯
```

* **Manual input with auto-complete.** The top field is editable and keeps
  the caret. Typing expands `~/…`, absolute paths and paths relative to the
  picker's current directory, then matches entries underneath: prefix/exact
  matches first, then fuzzy/substring matches (case-insensitive). Hidden
  entries are included like the Explorer tree.
* **Multiple matches are listed.** When the input has matches, a
  `Suggestions` section appears directly under the field, showing icon + name
  + `~/…`-collapsed path for each candidate. Suggestions are completion
  candidates: ↑/↓ or `Ctrl+J`/`Ctrl+K` moves the highlight, `Ctrl+F`/`Ctrl+B`
  pages the list down/up with the new page's first selectable row at the top
  (a section header above its first row travels with it), and **Tab /
  Shift+Tab navigates the suggestion list while filling the newly selected
  candidate's path into the input**
  (directories with a trailing `/`) on every press. The first Tab fills the
  currently highlighted candidate without skipping it; once that candidate's
  path is in the input, further Tab / Shift+Tab presses advance / retreat
  through the candidates (wrapping at both ends). The suggestion list stays
  in place while Tab walks it, so Tab can keep updating the input to the next
  candidate. A mouse click or Enter on an incomplete suggestion fills that
  path into the input (a directory gets a trailing `/`) without switching the
  picker's current folder or opening the entry. **Enter confirms a complete
  directory path ending in `/`** (bare `/` included) that the user typed or
  accepted with Enter/click; a file suggestion whose full path is already in
  the input opens that file on Enter. A directory path **just filled by Tab**
  and ending in `/` is the exception: Enter browses into it (its children
  become the current folder) instead of immediately closing the picker or
  switching the workspace, so the `Enter complete` hint never re-roots the
  workspace by surprise; edit the input or use `Ctrl+Enter` / the primary
  button to confirm it. Multiple matches stay listed so the user can pick
  between them; edit or confirm any completed path with `Ctrl+Enter` / the
  primary button too.
* **Current folder stays browsable.** A separator and `Current folder` listing
  stay below the suggestions. The first row of that listing is `..`, which
  goes to the parent directory when activated (it is omitted at a filesystem
  root); `Backspace` on an empty input does the same. **`..` is never the
  default selection:** the default highlight goes to the first non-`..` entry
  (or to the first suggestion when suggestions exist, and also falls back to
  the first non-`..` entry when a query matches nothing). `..` stays reachable
  with ↑ from that first row or a click. Empty input hides the suggestions
  and shows only the directory listing. Enter or a click on a `Current folder`
  row enters the directory (or opens the file in Open File mode).
* **Mouse support is retained everywhere.** Click a suggestion to complete it
  into the input, click a `Current folder` directory/file row to enter/open
  it, click the `×` hit target to clear the input, click `Cancel` to dismiss,
  or click the primary button (`Open File` / `Select Folder`) to confirm.
  Wheel scrolling works over either list. Keyboard has a parallel path: ↑/↓
  or `Ctrl+J`/`Ctrl+K` moves the highlight through suggestions and folder
  rows, `Ctrl+F`/`Ctrl+B` pages down/up to the new page's first selectable
  row (section headers stay with their first row), `PageUp`/`PageDown` keep
  their fixed 10-row step, Tab / Shift+Tab cycles only the suggestion
  highlight, Enter completes a suggestion or
  activates a current-folder row, Left/Right and Home/End move the input
  caret, Backspace/Delete edit the input, `Ctrl+Enter` confirms the
  input/current folder, and Esc or clicking outside cancels. A long input
  scrolls horizontally to keep the caret in view (`…` marks hidden text on
  the left); rows show their icon/name first and only draw the path trail
  when the remaining cell width allows it, measured in terminal display
  cells so CJK names and paths stay aligned.
* **Errors keep the picker open.** Missing/unreadable paths or a path that
  vanished between listing and activation show a notice in the dialog; the
  user can keep typing or browsing.

### Open File… picker

* Opens at the workspace root.
* Suggestions include both directories and files. The current folder listing
  sorts directories before files (both case-insensitive by name).
* Enter or a single click on a `Current folder` directory enters it (`..`,
  listed first, goes to the parent folder); Enter or a single click on a
  `Current folder` file opens it in a pinned tab and focuses the editor.
  Files outside the workspace are allowed (existing editor flow handles
  out-of-workspace tabs).
* Enter or a single click on an incomplete **suggestion** completes its path
  into the input (directories get a trailing `/`); the picker stays on its
  current folder and continues browsing from that completed path. Tab /
  Shift+Tab navigates the suggestions and fills each newly selected path into
  the input as it moves. Enter on an input ending in `/` (including bare `/`)
  confirms that directory (entering it in Open File); Enter on a file
  suggestion whose full path is already in the input opens the file.
* The primary **Open File** button and `Ctrl+Enter` open the path typed in the
  input when it resolves to an existing file (or enter it when it is a
  directory); with an empty input they activate the highlighted current-folder
  entry. A non-empty path that does not resolve reports a notice and keeps the
  picker open.
* Backspace on an empty input goes to the parent directory.

### Open Folder… picker

* Opens at the workspace root; suggestions and the current folder listing
  contain directories only.
* Enter or a single click on an incomplete suggestion completes that
  directory's path into the input; Tab / Shift+Tab navigates suggestions and
  fills each newly selected directory path into the input. Enter on a path
  ending in `/` (including `/`) confirms it as the chosen folder. Enter or a
  single click on a `Current folder` row enters that directory to browse it
  (`..`, listed first, goes to the parent folder and is never the default
  highlight). Backspace on an empty input goes to the parent directory too.
* The primary **Select Folder** button (mouse) and `Ctrl+Enter` choose the
  folder: if the input names an existing directory it selects that path;
  empty input chooses the current directory; an input that does not exist or
  names a file keeps the picker open with a notice (`No such folder…` /
  `Not a folder…`) and never falls back to silently switching to the current
  directory. The chosen path is canonicalized and passed to
  `change_workspace_root`, matching the existing Jump / Make Root behaviour
  (open tabs are not closed; watchers/LSP/git/search rebind).
* A directory path just filled by Tab ends with `/`; Enter there browses into
  that directory (showing its subfolders) instead of choosing it and closing
  the picker, so Tab then Enter cannot switch the workspace by accident. Use
  `Ctrl+Enter` or the **Select Folder** button to choose it after browsing.
* Choosing the workspace's current primary root is a no-op with a status
  message. Otherwise the picker closes first, then the workspace switches.

### Open Recent

The File menu carries a `MenuEntry::Submenu` labelled `Open Recent` directly
after `Open Folder…`. Its children always start with **Reopen Closed Editor**
(the existing `ReopenClosedEditor` command, showing its platform chord) and a
separator. When the store has entries, they follow newest first, then a
separator and **Clear Recently Opened**. When the store is empty, a
non-selectable `No Recent Workspaces` header takes the list's place (and the
Clear row is omitted). The submenu uses the existing panel submenu mechanics:
`Right`/`Enter` or a click opens it, `Left`/`Esc` backs out, `↑`/`↓`,
`Home`/`End`, `PgUp`/`PgDn` and the wheel move or scroll its rows, and a click
or `Enter` runs the highlighted row.

**What is stored.** Only workspaces are recorded — never individual files
opened through `Open File…`, the Explorer, Quick Open, search or language
navigation:

* a local workspace folder (`Folder`, the primary root);
* a `.code-workspace` file (`WorkspaceFile`), reopened by parsing its folder
  list so multi-root workspaces come back exactly;
* an SSH workspace (`Ssh { host, path? }`), launched through the existing
  remote flow. An empty remote path (`Some("")`) is stored as `None` so it
  dedupes with a launch that omitted the path.

The store is `~/.config/croft/recent.json` (XDG config dir; in test builds
`crate::recent::store_path()` resolves inside the test process's isolated
`paths::config_dir()`, overridable through `App::recent_path`). Entries carry
Unix milliseconds; opening the same target again removes the old row, inserts
it at the top with the new timestamp, and sorting keeps the list newest first.
At most 30 rows are kept. Reads load the file fresh whenever the File menu
opens, so another croft window's opens show up too. Writes hold a sibling
`.lock` file (`recent.lock`, the same `<store>.with_extension("lock")` model as
the other stores) and use the project's owner-only atomic writer; a store that
exists but cannot be parsed, or whose `version` is newer than the supported
schema, is never overwritten by a record or clear (and reads as empty).

**Labels.** Local folders and `.code-workspace` files collapse the home
directory prefix to `~` (the home directory itself is just `~`). SSH rows show
their remote path followed by ` [SSH: host]` (or just `[SSH: host]` when the
launch named no path). Labels are clipped in the middle with `…` to a
terminal-dependent cell budget so a long path never covers the parent menu or
terminal; the basename and the SSH suffix stay visible when there is room,
measured in terminal display cells (CJK safe). The menu width calculation uses
display cells too.

**Recording points.**

* Launching croft records the startup workspace: `croft [folder]` and
  `croft [file]` record their workspace folder, while
  `croft x.code-workspace` records the workspace file.
* Every in-app workspace change records the new workspace at the end of
  `change_workspace_root`: `Open Folder…`, `Make Root`, zoxide jump, opening a
  repository, and so on. `.code-workspace` opens record the file once instead
  of adding a duplicate primary-folder row.
  `change_workspace_root_without_terminal_sync` (the guided tour's scratch
  workspace) records nothing.
* `croft remote <host> [path]` records the SSH target in the CLI branch, and
  the in-app remote flow records it when the terminal actually hands off to
  the remote croft (after the unsaved-changes guard has passed).
* Single-file opens never record anything.

**Choosing a row.**

* `Folder`: the path must still be a directory. The current primary root is a
  no-op that promotes the row and sets the usual `Already in …` status;
  otherwise `change_workspace_root` re-roots (restoring that primary's
  workspace folders from `workspace_folders.json`). A missing path reports
  `Recent folder no longer exists`; a path that exists but is not a folder
  reports `Recent path is not a folder`.
* `WorkspaceFile`: the file must still parse; `open_workspace_file` re-roots to
  its first folder and installs its exact folder set. A missing primary or a
  parse error sets the existing status message and changes nothing. A target
  that exists but is not a file reports `Recent workspace path is not a file`.
* `Ssh`: `request_remote_launch` starts the existing connect/install flow
  through `guard_unsaved`, so unsaved edits prompt before leaving.
* A missing folder or workspace file reports a status line and leaves the
  current workspace alone.
* **Reopen Closed Editor** calls the existing `reopen_closed_tab` command;
  with nothing closed it keeps its `No closed tabs to reopen` status. The row
  is not greyed out (the menu layer has no disabled-row state yet).
* **Clear Recently Opened** empties the store (reporting a status line on
  success or failure) and the next File-menu open shows the empty header.

### Exit

The menu row dispatches `MenuAction::Quit`, which calls
`guard_unsaved(UnsavedExit::Quit)` — the same path as the `Ctrl+Q` handler.
A dirty buffer raises the existing unsaved-changes prompt; a clean exit clears
the hot-exit backup and sets `quit = true` as before.

## Implementation notes and pitfalls

* **Footer hint truncation (found during live launch):** the footer repeated
  the picker's current directory before the key hints, so at 140 columns the
  cwd text used up the row and cut off `Tab complete · Esc cancel`. The
  `Current folder` header already names the cwd, so the footer now carries
  only the compact navigation hints `↑↓ Ctrl+J/K choose · Ctrl+F/B page ·
  Tab · Enter · Esc` (the `Suggestions` header keeps `Tab cycle · Enter
  complete`).
* **Suggestions Enter is completion only:** pressing Enter on a
  `Suggestions` row used to enter the directory or open the file immediately.
  That made typing `/root/.config` and pressing Enter change the picker's
  current folder to `~/.config` instead of completing the path. Enter (and
  Tab / mouse click) on a suggestion now only writes the selected path into
  the input (directories with a trailing `/`) and refreshes the suggestion
  list; directory navigation/opening remains on `Current folder` rows, and
  opening/confirming the completed path is `Ctrl+Enter` or the primary button.
* **`..` parent row:** going back up had no visible target in the listing
  (only `Backspace` on an empty input). The folder listing now puts a
  synthetic `PathEntry { name: "..", path: cwd.parent(), is_dir: true }` at
  index 0 whenever the cwd has a parent, added when the background listing
  answer lands in `poll_path_picker`. Clicking or pressing Enter on it enters
  the parent folder. It is **not** the default selection: `PathPicker::
  default_row()` selects the first suggestion when there are matches and
  otherwise the first non-`..` current-folder entry, so the default highlight
  lands on a real entry (`images` in the bug report) instead of `..`; when the
  folder holds only `..`, that row remains selected.
* **Tab navigates suggestions and fills the input:** Tab used to complete the
  highlighted path like Enter. It now cycles the `Suggestions` highlight
  (Shift+Tab / BackTab walks backwards, wrapping at both ends) and writes the
  newly selected candidate's path into the input on every press, leaving the
  suggestion list in place so repeated Tab presses keep walking it. Enter
  still completes an incomplete suggestion; a trailing `/` (bare `/`
  included) confirms the directory immediately; a file suggestion whose full
  path is already in the input opens the file. Arrow keys still walk through
  both suggestions and current-folder rows.
* **`/` confirms on Enter:** typing `/` (or any directory path ending in `/`)
  makes Enter confirm that directory (`confirm_path_picker_primary`) instead
  of completing the first child suggestion. Open File enters the directory;
  Open Folder chooses it. A typed path that does not exist with the primary
  action now reports "No such file or folder" instead of silently activating
  the default current-folder row.
* **Scroll position at a section boundary:** moving the selection up to the
  first row of `Suggestions` or `Current folder` pinned it directly under the
  top fold, hiding the section header. `sync_scroll_for_display` now pulls the
  scroll one row up when the previous display row is a header or separator.
* **Widget unit-test expectations:** directory entries sort before files,
  both case-insensitively (`sort_entries`), so `Zeta` sorts before `zeta.txt`
  and `complete_path` returns `["proj", "work"]` for the `~` fixture. The
  initial expectations in the new tests were wrong, not the helpers.
* **Dead-code cleanup:** the unused `clear_notice` helper was removed so
  `cargo check --tests` stays warning-free. `move_cursor_home` /
  `move_cursor_end` were removed in the first pass while Home/End jumped the
  list; they are back and used now that Home/End move the input caret.
* **Live launch in tmux:** the tmux terminal has no inline-image protocol, so
  croft shows its "UNSUPPORTED TERMINAL" notice (dismiss with `D`); the
  activity-bar glyphs still work as text and the File menu/picker can be
  driven with raw SGR mouse sequences sent through `tmux send-keys -l`.
* **Review fixes (Open Folder errors, scrolling, row layout, selection, race,
  Tab/Enter, themes, cleanup):**
  * *Open Folder invalid input:* `confirm_path_picker_primary` used to
    `unwrap_or_else` the current `cwd` whenever the typed path did not expand
    to a directory, closing the picker and switching (or reporting `Already
    in …`) for a missing path or a plain file. Non-empty input now reports a
    notice (`No such folder…` / `Not a folder…`) and returns; only an empty
    input falls back to `picker.cwd`. Regression:
    `open_folder_picker_missing_or_file_path_reports_notice`.
  * *Input horizontal scrolling:* the input row now measures the caret in
    terminal cells with `input_prompt::field_scroll` and shows the visible
    slice anchored on the caret, with a leading `…` when text before it is
    hidden. Regression: `long_path_input_scrolls_to_keep_caret_visible`.
  * *Row layout and wide characters:* both the name and the right-aligned
    trail are measured with `UnicodeWidthStr::width`. The left icon + name is
    kept whole whenever the row is wide enough; the trail only takes the
    remaining width after a two-cell gap (and is clipped to it) instead of
    starving the name down to one cell. Button widths are measured in cells
    too. Regression: `long_trail_does_not_starve_the_name_and_wide_chars_align`.
  * *Clearing via Backspace:* `after_edit` dropped selection to row 0 even
    when the edit emptied the query, highlighting `..`. It now uses
    `default_row()`, and the empty-query refresh branch resets selection the
    same way. Regression: `backspace_to_empty_skips_parent_row`.
  * *Folder switch stale entries:* entering another directory clears
    `entries`/`selected`/`scroll` before the background lister answers, so the
    list shows `Listing…` instead of stale clickable rows from the old folder.
    Regression: `switching_folders_clears_stale_entries_before_listing`.
  * *Tab semantics:* the first Tab now fills the currently highlighted
    suggestion (keeping its highlight) and subsequent Tabs advance/retreat
    and wrap, matching the single-candidate case. `PathPicker::tab_completed`
    records that the input text came from Tab; Enter on a Tab-filled trailing
    `/` path browses into that directory rather than confirming/closing it
    (Open Folder no longer re-roots on Tab then Enter). Any manual edit (or
    `set_query` / `clear_query`) clears the flag, and `Ctrl+Enter`/the primary
    button still confirms directly. Regression:
    `enter_after_tab_completed_folder_browses_instead_of_switching_workspace`
    and the widget `default_selection_skips_parent_row_and_tab_cycles_suggestions`.
  * *Themes and caret keys:* `Color::White` now goes through
    `theme.ui(Color::White)` for selected rows and the primary button; a
    `surfaces` theme (Croft Loch) uses its `Tones` inks and
    `surface::paint_selected_row` band/accent bar instead of the boxed navy
    selection. Home/End move the input caret (matching ZoxideJump and
    BranchPicker) instead of jumping the list. Regression: widget
    `light_and_surfaces_themes_keep_selected_row_contrast` and app
    `path_picker_home_end_move_input_caret`.
  * *Cleanup:* unreachable `primary` parameters/branches in
    `activate_path_picker_typed` / `activate_expanded_path` were removed;
    `pop_char`/`delete_char`/`push_str` now report whether the text changed so
    no-op Backspace/Delete/empty paste stops clearing and re-running
    completion; `complete_path` returns empty (not `exact`) when cancelled by
    `unwanted`, reuses one lowercased name for ranking/sorting and dedupes an
    exact entry that resolves to a case-folded sibling via `same_entry`
    (canonical path equality when the folded names match); `sort_entries` uses
    `sort_by_cached_key`. Titles, primary labels and Cancel are passed through
    `i18n::tr` and `File`, `Cancel`, `Select Folder` were added to
    `i18n::TRANSLATABLE`. Golden snapshots were re-blessed for the shifted
    activity bar.
  * *Remaining doc fixes:* the stray duplicate `## Goal` heading and the
    stale footer-hint quote were fixed.
* **Existing popup-picture test and `~/.ssh/config`:** running the popup
  suite on a machine whose `~/.ssh/config` lists hosts fails
  `every_picture_waits_for_every_popup` on its untouched baseline `[false,
  false, false, true]` assertion because `RemotePanel::new` discovers those
  hosts, so the SSH empty-state illustration is not expected to be showing.
  This is unrelated to the PathPicker (the test needs an isolated `HOME`).
  Pitfall: changing `HOME` for the `cargo test` process also changes Cargo's
  default `CARGO_HOME`, which makes Cargo re-download the registry and
  recompile every dependency (it ran for minutes and looked like a hang).
  Keep `CARGO_HOME` pointing at the real cargo home (or isolate only the test
  binary's `HOME`), never launch `cargo` under an empty `HOME`. Reproduce:
  `HOME=<empty-dir> cargo test ...`; regression: keep the real `CARGO_HOME`
  when isolating config and verify `cargo test` reuses its cache.

## Implementation plan

### Activity bar and menu

* `src/app/workbench.rs`
  * Add `ActivityIcon::FileMenu` as the first entry in `ActivityIcon::ALL`;
    `view()` returns `None`; `slot()` returns `Some(0)` and every old view slot
    shifts by one; label `File`; `picture()` uses the new SVG and
    `KITTY_ID_FILE_MENU`; `glyph()` uses `icons::ACTIVITY_FILE`; no badge.
  * `activity_icon_selected()` reports the File icon active while the File
    menu is open (detected from the live `ContextMenu` actions, like the gear
    menu's `settings_menu_active`).
  * Add `open_file_menu()` constructing the menu with `MenuEntry::item` rows,
    the `Open Recent` `MenuEntry::Submenu`, and a separator, marking activity
    overlays dirty.
* `src/app/mouse_input.rs`: activity-bar click dispatch for
  `ActivityIcon::FileMenu`.
* `src/icons.rs`: `ACTIVITY_FILE` glyph constant.
* `src/iterm2_inline.rs` + `assets/icons/file.svg`: source SVG and stable
  Kitty image id (next free `KITTY_ID_BASE` slot, +31).
* `src/app/mod.rs` + `src/app/menus.rs`: new `MenuAction::{OpenFileDialog,
  OpenFolderDialog, OpenRecent, ClearRecent, Quit}`; `shortcut_for` arms
  (`None`, `None`, `None`, `None`, `⌃Q`); `dispatch_menu_action` arms
  (`open_path_picker`, `open_path_picker`, `open_recent_target`,
  `clear_recent_workspaces`, `guard_unsaved(UnsavedExit::Quit)`).
* `src/i18n.rs`: add `Open File…`, `Open Folder…`, `Open Recent`,
  `Reopen Closed Editor`, `No Recent Workspaces`, `Clear Recently Opened`,
  `Exit` to `TRANSLATABLE` (and optionally the German/Spanish catalogs).
* `docs/LAYOUT.md`, `docs/KEYBINDINGS.md`, `docs/ARCHITECTURE.md`: document
  the icon, menu, recent store and picker, and the new modules.

### Recent workspaces

* New `src/recent.rs`: `RecentTarget` (`Folder`, `WorkspaceFile`, `Ssh`),
  `RecentEntry`, store path (`~/.config/croft/recent.json`), checked
  load/normalize (newest first, dedupe, cap 30), `record_at`/`record`, `clear`,
  `label`/`label_within` (home collapse, `[SSH: host]` suffix, display-cell
  clipping), sibling lock + atomic owner-only write.
* New `src/app/recent.rs`: `recent_submenu_items`, `open_recent_target`,
  `clear_recent_workspaces`, `note_recent`, `note_workspace_recent`, plus
  `App::recent_path` and one-shot `pending_recent_workspace_file`.
* `src/app/mod.rs`: `MenuAction::{OpenRecent(RecentTarget), ClearRecent}`;
  `App` fields and init; new module registration; `run`/`run_with_recent`
  startup recording and remote-handoff recording.
* `src/app/workbench.rs`: put the `Open Recent` submenu after `Open Folder…`.
* `src/app/explorer.rs`: record at the end of `change_workspace_root_inner`
  (unless `without_terminal_sync`); `open_workspace_file` marks the workspace
  file so only that row is recorded.
* `src/cli/run.rs` + `src/cli/workspace.rs`: detect a `.code-workspace` launch
  argument, pass its target to `run_with_recent`, and record CLI
  `croft remote` launches.
* `src/session_cli.rs`/other `app::run` callers use the folder-recording `run`.
* `src/main.rs`: register `mod recent;`.
* `src/app/menus.rs`: `menu_entry_width` measures labels in display cells;
  `shortcut_for` returns `None` for the two new actions.
* `src/app/tests/file_menu.rs`: recent-submenu ordering, labels, reopen,
  clear, empty state, SSH guard and missing-target cases; update existing File
  menu expectations; `src/app/tests/mod.rs::menu_row_actions` walks the new
  actions if they ever gain hints.

### PathPicker widget

* New `src/widgets/path_picker.rs` (pure widget; app layer owns I/O jobs).
  * `PathPickerMode { OpenFile, OpenFolder }`, `PathPicker` state: mode,
    cwd, editable input/cursor, suggestions list (name, path, is_dir),
    current-folder entries, selected row/scroll, last rect/caret, input clear
    hit target, footer `Cancel` and primary button rects, notice/loading.
  * Unified selectable-row model: suggestion rows first (when input is
    non-empty), then current-folder rows (`Use this folder` synthetic row is
    gone in favour of the visible primary button / `Ctrl+Enter`). Selection
    stays consistent when suggestions appear or disappear.
  * Input editing helpers reuse `picker_query`; clear (`×`) resets the input.
  * Completion + directory listings run off the UI thread through
    `jobs::Latest` (same pattern as the zoxide path lister), polled from
    `tick_timers_and_installs`; stale answers are dropped, and closing the
    picker forgets pending jobs.
  * Rendering mirrors existing pickers: theme colors/frame helpers, title,
    input field with caret and `×`, `Suggestions` header + rows,
    separator, `Current folder` header + rows, footer hint line and
    `Cancel` / primary button. Mouse hit-testing records the button rows and
    uses the same row mapping for clicks.
* App integration:
  * `src/app/path_picker.rs` (new): open/close, key handling (Esc, Up/Down,
    PageUp/PageDown, Home/End, Left/Right caret, Backspace/Delete, Tab,
    Enter, Ctrl+Enter, path expansion), mouse handling (suggestions, rows,
    buttons, clear, wheel, click outside), paste handling, polling and
    applying the selected row (enter dir / open file / choose folder).
  * `src/app/popups.rs`: `Popup::PathPicker` (is_open, handles_mouse).
  * `src/app/key_input.rs`: route keys to `handle_path_picker_key` while open
    (before global shortcuts, like the other modals).
  * `src/app/editor_input.rs`: bracketed paste goes into the picker input.
  * `src/app/mouse_input.rs`: modal mouse routing through `picker_rows` +
    `answer_mouse`, with click-outside-to-close and button/clear hit tests.
  * `src/app/frame.rs`: overlay render call, `has_any_overlay_to_render`,
    and an `a11y_snapshot` branch.
  * `src/app/tick.rs`: poll the picker's background completion/listing jobs.
  * `src/app/inline_images.rs`: include the picker rect in the activity-icon
    occluder list.
  * `src/app/mod.rs`: `App::path_picker: Option<PathPicker>` and init.
  * `src/widgets/mod.rs`: register `path_picker`.
  * `src/widgets/picker_rows.rs`: `impl PickerRows for PathPicker`.

## Edge cases and risks

* **Unsaved work on Exit** must never bypass the prompt; always go through
  `guard_unsaved`.
* **Recent store concurrency/corruption:** two croft windows record at the
  same time; the sibling lock serializes the read-modify-write and the atomic
  writer prevents torn files. A store that exists but cannot be parsed or has
  a newer `version` is returned as an empty list for reading, but recording
  and clearing refuse to overwrite it. Recording failures are best-effort and
  never block a workspace open; an explicit Clear reports its error in the
  status line.
* **Recent menu width:** long paths would make a submenu wider than the
  screen and cover its parent. `label_cells_for_terminal` caps labels from
  the terminal width (clamped 20–64 cells); `label_within` clips paths in the
  middle, preserving the basename and SSH suffix when they fit, with all
  widths measured by `UnicodeWidthStr`/`UnicodeWidthChar` so CJK folder names
  align. `menu_entry_width` uses display widths for labels.
* **Time ordering:** timestamps are wall-clock Unix milliseconds; equal
  timestamps keep the newly inserted row first (stable sort), and a clamped
  clock can put a newly opened entry below a future-dated row — the store
  still sorts strictly by timestamp as specified.
* **Single-file opens:** Open File…, Explorer, Quick Open and language jumps
  do not record; a `croft some-file` launch records its workspace folder (the
  only thing croft opens), not the file.
* **`.code-workspace` launches:** the CLI detects the source file before
  resolution so the row is a `WorkspaceFile`, not the primary folder;
  `open_workspace_file` marks its pending target before re-rooting so only one
  row is written.
* **Remote rows:** selecting an SSH row goes through `request_remote_launch`
  (and thus `guard_unsaved`); the row is recorded only when the handoff
  actually starts (or before the blocking CLI launch). A failed/stale host is
  retried by the existing remote flow and its status/dialog handles errors.
  WSL is not a separate croft remote concept (croft running in WSL is local),
  so no `[WSL: …]` tag is fabricated; dev containers are not recorded.
* **Empty/corrupt/huge lists:** an empty or unreadable store shows the
  non-selectable `No Recent Workspaces` header; a 30-row list is taller than
  short terminals and relies on the existing submenu scrolling. The store is
  capped at 30 on every load and write.
* **No-op reopen:** clicking the current workspace folder promotes it and
  shows `Already in …` without re-rooting or restarting anything.
* **Tour / scratch:** `start_demo` changes roots through
  `change_workspace_root_without_terminal_sync`, so the tour never pollutes
  recent workspaces.
* **Short terminals / shifted slots**: inserting a view slot moves every icon
  down two rows; the bottom sponsor/gear drop earlier on short bars. Existing
  activity-bar layout tests must be updated to the new expected coordinates.
* **Slow or huge directories / completion**: directory listing, path
  completion and fuzzy matching of large folders never run on the UI thread;
  a stale result cannot overwrite a newer query, and closing the picker
  cancels pending work. Suggestions and folder rows scroll with selection.
* **Many completion matches**: candidates are capped/scrollable; prefix/exact
  matches sort before fuzzy matches; empty input hides the suggestions.
* **Non-UTF-8 names, symlinks, permission errors, vanished paths**: display
  lossily but act on the original `PathBuf`; symlinked directories are
  browsable; failures set the picker notice and leave it open.
* **Relative paths**: resolved against the picker's current directory, not
  the workspace root; `~` uses `$HOME`; `..` resolves through symlinks the
  same way the zoxide jump test does.
* **Workspace re-root**: canonicalize the chosen folder; no-op if it is the
  current primary root; otherwise let `change_workspace_root` do its existing
  rebind work; close the picker and its jobs first.
* **Overlay/picture interaction**: `Popup::PathPicker` holds pictures back and
  suppresses activity-bar images it overlaps; `popup_clear` is requested on
  open/close like other modals.
* **i18n scan**: the repository test scans `MenuEntry::item("…")` and
  `(String::from("…"), MenuAction::…)` literals; new menu labels must be added
  to `i18n::TRANSLATABLE` or the locale-template test fails.
* **Table-driven tests**: new `Popup` and `ActivityIcon` variants require
  updating exhaustive matches and table lists in tests (`app/tests/layout.rs`,
  `app/tests/popups.rs`, `app/tests/tick.rs`, keybinding shortcut test).

## Verification plan

* Widget unit tests (`src/widgets/path_picker.rs`): sorting (dirs first,
  case-insensitive), filtering and completion ranking (prefix first, fuzzy
  matches listed), row model for both modes with suggestions on/off, row and
  button hit-test mapping, path expansion (`~`, relative, `..`), scrolling
  and selection bounds, clear button behavior.
* App integration tests (new test module under `src/app/tests/`):
  * Clicking the File activity icon opens the menu with the Open Recent
    submenu; Esc closes it; activity icon reports selected while open.
  * `MenuAction::OpenFileDialog` opens the picker; typing a path shows
    multiple suggestions; Tab / Shift+Tab fills the highlighted suggestion and
    then cycles/wraps the suggestion list, putting each newly selected path
    into the input; a Tab-filled directory path opens for browsing on Enter
    (never re-roots the workspace), while a user-typed trailing `/` confirms;
    ↑/↓ + Enter or mouse click completes the selected suggestion's path into
    the input without changing the current folder; `Ctrl+Enter` / `Open File`
    opens the completed file outside the workspace in a pinned tab and focuses
    the editor; a `Current folder` directory row navigates; default selection
    skips `..`; `Cancel` / Esc cancels.
  * `MenuAction::OpenFolderDialog` opens the folder picker; typing a path
    shows directory suggestions; choosing a folder re-roots the workspace
    (canonical primary root updated); `Select Folder` / `Ctrl+Enter` selects
    the typed/current directory; selecting the current workspace is a no-op.
  * `MenuAction::Quit` with a clean workspace sets `quit`; with a dirty buffer
    opens the unsaved prompt and does not quit until answered.
  * Keyboard and mouse paths (suggestion click, row click, wheel, clear
    button, footer buttons, click outside, bracketed paste); async
    completion/listing poll and discard of stale answers.
* Recent-workspace tests:
  * `src/recent.rs`: missing/empty store, malformed store is read as empty and
    refused on write, a future store `version` is read as empty and refused on
    write/clear, newest-first ordering with injected timestamps,
    dedupe/promotion on re-record (including SSH `Some("")` normalizing to
    `None`), 30-row cap, clear, home collapse for local and workspace-file
    paths, SSH with/without path, middle clipping keeping basename + SSH
    suffix, CJK width safety.
  * App tests in `src/app/tests/file_menu.rs`: File menu exposes the
    `Open Recent` submenu with `Reopen Closed Editor`, an empty header when
    empty, rows newest first otherwise, and a Clear row only when populated;
    keyboard and mouse opening of the submenu; choosing a folder re-roots and
    promotes the row; current root promotes with `Already in …`; a
    `.code-workspace` row restores its exact folder set and records one
    `WorkspaceFile` row; a missing target leaves the root unchanged with a
    status notice; Clear empties the store; an SSH row with a dirty buffer
    routes to `pending_unsaved = RemoteLaunch`; Reopen Closed Editor calls
    the existing reopen path. Tests point `App::recent_path` at a temp file
    so parallel suite runs never share the store.
  * CLI/helper tests: `.code-workspace` launch argument detection and label
    clipping budget; startup recording helpers; `App::run_with_recent`
    signature wiring.
  * Update existing expectations: the File menu now has five entries
    (`Open File…`, `Open Folder…`, `Open Recent ▸`, separator, `Exit`);
    `menu_row_actions` and the i18n/locale-template source scan see the new
    labels; check golden snapshots if any open-menu frame changes.
  * Review-fix regressions: `change_workspace_root` records the new primary
    folder once, while the tour's `without_terminal_sync` scratch re-root
    records nothing (`recent_records_re_roots_but_not_the_tour_scratch_workspace`).
* Review-fix regressions: Open Folder missing/file paths show notices and stay
  open; Backspace clearing to an empty query skips `..`; long input scrolls
  horizontally; long path trails keep the name visible and wide CJK paths
  align; switching folders clears stale rows while `Listing…`; first Tab fills
  the highlighted candidate; Tab-filled directory + Enter browses instead of
  re-rooting the workspace; Home/End move the input caret; no-op edits don't
  refresh completion; light and `surfaces` themes colour selected rows and
  the primary button.
* Update existing table tests: `activity_bar_icon_order_hit_testing_and_labels`
  and activity-image tag map, popup tables, tick call-order list, menu shortcut
  expectations, locale template scan, and re-bless the golden snapshots whose
  activity bar moved down by the new File icon (`CROFT_BLESS=1 cargo test
  --bin croft -- app::tests::golden`).
* Manual check: kitty/iTerm2 image icons and glyph-fallback terminals, a short
  terminal, typing `/root/y` shows multiple folder suggestions, manually typed
  missing paths, clicking suggestion/folder/file/buttons with the mouse,
  opening a file outside the workspace, switching workspace from a dirty tab
  (tabs stay open), Exit with unsaved changes, `Ctrl+Q` parity.
* Commands (run with real-time output and saved logs, e.g.
  `script -qefc 'cargo test <filter>' test.log`):
  `cargo test recent`, `cargo test file_menu`, `cargo test path_picker`,
  `cargo test activity_bar`, `cargo test menu_actions`, `cargo test popups`,
  `cargo test locale_template`, `cargo test key_ledger`, then `cargo test` /
  `cargo clippy --all-targets`. The baseline `locale_template` /
  `menus::editor_context_menu_clipboard_and_palette_actions` (`Find in Files`)
  and key-ledger (`shift+backtab` vs `shift+tab`) gaps found while landing
  Open Recent were fixed in the follow-up review pass; see `docs/bug.md`
  (2026-12-22).
