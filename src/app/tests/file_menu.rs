//! The File activity icon, its menu, the Open File / Open Folder path picker,
//! the Open Recent submenu and the unsaved-guarded Exit row.

use super::*;
use crate::recent::RecentTarget;
use crate::widgets::command_palette::Command;
use crate::widgets::path_picker::PathPickerMode;
use std::time::Duration;

/// Run background passes until the path picker's listing and completion jobs
/// have landed.
fn settle_picker(app: &mut App) {
    crate::test_budget::await_spawned(
        Duration::from_secs(5),
        "the path picker's background listing and completion",
        || {
            tick_background(app);
            app.path_picker
                .as_ref()
                .is_some_and(|picker| !picker.listing_folder && !picker.listing_suggestions)
        },
    );
}

fn type_path(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(key(KeyCode::Char(c), KeyModifiers::NONE))
            .unwrap();
    }
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn draw_and_settle(app: &mut App) {
    draw(app, 140, 40);
    settle_picker(app);
    draw(app, 140, 40);
}

/// The File icon sits at the top of the activity bar, shows its `File`
/// tooltip, opens the File menu with its five rows (including the Open Recent
/// submenu), marks itself selected while the menu is open, and its menu rows
/// dispatch the two dialogs.
#[test]
fn file_activity_icon_opens_menu_and_dispatches_items() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    draw(&mut app, 120, 40);

    let icon = app.sidebar_areas.activity_icons[ActivityIcon::FileMenu];
    assert!(icon.width > 0, "the File icon is laid out");
    assert_eq!(app.ui_tooltip_at(icon.x, icon.y), Some("File"));
    assert!(!app.file_menu_active());

    left_click(&mut app, icon.x + 1, icon.y);
    let menu = app
        .context_menu
        .as_ref()
        .expect("clicking File opens its menu");
    assert!(app.file_menu_active(), "the File icon reads selected");
    assert!(app.activity_icon_selected(ActivityIcon::FileMenu));
    assert_eq!(
        menu_labels(&menu.items),
        [
            "Open File\u{2026}",
            "Open Folder\u{2026}",
            "Open Recent",
            "---",
            "Exit"
        ]
    );
    assert_eq!(shortcut_for(&MenuAction::OpenFileDialog), None);
    assert_eq!(shortcut_for(&MenuAction::OpenFolderDialog), None);
    assert_eq!(
        shortcut_for(&MenuAction::OpenRecent(RecentTarget::Folder {
            path: PathBuf::from("/tmp/x"),
        })),
        None
    );
    assert_eq!(shortcut_for(&MenuAction::ClearRecent), None);
    assert_eq!(shortcut_for(&MenuAction::Quit), Some("\u{2303}Q"));
    assert_eq!(
        platform_shortcut_for(&MenuAction::Quit, false).as_deref(),
        Some("Ctrl+Q"),
        "off macOS the Exit hint spells the chord Ctrl+Q accepts"
    );

    // Esc closes the menu and clears the selected state.
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none());
    assert!(!app.file_menu_active());
    assert!(!app.activity_icon_selected(ActivityIcon::FileMenu));

    // Keyboard path: Down to Open Folder…, Enter opens the folder picker.
    left_click(&mut app, icon.x + 1, icon.y);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.context_menu.is_none(),
        "the menu closes before dispatch"
    );
    assert_eq!(
        app.path_picker.as_ref().map(|p| p.mode),
        Some(PathPickerMode::OpenFolder)
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.path_picker.is_none());

    // Mouse path: clicking the Open File… row opens the file picker.
    left_click(&mut app, icon.x + 1, icon.y);
    let menu_rect = app.menu_rect().expect("the menu has a rect");
    left_click(&mut app, menu_rect.x + 3, menu_rect.y + 1);
    assert!(app.context_menu.is_none());
    assert_eq!(
        app.path_picker.as_ref().map(|p| p.mode),
        Some(PathPickerMode::OpenFile)
    );
}

