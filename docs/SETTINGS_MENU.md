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

The menu is anchored to the gear's right edge, opens upward when there is not
enough room below, and marks the gear active while open (existing behaviour).
Choosing any row closes the menu before dispatching its action.

## Implementation

* `src/app/workbench.rs::open_settings_menu`: appends
  `(String::from("Command Palette"), MenuAction::ShowCommandPalette)` to the
  `ContextMenu::flat` rows. No new `MenuAction` is needed.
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