/// Exit goes through the same unsaved-changes gate as Ctrl+Q: a clean
/// workspace quits at once; a dirty buffer raises the prompt and only
/// quits after D.
#[test]
fn file_menu_exit_goes_through_guard_unsaved() {
    let tmp = tempfile::tempdir().unwrap();

    let mut clean = App::new(tmp.path().to_path_buf()).unwrap();
    clean.dispatch_menu_action(MenuAction::Quit, tmp.path().to_path_buf());
    assert!(clean.quit, "a clean workspace quits at once");

    let file = tmp.path().join("a.txt");
    std::fs::write(&file, "one\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.unsaved_count() > 0, "setup: the buffer is dirty");

    app.dispatch_menu_action(MenuAction::Quit, tmp.path().to_path_buf());
    assert!(!app.quit, "unsaved changes stop the quit");
    assert!(matches!(app.pending_unsaved, Some(UnsavedExit::Quit)));
    app.handle_key(key(KeyCode::Char('n'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.pending_unsaved.is_none());
    assert!(!app.quit, "N cancels the quit");

    app.dispatch_menu_action(MenuAction::Quit, tmp.path().to_path_buf());
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.quit, "D drops the edits and quits");
}

/// Open File… starts at the workspace root, types a path, lists multiple
/// matches with the exact/prefix order, navigates suggestions with Tab while
/// filling the input, completes on Enter/click without switching folders,
/// confirms trailing-`/` paths, walks back up with `..`, and opens the
/// completed file in a pinned tab outside the workspace.
#[test]
fn open_file_picker_completes_lists_and_opens_chosen_file() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::write(ws.join("inside.txt"), "inside\n").unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let alpha = outside.join("alpha.txt");
    let alpine = outside.join("alpine.txt");
    std::fs::write(&alpha, "alpha\n").unwrap();
    std::fs::write(&alpine, "alpine\n").unwrap();
    std::fs::create_dir(outside.join("sub")).unwrap();

    let mut app = App::new(ws.clone()).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().expect("the picker stays open");
    assert_eq!(picker.mode, PathPickerMode::OpenFile);
    assert_eq!(canonical(&picker.cwd), canonical(&ws));
    assert_eq!(
        picker.entries.first().map(|e| (e.name.as_str(), e.is_dir)),
        Some(("..", true)),
        "the .. parent row leads the current folder"
    );
    assert_eq!(picker.selected, 1, "default selection skips the .. row");
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("inside.txt"),
        "the first real entry is selected by default"
    );
    assert!(
        picker
            .entries
            .iter()
            .any(|e| e.name == "inside.txt" && !e.is_dir),
        "the current folder lists files: {:?}",
        picker.entries
    );
    assert!(
        picker.suggestions.is_empty(),
        "empty input hides suggestions"
    );

    // Typing a partial path outside the workspace lists both prefix matches.
    type_path(&mut app, &format!("{}/alp", outside.display()));
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    let names: Vec<&str> = picker.suggestions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["alpha.txt", "alpine.txt"], "prefix matches sorted");
    assert!(picker.suggestions_shown());
    let screen = draw_screen(&mut app, 140, 40);
    assert!(screen.contains("Suggestions"), "{screen}");
    assert!(screen.contains("Tab cycle"), "{screen}");
    assert!(screen.contains("Enter complete"), "{screen}");
    assert!(screen.contains("alpha.txt"), "{screen}");
    assert!(screen.contains("Current folder"), "{screen}");

    // Down selects the second suggestion; Enter completes its path into the
    // input, keeping the picker open, the current folder unchanged and the
    // file unopened.
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.path_picker.is_some(),
        "Enter on a suggestion completes instead of opening"
    );
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpine),
            "the highlighted suggestion fills the input"
        );
        assert_eq!(
            canonical(&picker.cwd),
            canonical(&ws),
            "completing a suggestion must not switch the current folder"
        );
    }
    assert!(
        app.editor.path.is_none(),
        "completing a suggestion must not open the file"
    );
    // Ctrl+Enter then opens the completed file in a pinned tab and focuses
    // the editor.
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.path_picker.is_none(), "confirming closes the picker");
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpine)),
        "the completed file opened"
    );
    assert!(app.focus == Pane::Editor, "opening focuses the editor");
    assert!(
        open_tab_paths(&app)
            .iter()
            .any(|p| canonical(p) == canonical(&alpine))
    );

    // Tab selects the next suggestion and fills its path into the input; each
    // further Tab updates the input to the newly selected suggestion while
    // keeping the candidate list in place. Shift+Tab walks backwards and both
    // directions wrap.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/alp", outside.display()));
    draw_and_settle(&mut app);
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 0);
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.selected, 0,
            "the first Tab fills the highlighted suggestion without skipping it"
        );
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpha),
            "the first Tab fills the highlighted suggestion into the input"
        );
        assert!(picker.tab_completed, "Tab marks the filled path");
        assert_eq!(picker.suggestions.len(), 2, "Tab keeps the suggestion list");
        assert_eq!(canonical(&picker.cwd), canonical(&ws));
    }
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(picker.selected, 1, "Tab moves to the next suggestion");
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpine),
            "Tab fills the newly selected suggestion into the input"
        );
    }
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(picker.selected, 0, "Tab wraps to the first suggestion");
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpha),
            "the input updates to the newly selected suggestion"
        );
    }
    app.handle_key(key(KeyCode::BackTab, KeyModifiers::SHIFT))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.selected, 1,
            "Shift+Tab moves back to the last suggestion"
        );
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpine)
        );
    }
    app.handle_key(key(KeyCode::BackTab, KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 0);
    assert_eq!(
        app.path_picker.as_ref().unwrap().query,
        crate::widgets::zoxide_jump::display_path(&alpha)
    );
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpine)),
        "Tab navigation has not opened anything yet"
    );
    // Enter confirms the file whose full path Tab has filled into the input.
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.path_picker.is_none(),
        "Enter on the completed file suggestion opens it"
    );
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpha)),
        "Enter opened the file Tab filled into the input"
    );

    // Ctrl+Enter opens a full typed file path.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &alpine.display().to_string());
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.path_picker.is_none());
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpine))
    );

    // Clicking a suggestion row completes it with the mouse too (the picker
    // stays open, the current folder unchanged, alpha is not opened yet).
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/alp", outside.display()));
    draw_and_settle(&mut app);
    let (x, y) = {
        let picker = app.path_picker.as_ref().unwrap();
        let rows = picker.last_rows;
        let y = (rows.y..rows.bottom())
            .find(|&y| picker.row_index_at(y) == Some(0))
            .expect("the first suggestion is mapped");
        (rows.x + 4, y)
    };
    left_click(&mut app, x, y);
    assert!(
        app.path_picker.is_some(),
        "clicking a suggestion completes instead of opening"
    );
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.query,
            crate::widgets::zoxide_jump::display_path(&alpha)
        );
        assert_eq!(canonical(&picker.cwd), canonical(&ws));
    }
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpine)),
        "clicking a suggestion did not open alpha"
    );
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.path_picker.is_none());
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpha)),
        "Ctrl+Enter opened the clicked suggestion's file"
    );

    // Enter on an incomplete directory suggestion completes its path with a
    // trailing `/` and keeps the current folder; the next Enter confirms the
    // trailing-`/` directory and enters it to browse.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &outside.display().to_string());
    draw_and_settle(&mut app);
    assert!(
        app.path_picker
            .as_ref()
            .unwrap()
            .suggestions
            .iter()
            .any(|e| e.is_dir && e.name == "outside"),
        "the directory is suggested for its own full path"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.query,
            format!("{}/", crate::widgets::zoxide_jump::display_path(&outside)),
            "Enter on a directory suggestion completes the path with a `/`"
        );
        assert_eq!(
            canonical(&picker.cwd),
            canonical(&ws),
            "completing a directory suggestion does not enter it"
        );
    }
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert_eq!(canonical(&picker.cwd), canonical(&outside));
    assert!(picker.query.is_empty());
    assert_eq!(
        picker.entries.first().map(|e| (e.name.as_str(), e.is_dir)),
        Some(("..", true)),
        "the .. parent row leads the current folder"
    );
    assert_eq!(
        picker.entries.get(1).map(|e| (e.name.as_str(), e.is_dir)),
        Some(("sub", true)),
        "directories sort before files after .."
    );
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("sub"),
        "default selection skips .. to the first real entry"
    );
    assert!(
        picker
            .entries
            .iter()
            .any(|e| e.name == "alpha.txt" && !e.is_dir)
    );
    // Backspace on the empty input goes back to the parent.
    app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    assert_eq!(
        canonical(&app.path_picker.as_ref().unwrap().cwd),
        canonical(tmp.path()),
        "Backspace on an empty input goes to the parent folder"
    );
    // `..` is not the default highlight, but Up reaches it and Enter on it
    // goes back up.
    type_path(&mut app, &outside.display().to_string());
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(canonical(&picker.cwd), canonical(&outside));
        assert_eq!(picker.selected, 1);
        assert_eq!(
            picker.selected_entry().map(|e| e.name.as_str()),
            Some("sub")
        );
    }
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 0);
    assert_eq!(
        app.path_picker
            .as_ref()
            .unwrap()
            .selected_entry()
            .map(|e| e.name.as_str()),
        Some("..")
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    assert_eq!(
        canonical(&app.path_picker.as_ref().unwrap().cwd),
        canonical(tmp.path()),
        "Enter on the .. row goes to the parent folder"
    );

    // A missing path keeps the picker open with a notice inside it.
    type_path(&mut app, &format!("{}/nope", outside.display()));
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw(&mut app, 140, 40);
    let picker = app
        .path_picker
        .as_ref()
        .expect("a missing path keeps it open");
    let notice = picker.notice.as_deref().unwrap_or_default();
    assert!(notice.contains("No such file"), "notice: {notice:?}");
    let screen = draw_screen(&mut app, 140, 40);
    assert!(screen.contains("No such file"), "{screen}");

    // A missing directory path ending in `/` also reports a notice instead
    // of activating the default current-folder row.
    type_path(&mut app, "/");
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw(&mut app, 140, 40);
    let picker = app
        .path_picker
        .as_ref()
        .expect("a missing trailing-/ path keeps it open");
    assert!(
        picker
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("No such file"),
        "notice: {:?}",
        picker.notice
    );
    assert_eq!(
        canonical(&picker.cwd),
        canonical(tmp.path()),
        "a missing trailing-/ path does not activate a default row"
    );
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&alpha)),
        "nothing else opened on the failed confirmation"
    );
}

/// Mouse hit targets in the path picker: the clear `×`, the primary button,
/// Cancel, and clicking outside all do what the buttons say.
#[test]
fn path_picker_mouse_clear_buttons_and_outside_click() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("note.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/no", tmp.path().display()));
    draw_and_settle(&mut app);
    let clear = app.path_picker.as_ref().unwrap().clear_rect;
    assert!(clear.width > 0, "a non-empty input shows the clear button");
    left_click(&mut app, clear.x + 1, clear.y);
    assert!(app.path_picker.is_some(), "clearing keeps the picker open");
    let picker = app.path_picker.as_ref().unwrap();
    assert!(picker.query.is_empty());
    assert!(picker.suggestions.is_empty());
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("note.txt"),
        "clearing selects the first real entry, not .."
    );

    // The Open File button opens the typed file.
    type_path(&mut app, &file.display().to_string());
    draw_and_settle(&mut app);
    let primary = app.path_picker.as_ref().unwrap().primary_rect;
    assert!(primary.width > 0);
    left_click(&mut app, primary.x + 1, primary.y);
    assert!(app.path_picker.is_none());
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&file))
    );

    // Cancel closes without opening anything.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    let cancel = app.path_picker.as_ref().unwrap().cancel_rect;
    assert!(cancel.width > 0);
    left_click(&mut app, cancel.x + 1, cancel.y);
    assert!(app.path_picker.is_none());

    // A click outside the dialog closes it.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    let rect = app.path_picker.as_ref().unwrap().last_rect;
    assert!(
        rect.x > 2 && rect.y > 2,
        "the picker is centered in the frame"
    );
    left_click(&mut app, 0, 0);
    assert!(app.path_picker.is_none(), "an outside click cancels");
}

/// Open Folder… lists only directories, switches the workspace with
/// Ctrl+Enter and the Select Folder button (keeping open tabs), and treats
/// the current primary root as a no-op.
#[test]
fn open_folder_picker_switches_workspace_and_keeps_tabs() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let child = ws.join("child");
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let ws_file = ws.join("a.txt");
    std::fs::write(&ws_file, "a\n").unwrap();
    std::fs::write(ws.join("loose.txt"), "loose\n").unwrap();

    let mut app = App::new(ws.clone()).unwrap();
    app.editor.open_pinned(&ws_file).unwrap();
    app.focus_pane(Pane::Editor);
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert!(
        picker.entries.iter().all(|e| e.is_dir),
        "folder mode lists directories only (including ..): {:?}",
        picker.entries
    );
    assert_eq!(
        picker.entries.first().map(|e| e.name.as_str()),
        Some(".."),
        "the .. parent row leads the folder-only listing"
    );
    assert!(picker.entries.iter().any(|e| e.name == "child"));
    assert_eq!(
        picker.selected, 1,
        "default selection skips .. in folder mode"
    );
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("child"),
        "the first real folder is selected by default"
    );

    // Typing a directory path and Ctrl+Enter selects it and re-roots.
    type_path(&mut app, &other.display().to_string());
    draw_and_settle(&mut app);
    assert!(
        app.path_picker
            .as_ref()
            .unwrap()
            .suggestions
            .iter()
            .all(|e| e.is_dir)
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    assert!(
        app.path_picker.is_none(),
        "choosing closes the picker first"
    );
    assert_eq!(app.workspace_root(), canonical(&other).as_path());
    assert!(
        open_tab_paths(&app)
            .iter()
            .any(|p| canonical(p) == canonical(&ws_file)),
        "open tabs stay open across the re-root"
    );

    // Selecting the current primary root is a no-op with a status message.
    let before = app.workspace_root().to_path_buf();
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    let primary = app.path_picker.as_ref().unwrap().primary_rect;
    left_click(&mut app, primary.x + 1, primary.y);
    assert!(app.path_picker.is_none());
    assert_eq!(app.workspace_root(), before.as_path());
    assert!(
        app.status.contains("Already in"),
        "status: {:?}",
        app.status
    );

    // Clicking a folder row enters it; the Select Folder button picks it.
    std::fs::create_dir_all(other.join("nested")).unwrap();
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    let row = {
        let picker = app.path_picker.as_ref().unwrap();
        let rows = picker.last_rows;
        (rows.y..rows.bottom())
            .find_map(|y| {
                let idx = picker.row_index_at(y)?;
                let entry = picker.row_entry(idx)?;
                (entry.name == "nested").then(|| (rows.x + 4, y))
            })
            .expect("the nested folder row is mapped")
    };
    left_click(&mut app, row.0, row.1);
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert_eq!(canonical(&picker.cwd), canonical(&other.join("nested")));
    let primary = picker.primary_rect;
    left_click(&mut app, primary.x + 1, primary.y);
    assert!(app.path_picker.is_none());
    assert_eq!(
        app.workspace_root(),
        canonical(&other.join("nested")).as_path()
    );
}

/// Enter on a path ending in `/` (bare `/` included) confirms that
/// directory: Open File browses into it and Open Folder chooses it.
#[test]
fn path_picker_enter_on_root_and_trailing_slash_confirms_directory() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let target = tmp.path().join("target");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    let mut app = App::new(ws.clone()).unwrap();

    // Bare `/` in Open File: Enter confirms `/` and browses into the root
    // instead of completing the first root child suggestion.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, "/");
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    {
        let picker = app
            .path_picker
            .as_ref()
            .expect("browsing the root keeps the picker open");
        assert_eq!(canonical(&picker.cwd), canonical(Path::new("/")));
        assert!(picker.query.is_empty());
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // A typed directory path ending in `/` enters it in Open File.
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/", target.display()));
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(canonical(&picker.cwd), canonical(&target));
        assert!(picker.query.is_empty());
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // The same trailing-slash path in Open Folder chooses the folder and
    // re-roots the workspace.
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/", target.display()));
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.path_picker.is_none(),
        "choosing closes the picker first"
    );
    assert_eq!(app.workspace_root(), canonical(&target).as_path());
}

/// The default highlight skips `..` for the first real current-folder entry,
/// including when a query matches nothing; `..` remains one Up away.
#[test]
fn path_picker_default_skips_parent_row_even_with_zero_matches() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::create_dir(ws.join("alpha")).unwrap();
    std::fs::write(ws.join("beta.txt"), "b\n").unwrap();
    let mut app = App::new(ws.clone()).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert_eq!(picker.entries.first().map(|e| e.name.as_str()), Some(".."));
    assert_eq!(
        picker.selected, 1,
        "the default highlight is the first real entry, not .."
    );
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("alpha")
    );

    type_path(&mut app, "/no-such-prefix-anywhere/");
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert!(
        picker.suggestions.is_empty(),
        "no suggestions for a missing prefix"
    );
    assert_eq!(picker.selected, 1, "zero matches still skips ..");
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("alpha")
    );
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.path_picker
            .as_ref()
            .unwrap()
            .selected_entry()
            .map(|e| e.name.as_str()),
        Some(".."),
        "Up reaches the .. row"
    );
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.path_picker
            .as_ref()
            .unwrap()
            .selected_entry()
            .map(|e| e.name.as_str()),
        Some("alpha")
    );
}

/// The wheel scrolls the highlighted candidate three rows at a time, and a
/// click on a current-folder file row opens that file without closing on
/// anything else first.
#[test]
fn path_picker_wheel_moves_selection_and_current_folder_click_opens_file() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..8 {
        std::fs::write(tmp.path().join(format!("item{i}.txt")), "x\n").unwrap();
    }
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, "item");
    draw_and_settle(&mut app);
    let (rows, count) = {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(picker.suggestions.len(), 8);
        (picker.last_rows, picker.suggestions.len())
    };
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 1);
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollDown,
        rows.x + 2,
        rows.y + 1,
    ));
    assert_eq!(
        app.path_picker.as_ref().unwrap().selected,
        4,
        "one wheel notch moves the selection by three rows"
    );
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollUp,
        rows.x + 2,
        rows.y + 1,
    ));
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 1);
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollDown,
        rows.x + 2,
        rows.y + 1,
    ));
    app.handle_mouse(mouse(
        crossterm::event::MouseEventKind::ScrollDown,
        rows.x + 2,
        rows.y + 1,
    ));
    assert_eq!(
        app.path_picker.as_ref().unwrap().selected,
        count - 1,
        "the last row stops the wheel"
    );

    // Clear the input and click a current-folder row (item0.txt opens).
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    let (x, y, target) = {
        let picker = app.path_picker.as_ref().unwrap();
        let rows = picker.last_rows;
        let (y, entry) = (rows.y..rows.bottom())
            .find_map(|y| {
                let idx = picker.row_index_at(y)?;
                let entry = picker.row_entry(idx)?;
                (entry.name == "item0.txt").then(|| (y, entry.clone()))
            })
            .expect("item0.txt is in the current folder list");
        (rows.x + 4, y, entry.path)
    };
    left_click(&mut app, x, y);
    assert!(app.path_picker.is_none(), "opening a folder row closes it");
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&target))
    );
}

/// Pasting into the picker fills the input and brackets nothing escapes;
/// the paste lands where typing does.
#[test]
fn path_picker_paste_fills_the_input_and_opens_the_file() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("pasted.txt");
    std::fs::write(&file, "pasted\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    app.handle_paste(&format!("{}\n", file.display()));
    assert_eq!(
        app.path_picker.as_ref().unwrap().query,
        file.display().to_string(),
        "control characters from the paste are dropped"
    );
    draw_and_settle(&mut app);
    assert!(
        app.editor.path.is_none(),
        "the pasted file is not opened before Enter"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.path_picker.is_none(),
        "Enter on the pasted complete file suggestion opens it"
    );
    assert_eq!(
        app.editor.path.as_deref().map(canonical),
        Some(canonical(&file))
    );
}

/// Rapid successive queries keep only the newest completion: the stale
/// answer for an earlier prefix never replaces the later query's list.
#[test]
fn path_picker_keeps_only_the_newest_completion() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let dir_a = tmp.path().join("dirA");
    let dir_b = tmp.path().join("dirB");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    std::fs::write(dir_a.join("amber.txt"), "a\n").unwrap();
    std::fs::write(dir_b.join("blue.txt"), "b\n").unwrap();
    let mut app = App::new(ws).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);

    // Two queries in a row with no wait: the second forgets the first.
    let first = dir_a.display().to_string();
    let second = dir_b.display().to_string();
    type_path(&mut app, &first);
    for _ in 0..first.chars().count() {
        app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
            .unwrap();
    }
    type_path(&mut app, &second);
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert_eq!(picker.query, second);
    let names: Vec<&str> = picker.suggestions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["dirB"],
        "only the newest query's matches: {names:?}"
    );
    assert!(
        picker
            .suggestions
            .iter()
            .all(|entry| entry.path.starts_with(&dir_b) || entry.path == dir_b),
        "stale suggestions from dirA never overwrite dirB's: {:?}",
        picker.suggestions
    );
}

/// In Open Folder mode a missing path or a plain file path must keep the
/// picker open with a notice, never silently falling back to the current
/// directory and switching the workspace.
#[test]
fn open_folder_picker_missing_or_file_path_reports_notice() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let file = tmp.path().join("plain.txt");
    std::fs::write(&file, "x\n").unwrap();
    let mut app = App::new(ws.clone()).unwrap();

    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    type_path(&mut app, "/no/such/folder/");
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let picker = app
        .path_picker
        .as_ref()
        .expect("a missing directory keeps the picker open");
    assert!(
        picker
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("No such folder"),
        "notice: {:?}",
        picker.notice
    );
    assert_eq!(canonical(&picker.cwd), canonical(&ws));
    assert_eq!(
        app.workspace_root(),
        canonical(&ws).as_path(),
        "workspace unchanged"
    );

    app.close_path_picker();
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    type_path(&mut app, &file.display().to_string());
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    let picker = app
        .path_picker
        .as_ref()
        .expect("a plain file path keeps the picker open");
    assert!(
        picker
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("Not a folder"),
        "notice: {:?}",
        picker.notice
    );
    assert_eq!(
        app.workspace_root(),
        canonical(&ws).as_path(),
        "workspace unchanged"
    );

    app.close_path_picker();
    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    type_path(&mut app, "/also/missing");
    draw_and_settle(&mut app);
    let primary = app.path_picker.as_ref().unwrap().primary_rect;
    left_click(&mut app, primary.x + 1, primary.y);
    let picker = app
        .path_picker
        .as_ref()
        .expect("the primary button keeps the picker open on a missing path");
    assert!(
        picker
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("No such folder"),
        "notice: {:?}",
        picker.notice
    );
    assert_eq!(
        app.workspace_root(),
        canonical(&ws).as_path(),
        "workspace unchanged"
    );
    let screen = draw_screen(&mut app, 140, 40);
    assert!(screen.contains("No such folder"), "{screen}");
}

/// Deleting the last character back to an empty query still skips the
/// synthetic `..` row for the default selection.
#[test]
fn path_picker_backspace_to_empty_skips_parent_row() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::create_dir(ws.join("child")).unwrap();
    let mut app = App::new(ws).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, "c");
    draw_and_settle(&mut app);
    assert_eq!(app.path_picker.as_ref().unwrap().selected, 0);
    app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert!(picker.query.is_empty());
    assert_eq!(picker.entries.first().map(|e| e.name.as_str()), Some(".."));
    assert_eq!(
        picker.selected, 1,
        "deleting the last character still skips the .. row"
    );
    assert_eq!(
        picker.selected_entry().map(|e| e.name.as_str()),
        Some("child")
    );
}

/// Switching into another folder clears the old directory's rows at once so
/// the list shows Listing… instead of stale clickable entries until the
/// background lister answers.
#[test]
fn switching_folders_clears_stale_entries_before_listing() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let child = ws.join("child");
    std::fs::create_dir_all(child.join("inner")).unwrap();
    std::fs::write(ws.join("old.txt"), "old\n").unwrap();
    let mut app = App::new(ws).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    assert!(
        app.path_picker
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .any(|e| e.name == "old.txt")
    );

    type_path(&mut app, &format!("{}/", child.display()));
    // No settle yet: Enter must clear the old listing synchronously.
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let picker = app.path_picker.as_ref().expect("the picker stays open");
    assert_eq!(canonical(&picker.cwd), canonical(&child));
    assert!(picker.listing_folder, "the new folder is being listed");
    assert!(
        picker.entries.is_empty(),
        "stale rows from the old folder are gone: {:?}",
        picker.entries
    );
    assert_eq!(picker.selected, 0);
    assert_eq!(picker.scroll, 0);
    let screen = draw_screen(&mut app, 140, 40);
    assert!(screen.contains("Listing"), "{screen}");
    draw_and_settle(&mut app);
    let picker = app.path_picker.as_ref().unwrap();
    assert!(
        picker.entries.iter().any(|e| e.name == "inner"),
        "the new folder's rows arrive: {:?}",
        picker.entries
    );
}

/// Tab fills a directory path with a trailing `/`; Enter on that Tab-filled
/// path browses into the folder instead of closing the picker or re-rooting
/// the workspace (Open Folder must never switch roots by surprise).
#[test]
fn enter_after_tab_completed_folder_browses_instead_of_switching_workspace() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let target = tmp.path().join("target");
    let nested = target.join("nested");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&nested).unwrap();
    let mut app = App::new(ws.clone()).unwrap();

    app.open_path_picker(PathPickerMode::OpenFolder);
    draw_and_settle(&mut app);
    type_path(&mut app, &format!("{}/tar", tmp.path().display()));
    draw_and_settle(&mut app);
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(picker.selected, 0);
        assert!(
            picker
                .suggestions
                .iter()
                .any(|e| e.name == "target" && e.is_dir)
        );
    }
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(
            picker.query,
            format!("{}/", crate::widgets::zoxide_jump::display_path(&target))
        );
        assert!(picker.tab_completed);
        assert_eq!(
            picker.selected, 0,
            "first Tab does not skip the highlighted row"
        );
    }
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    draw_and_settle(&mut app);
    {
        let picker = app
            .path_picker
            .as_ref()
            .expect("Enter on a Tab-filled folder must not close the picker");
        assert_eq!(canonical(&picker.cwd), canonical(&target));
        assert!(picker.query.is_empty());
        assert!(
            picker.entries.iter().any(|e| e.name == "nested"),
            "the Tab-completed folder is browsed: {:?}",
            picker.entries
        );
    }
    assert_eq!(
        app.workspace_root(),
        canonical(&ws).as_path(),
        "Tab then Enter must not switch the workspace"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.path_picker.is_none());
    assert_eq!(app.workspace_root(), canonical(&target).as_path());
}

/// Home / End move the input caret (not the list highlight), matching the
/// other pickers.
#[test]
fn path_picker_home_end_move_input_caret() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, "/usr/local/bin");
    draw_and_settle(&mut app);
    app.handle_key(key(KeyCode::Home, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.path_picker.as_ref().unwrap().cursor, 0);
    app.handle_key(key(KeyCode::End, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.path_picker.as_ref().unwrap().cursor,
        "/usr/local/bin".chars().count()
    );
}

/// No-op edits (Backspace at the caret start, Delete at the end, an empty
/// paste) must not clear the suggestion list or re-run background completion.
#[test]
fn path_picker_noop_edits_do_not_refresh_suggestions() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("alpha.txt"), "a\n").unwrap();
    let mut app = App::new(ws).unwrap();
    app.open_path_picker(PathPickerMode::OpenFile);
    draw_and_settle(&mut app);
    type_path(&mut app, "al");
    draw_and_settle(&mut app);
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert!(!picker.suggestions.is_empty());
        assert!(!picker.listing_suggestions);
    }
    app.handle_key(key(KeyCode::Home, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert_eq!(picker.query, "al");
        assert!(
            !picker.listing_suggestions,
            "no-op Backspace did not refresh"
        );
        assert!(
            !picker.suggestions.is_empty(),
            "suggestions were not cleared"
        );
    }
    app.handle_key(key(KeyCode::End, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Delete, KeyModifiers::NONE))
        .unwrap();
    {
        let picker = app.path_picker.as_ref().unwrap();
        assert!(!picker.listing_suggestions, "no-op Delete did not refresh");
        assert!(
            !picker.suggestions.is_empty(),
            "suggestions were not cleared"
        );
    }
    app.handle_paste("");
    let picker = app.path_picker.as_ref().unwrap();
    assert_eq!(picker.query, "al");
    assert!(!picker.listing_suggestions, "empty paste did not refresh");
    assert!(
        !picker.suggestions.is_empty(),
        "suggestions were not cleared"
    );
}

/// The Open Recent submenu inside the currently open File menu.
fn open_recent_items(app: &App) -> &[MenuEntry] {
    app.context_menu
        .as_ref()
        .expect("the File menu is open")
        .items
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Submenu { label, items } if label == "Open Recent" => Some(items.as_slice()),
            _ => None,
        })
        .expect("the File menu carries an Open Recent submenu")
}

/// The stored workspace targets of the submenu's rows, top to bottom.
fn recent_targets(items: &[MenuEntry]) -> Vec<RecentTarget> {
    items
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item {
                action: MenuAction::OpenRecent(target),
                ..
            } => Some(target.clone()),
            _ => None,
        })
        .collect()
}

fn open_file_menu_from_icon(app: &mut App) {
    let icon = app.sidebar_areas.activity_icons[ActivityIcon::FileMenu];
    assert!(icon.width > 0, "the File icon is laid out");
    left_click(app, icon.x + 1, icon.y);
}

/// Open the File menu by its icon, move down to Open Recent and open the
/// submenu with Right. The submenu starts on Reopen Closed Editor.
fn open_recent_submenu_by_keyboard(app: &mut App) {
    open_file_menu_from_icon(app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.context_menu.as_ref().and_then(|m| m.open_submenu),
        Some(2),
        "Right opens the Open Recent submenu"
    );
}

fn reset_recent_store(app: &mut App, dir: &Path) {
    app.recent_path = dir.join("recent.json");
    app.workspace_folders_path = dir.join("workspace_folders.json");
}

/// The Open Recent submenu keeps Reopen Closed Editor on top, lists stored
/// workspaces newest first (local folders, `.code-workspace` files and SSH
/// rows), ends with Clear Recently Opened, and opens/navigates by keyboard
/// and mouse like the other submenus.
#[test]
fn open_recent_submenu_lists_workspaces_newest_first_and_navigates() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    let ws_file = tmp.path().join("team.code-workspace");
    crate::workspace::write_workspace_file(&ws_file, &[old.clone(), new.clone()]).unwrap();
    let mut app = App::new(ws).unwrap();
    reset_recent_store(&mut app, tmp.path());
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Ssh {
            host: String::from("devbox"),
            path: Some(String::from("/srv/app")),
        },
        300,
    )
    .unwrap();
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&old),
        },
        100,
    )
    .unwrap();
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::WorkspaceFile {
            path: canonical(&ws_file),
        },
        200,
    )
    .unwrap();

    draw(&mut app, 140, 40);
    open_file_menu_from_icon(&mut app);
    let items = open_recent_items(&app);
    let labels = menu_labels(items);
    assert_eq!(labels[0], "Reopen Closed Editor");
    assert_eq!(labels[1], "---");
    assert_eq!(labels[2], "/srv/app [SSH: devbox]");
    assert!(
        labels[3].ends_with("team.code-workspace"),
        "{:?}",
        labels[3]
    );
    assert!(labels[4].ends_with("old"), "{:?}", labels[4]);
    assert_eq!(labels[5], "---");
    assert_eq!(labels[6], "Clear Recently Opened");
    assert_eq!(
        recent_targets(items),
        vec![
            RecentTarget::Ssh {
                host: String::from("devbox"),
                path: Some(String::from("/srv/app")),
            },
            RecentTarget::WorkspaceFile {
                path: canonical(&ws_file),
            },
            RecentTarget::Folder {
                path: canonical(&old),
            },
        ]
    );
    assert!(matches!(
        &items[0],
        MenuEntry::Item {
            action: MenuAction::RunCommand(Command::ReopenClosedEditor),
            ..
        }
    ));
    assert!(matches!(
        items.last(),
        Some(MenuEntry::Item {
            action: MenuAction::ClearRecent,
            ..
        })
    ));
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Keyboard: submenu opens on Reopen Closed Editor, Down skips the divider
    // to the newest row, then walks down; Left backs out, Esc closes.
    open_recent_submenu_by_keyboard(&mut app);
    let menu = app.context_menu.as_ref().unwrap();
    assert_eq!(
        menu_label(menu.cursor_entry().unwrap()),
        "Reopen Closed Editor"
    );
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    let menu = app.context_menu.as_ref().unwrap();
    assert_eq!(
        menu_label(menu.cursor_entry().unwrap()),
        "/srv/app [SSH: devbox]"
    );
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    let menu = app.context_menu.as_ref().unwrap();
    assert!(
        menu_label(menu.cursor_entry().unwrap()).ends_with("team.code-workspace"),
        "{:?}",
        menu_label(menu.cursor_entry().unwrap())
    );
    app.handle_key(key(KeyCode::Left, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.as_ref().unwrap().open_submenu.is_none());
    assert!(app.context_menu.is_some(), "Left keeps the File menu open");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none());

    // Mouse: click Open Recent in the parent, then the first child row
    // (Reopen Closed Editor) in the floated submenu.
    draw(&mut app, 140, 40);
    open_file_menu_from_icon(&mut app);
    draw(&mut app, 140, 40);
    let rect = app.menu_rect().expect("the File menu has a rect");
    left_click(&mut app, rect.x + 3, rect.y + 1 + 2);
    assert_eq!(
        app.context_menu.as_ref().and_then(|m| m.open_submenu),
        Some(2),
        "clicking the submenu parent opens it"
    );
    draw(&mut app, 140, 40);
    let sub_rect = app.submenu_rect().expect("the submenu has a rect");
    assert!(
        sub_rect.x + sub_rect.width <= 140 && sub_rect.y + sub_rect.height <= 40,
        "the submenu stays inside the frame: {sub_rect:?}"
    );
    left_click(&mut app, sub_rect.x + 3, sub_rect.y + 1);
    assert!(
        app.context_menu.is_none(),
        "the child click closes the menu"
    );
    assert!(
        app.status.contains("No closed tabs to reopen"),
        "the Reopen row ran: {:?}",
        app.status
    );
}

/// Choosing a recent folder re-roots the workspace, promotes the row, treats
/// the current root as an `Already in …` no-op, and reports a vanished folder
/// without changing anything.
#[test]
fn open_recent_folder_reopens_promotes_and_reports_missing_targets() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let other = tmp.path().join("other");
    let gone = tmp.path().join("gone");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let mut app = App::new(ws.clone()).unwrap();
    reset_recent_store(&mut app, tmp.path());
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&ws),
        },
        100,
    )
    .unwrap();
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&other),
        },
        200,
    )
    .unwrap();

    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none(), "Enter closes the menu");
    assert_eq!(app.workspace_root(), canonical(&other).as_path());
    assert!(app.status.contains("Workspace root"), "{:?}", app.status);
    let entries = crate::recent::load(&app.recent_path);
    assert_eq!(
        entries.first().map(|e| e.target.clone()),
        Some(RecentTarget::Folder {
            path: canonical(&other)
        })
    );
    assert!(
        entries[0].opened_at_ms > 200,
        "choosing the row promotes it"
    );

    // Choosing the current root is a no-op that still promotes it.
    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.workspace_root(), canonical(&other).as_path());
    assert!(app.status.contains("Already in"), "{:?}", app.status);

    // A vanished folder reports the failure and leaves the root alone.
    let top_stamp = crate::recent::now_ms().saturating_add(1_000_000);
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&gone),
        },
        top_stamp,
    )
    .unwrap();
    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.workspace_root(),
        canonical(&other).as_path(),
        "a missing recent folder does not re-root"
    );
    assert!(app.status.contains("no longer exists"), "{:?}", app.status);
    assert!(
        crate::recent::load(&app.recent_path)
            .iter()
            .any(|e| e.target
                == RecentTarget::Folder {
                    path: canonical(&gone)
                }),
        "a missing target stays in the store for a later retry"
    );

    // A plain file recorded as a folder reports that it is not a folder.
    let not_dir = tmp.path().join("not-a-dir.txt");
    std::fs::write(&not_dir, "plain file\n").unwrap();
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&not_dir),
        },
        top_stamp + 1,
    )
    .unwrap();
    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.workspace_root(), canonical(&other).as_path());
    assert!(app.status.contains("not a folder"), "{:?}", app.status);
}

/// Opening a recent `.code-workspace` restores its exact folder set and
/// records one WorkspaceFile row; a missing or malformed file changes nothing.
#[test]
fn open_recent_workspace_file_restores_exact_folders_and_records_once() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let start = tmp.path().join("start");
    let a = tmp.path().join("alpha");
    let b = tmp.path().join("beta");
    let c = tmp.path().join("gamma");
    for dir in [&start, &a, &b, &c] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let ws_file = tmp.path().join("team.code-workspace");
    crate::workspace::write_workspace_file(&ws_file, &[a.clone(), b.clone()]).unwrap();
    let mut app = App::new(start.clone()).unwrap();
    reset_recent_store(&mut app, tmp.path());
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::WorkspaceFile {
            path: canonical(&ws_file),
        },
        100,
    )
    .unwrap();

    app.dispatch_menu_action(
        MenuAction::OpenRecent(RecentTarget::WorkspaceFile {
            path: canonical(&ws_file),
        }),
        app.workspace_root().to_path_buf(),
    );
    assert_eq!(app.workspace_root(), canonical(&a).as_path());
    let roots: Vec<PathBuf> = app.roots.iter().map(Path::to_path_buf).collect();
    assert_eq!(roots, vec![canonical(&a), canonical(&b)]);
    let entries = crate::recent::load(&app.recent_path);
    assert_eq!(
        entries.iter().map(|e| e.target.clone()).collect::<Vec<_>>(),
        vec![RecentTarget::WorkspaceFile {
            path: canonical(&ws_file),
        }],
        "only the workspace-file row is recorded, not its primary folder"
    );
    assert!(entries[0].opened_at_ms > 100);

    // A missing workspace file reports and changes nothing.
    let missing = tmp.path().join("gone.code-workspace");
    let root_before = app.workspace_root().to_path_buf();
    app.dispatch_menu_action(
        MenuAction::OpenRecent(RecentTarget::WorkspaceFile {
            path: missing.clone(),
        }),
        root_before.clone(),
    );
    assert_eq!(app.workspace_root(), root_before.as_path());
    assert!(app.status.contains("no longer exists"), "{:?}", app.status);

    // A malformed file also leaves the root and the recent store alone.
    let bad = tmp.path().join("bad.code-workspace");
    std::fs::write(&bad, "{ nope").unwrap();
    app.dispatch_menu_action(
        MenuAction::OpenRecent(RecentTarget::WorkspaceFile {
            path: canonical(&bad),
        }),
        root_before,
    );
    assert_eq!(app.workspace_root(), canonical(&a).as_path());
    assert!(app.status.contains("Workspace file"), "{:?}", app.status);
    assert_eq!(crate::recent::load(&app.recent_path).len(), 1);

    // A later plain re-root records its folder, proving the pending
    // workspace-file marker was consumed by the successful open above.
    app.change_workspace_root(canonical(&c));
    let entries = crate::recent::load(&app.recent_path);
    assert_eq!(
        entries.first().map(|e| e.target.clone()),
        Some(RecentTarget::Folder {
            path: canonical(&c)
        })
    );
}

/// The empty submenu carries Reopen Closed Editor and a non-selectable header;
/// Reopen Closed Editor reuses the existing reopen path; Clear empties the
/// store and the empty header returns.
#[test]
fn open_recent_empty_state_reopen_closed_editor_and_clear() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let mut app = App::new(ws.clone()).unwrap();
    reset_recent_store(&mut app, tmp.path());
    draw(&mut app, 140, 40);

    open_file_menu_from_icon(&mut app);
    let items = open_recent_items(&app).to_vec();
    assert_eq!(
        menu_labels(&items),
        ["Reopen Closed Editor", "---", "No Recent Workspaces"]
    );
    assert!(matches!(
        items.last(),
        Some(MenuEntry::Header(label)) if label == "No Recent Workspaces"
    ));
    assert!(recent_targets(&items).is_empty());
    assert!(!items.iter().any(|e| matches!(
        e,
        MenuEntry::Item {
            action: MenuAction::ClearRecent,
            ..
        }
    )));
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Reopen Closed Editor from the submenu reopens a closed tab.
    let file = ws.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let file = canonical(&file);
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::SUPER))
        .unwrap();
    assert_ne!(app.editor.path.as_deref(), Some(file.as_path()));
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none());
    assert_eq!(
        app.editor.path.as_deref(),
        Some(file.as_path()),
        "the Reopen Closed Editor row ran the existing command"
    );

    // Populate the store, then clear it from the bottom submenu row.
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&other),
        },
        100,
    )
    .unwrap();
    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    let menu = app.context_menu.as_ref().unwrap();
    assert_eq!(
        menu_label(menu.cursor_entry().unwrap()),
        "Clear Recently Opened"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none());
    assert!(app.status.contains("Cleared"), "{:?}", app.status);
    assert!(crate::recent::load(&app.recent_path).is_empty());

    draw(&mut app, 140, 40);
    open_file_menu_from_icon(&mut app);
    assert_eq!(
        menu_labels(open_recent_items(&app)),
        ["Reopen Closed Editor", "---", "No Recent Workspaces"]
    );
}

/// Choosing an SSH row runs the existing remote launch flow through the
/// unsaved-changes guard; a dirty buffer raises the prompt instead of starting
/// ssh.
#[test]
fn open_recent_ssh_goes_through_the_unsaved_guard() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let mut app = App::new(ws.clone()).unwrap();
    reset_recent_store(&mut app, tmp.path());
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Ssh {
            host: String::from("devbox"),
            path: Some(String::from("/srv/app")),
        },
        100,
    )
    .unwrap();
    let file = ws.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    app.editor.open_pinned(&canonical(&file)).unwrap();
    app.focus_pane(Pane::Editor);
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.unsaved_count() > 0, "setup: the buffer is dirty");

    draw(&mut app, 140, 40);
    open_recent_submenu_by_keyboard(&mut app);
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    let menu = app.context_menu.as_ref().unwrap();
    assert_eq!(
        menu_label(menu.cursor_entry().unwrap()),
        "/srv/app [SSH: devbox]"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.context_menu.is_none());
    assert_eq!(
        app.pending_unsaved,
        Some(UnsavedExit::RemoteLaunch {
            host: String::from("devbox"),
            path: Some(String::from("/srv/app")),
        })
    );
    assert!(app.remote_launch.is_none());
    assert!(app.connect_dialog.is_none());
    assert_eq!(app.workspace_root(), canonical(&ws).as_path());

    app.handle_key(key(KeyCode::Char('n'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.pending_unsaved.is_none());
    assert!(app.remote_launch.is_none());
}

/// Long recent labels are clipped to the terminal-dependent cell budget and
/// the floated submenu stays inside a narrow frame.
#[test]
fn open_recent_labels_clip_and_submenu_stays_on_screen() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let long = tmp
        .path()
        .join("a-very-long-folder-name-for-clipping-recent-rows")
        .join("another-long-segment")
        .join("final-project");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::create_dir_all(&long).unwrap();
    let mut app = App::new(ws).unwrap();
    reset_recent_store(&mut app, tmp.path());
    crate::recent::record_at(
        &app.recent_path,
        RecentTarget::Folder {
            path: canonical(&long),
        },
        100,
    )
    .unwrap();

    draw(&mut app, 80, 24);
    open_file_menu_from_icon(&mut app);
    let label = open_recent_items(&app)
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Item {
                label,
                action: MenuAction::OpenRecent(_),
            } => Some(label.clone()),
            _ => None,
        })
        .expect("the long folder row");
    assert!(
        unicode_width::UnicodeWidthStr::width(label.as_str()) <= 48,
        "{label:?} is {} cells",
        unicode_width::UnicodeWidthStr::width(label.as_str())
    );
    assert!(label.contains('…'), "{label:?}");
    assert!(label.ends_with("final-project"), "{label:?}");

    draw(&mut app, 80, 24);
    let rect = app.menu_rect().expect("the File menu has a rect");
    left_click(&mut app, rect.x + 3, rect.y + 1 + 2);
    draw(&mut app, 80, 24);
    let sub_rect = app.submenu_rect().expect("the submenu has a rect");
    assert!(
        sub_rect.x + sub_rect.width <= 80 && sub_rect.y + sub_rect.height <= 24,
        "the submenu stays inside an 80x24 frame: {sub_rect:?}"
    );
}

/// Re-roots record the new primary folder once; the guided tour's
/// terminal-less scratch re-root records nothing.
#[test]
fn recent_records_re_roots_but_not_the_tour_scratch_workspace() {
    let _slot = crash_slot_lock();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let next = tmp.path().join("next");
    let tour = tmp.path().join("tour-scratch");
    for dir in [&ws, &next, &tour] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut app = App::new(ws).unwrap();
    reset_recent_store(&mut app, tmp.path());

    app.change_workspace_root(canonical(&next));
    let entries = crate::recent::load(&app.recent_path);
    assert_eq!(
        entries.iter().map(|e| e.target.clone()).collect::<Vec<_>>(),
        vec![RecentTarget::Folder {
            path: canonical(&next),
        }]
    );
    let stamp = entries[0].opened_at_ms;

    app.change_workspace_root_without_terminal_sync(canonical(&tour));
    assert_eq!(app.workspace_root(), canonical(&tour).as_path());
    let entries = crate::recent::load(&app.recent_path);
    assert_eq!(
        entries.len(),
        1,
        "the tour scratch workspace must not enter the recent list"
    );
    assert_eq!(
        entries[0].target,
        RecentTarget::Folder {
            path: canonical(&next),
        }
    );
    assert_eq!(entries[0].opened_at_ms, stamp);
}
