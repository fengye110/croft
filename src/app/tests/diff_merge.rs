//! Diff views, the merge editor and disk-conflict prompts.

use super::*;

/// Side-by-side diff selection: mouse drag and double-click copy via Cmd+C
/// (cross-platform via the per-thread clipboard mock), and word selection
/// highlights every other occurrence on screen.
#[test]
fn diff_selection_copy_and_occurrence_highlighting() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let f1 = tmp.path().join("a.txt");
    let f2 = tmp.path().join("b.txt");
    std::fs::write(
        &f1,
        "alpha bravo charlie\nalpha three\ndelta alpha\nalpha four\n",
    )
    .unwrap();
    std::fs::write(
        &f2,
        "alpha BRAVO charlie\nalpha three\nDELTA alpha\nalpha four\nalpha five\n",
    )
    .unwrap();
    app.editor.open_diff(&f1, &f2).unwrap();
    app.focus = Pane::Editor;
    let backend = ratatui::backend::TestBackend::new(140, 50);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();

    let diff = app.editor.diff.as_ref().unwrap();
    let l_gutter = (diff.left_lines.len() + 1).to_string().len() as u16 + 1;
    let l_text_x = app.editor.last_inner.x + l_gutter + 2;
    let body_top = app.editor.last_inner.y + 1;

    // Drag across cols 0..5 ("delta") on row 2 left column, then Cmd+C.
    let drag_y = body_top + 2;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: l_text_x,
        row: drag_y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: l_text_x + 5,
        row: drag_y,
        modifiers: KeyModifiers::NONE,
    });
    let sel = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .selection
        .expect("drag must have produced a diff selection");
    assert!(
        sel.has_area(),
        "drag must produce a non-zero-area selection"
    );
    let _ = app.handle_key(key(KeyCode::Char('c'), KeyModifiers::SUPER));
    let got = crate::clipboard::read_string()
        .expect("Cmd+C on a diff selection must put text on the clipboard");
    assert_eq!(
        got, "delta",
        "drag + Cmd+C must copy the exact left-side text"
    );
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: l_text_x + 5,
        row: drag_y,
        modifiers: KeyModifiers::NONE,
    });

    // Double-click "bravo" (starts at col 6) on row 0 left column, then Cmd+C.
    let bravo_x = l_text_x + 8;
    for _ in 0..2 {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: bravo_x,
            row: body_top,
            modifiers: KeyModifiers::NONE,
        });
    }
    let sel = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .selection
        .expect("double-click must produce a word selection");
    assert!(sel.has_area(), "word selection must span >0 chars");
    let _ = app.handle_key(key(KeyCode::Char('c'), KeyModifiers::SUPER));
    let got = crate::clipboard::read_string()
        .expect("Cmd+C after double-click must put the word on the clipboard");
    assert_eq!(
        got, "bravo",
        "double-click + Cmd+C must copy the clicked word"
    );

    // Selecting "alpha" highlights every other occurrence in the diff.
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.select_word_at(crate::widgets::diff::DiffSide::Left, 0, 0);
        assert_eq!(diff.selection_text().as_deref(), Some("alpha"));
    }
    let buf = draw_buffer(&mut app, 140, 50);
    let occurrence = app.theme.ui(Color::Rgb(0x37, 0x61, 0x8e));
    let occ_cells = count_bg(&buf, occurrence);
    assert!(
        occ_cells >= 10,
        "selecting 'alpha' must highlight all other occurrences; got only {occ_cells} cells"
    );
}

/// Diff tab lifecycle: a `diff://` link records one Go-Back entry, opening one
/// of its files opens beside the diff and reuses that tab, Enter jumps to the
/// file/line under the caret, and Cmd+W closes the diff tab.
#[test]
fn diff_tab_open_enter_go_back_and_close() {
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin.rs");
    let left = tmp.path().join("left.rs");
    let right = tmp.path().join("right.rs");
    std::fs::write(&origin, "fn main() {}\nlet x = 1;\n").unwrap();
    std::fs::write(&left, "fn left() {}\n").unwrap();
    std::fs::write(&right, "fn right() {}\n").unwrap();

    // A `diff://` link is ONE jump so one Back returns to the click location.
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&origin).unwrap();
    app.editor.cursor_row = 1;
    app.editor.cursor_col = 4;
    let lref = crate::file_ref::FileRef {
        path: left.to_string_lossy().into_owned(),
        line: 1,
        column: None,
        end_line: None,
    };
    let rref = crate::file_ref::FileRef {
        path: right.to_string_lossy().into_owned(),
        line: 1,
        column: None,
        end_line: None,
    };
    assert!(app.open_side_by_side(&lref, &rref), "both sides open");
    app.nav_back();
    assert_eq!(app.editor.path.as_deref(), Some(origin.as_path()));
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 4));

    // Opening a file whose diff is open opens it beside the diff, and Enter
    // inside the diff jumps to the file/line under the caret.
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "alpha\nbravo\n").unwrap();
    std::fs::write(&b, "alpha\nBRAVO\ncharlie\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    let diff_tab = app.editor.active_index();

    app.editor.open_preview(&a).unwrap();
    assert!(app.editor.diff.is_none(), "must not land back on the diff");
    assert_eq!(app.editor.path.as_deref(), Some(a.as_path()));
    assert_eq!(app.editor.lines[0], "alpha");
    assert_eq!(app.editor.editors.len(), 2, "the diff stays open beside it");
    assert!(app.editor.editors[diff_tab].diff.is_some());
    app.editor.open_preview(&a).unwrap();
    assert_eq!(app.editor.editors.len(), 2, "reuses the file's tab");

    app.editor.select(diff_tab);
    app.focus = Pane::Editor;
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 2, 0);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::SUPER))
        .unwrap();
    assert!(app.editor.diff.is_none(), "Cmd+Enter leaves the diff");
    assert_eq!(app.editor.path.as_deref(), Some(b.as_path()));
    assert_eq!(app.editor.cursor_row, 2, "lands on the 'charlie' line");

    // Cmd+W closes a diff tab instead of being swallowed by handle_diff_key.
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus = Pane::Editor;
    assert!(app.editor.diff.is_some(), "setup: diff must be open");
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::SUPER))
        .unwrap();
    assert!(
        app.editor.diff.is_none(),
        "Cmd+W on a diff view must close the tab"
    );
}

/// #1604: clicking on the right side of a working-tree diff and typing
/// edits the file in place (including letters like `r` in `return` that
/// previously triggered revert-hunk), recomputes the diff live, and Cmd+S
/// saves the change to disk.
#[test]
fn typing_on_right_side_of_working_tree_diff_edits_and_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("m.py");
    let head = "def f(x):\n    y = x + 1\n    return y\n";
    let work = "def f(x):\n    y = x + 2\n    return y\n";
    std::fs::write(&f, work).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor
        .open_head_diff_with_text(PathBuf::from("m.py (HEAD)"), head, &f, true)
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
        root: tmp.path().to_path_buf(),
        rel: String::from("m.py"),
    });
    app.focus_pane(Pane::Editor);
    // Place caret on line 2 (`    y = x + 2`) at end of line on the right side.
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 1, 13);

    // Type text beginning with 'r' (must insert, not open revert confirm!).
    type_keys(&mut app, " # return fix");
    assert!(
        app.editor
            .editors
            .iter()
            .any(|tab| tab.diff.is_none() && tab.dirty)
    );
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(diff.right_is_unsaved);
    assert_eq!(diff.right_lines[1], "    y = x + 2 # return fix");

    // Save via Cmd+S: writes to m.py and clears dirty.
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.editor.dirty);
    assert!(!app.editor.diff.as_ref().unwrap().right_is_unsaved);
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "def f(x):\n    y = x + 2 # return fix\n    return y\n"
    );
}

/// #1604: editing the right side of a two-file compare saves ONLY to the
/// right file, never touching the read-only left file.
#[test]
fn editing_right_side_of_two_file_diff_writes_only_right_file() {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&left, "alpha\nbravo\n").unwrap();
    std::fs::write(&right, "alpha\nBRAVO\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 1, 5);

    type_keys(&mut app, "!");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "charlie");
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        vec!["alpha", "BRAVO!", "charlie"]
    );

    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&left).unwrap(), "alpha\nbravo\n");
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        "alpha\nBRAVO!\ncharlie\n"
    );
}

/// #1604: in-place right-side diff edits mirror into an already-open tab of
/// the same file, and saving from the diff settles the open tab clean too.
#[test]
fn editing_diff_right_side_mirrors_into_open_file_tab() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("shared.rs");
    std::fs::write(&f, "fn main() {}\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.run_command(crate::widgets::command_palette::Command::SplitEditor);
    app.editor
        .open_head_diff_with_text(
            PathBuf::from("shared.rs (HEAD)"),
            "fn main() {}\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::FixedLeft {
        left_text: String::from("fn main() {}\n"),
    });
    app.focus_pane(Pane::Editor);
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 0, 12);

    type_keys(&mut app, " // ok");
    let plain = app
        .editor_layout
        .inactive_groups()
        .flat_map(|g| g.editors.iter())
        .find(|e| e.diff.is_none() && e.path.as_deref() == Some(f.as_path()))
        .expect("plain text tab must stay open in the other group");
    assert_eq!(plain.lines, vec!["fn main() {} // ok"]);
    assert!(plain.dirty);

    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.editor.dirty);
    let plain = app
        .editor_layout
        .inactive_groups()
        .flat_map(|g| g.editors.iter())
        .find(|e| e.diff.is_none() && e.path.as_deref() == Some(f.as_path()))
        .expect("plain text tab still open");
    assert!(!plain.dirty);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "fn main() {} // ok\n");

    let id = plain.tab_id;
    type_keys(&mut app, "!");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(app.editor.tab_id, id);
    assert_eq!(app.editor.lines, ["fn main() {} // ok!"]);
    assert!(app.editor.dirty);
}

/// #1604: undo, redo, backspace, delete, and bracketed paste work on the
/// editable right side, and undoing back to the clean state clears dirty.
#[test]
fn diff_right_side_supports_undo_redo_backspace_delete_and_paste() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "hello\n").unwrap();
    std::fs::write(&b, "hello\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 0, 5);

    app.handle_paste(" world");
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        vec!["hello world"]
    );
    assert!(app.editor.diff.as_ref().unwrap().right_is_unsaved);

    app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        vec!["hello worl"]
    );

    // Undo backspace -> "hello world", undo paste -> "hello" (clean again).
    app.handle_key(key(KeyCode::Char('z'), KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        vec!["hello world"]
    );
    app.handle_key(key(KeyCode::Char('z'), KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, vec!["hello"]);
    assert!(
        !app.editor.diff.as_ref().unwrap().right_is_unsaved,
        "undoing back to open state must clear dirty"
    );

    // Redo restores paste.
    app.handle_key(key(
        KeyCode::Char('z'),
        KeyModifiers::SUPER | KeyModifiers::SHIFT,
    ))
    .unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        vec!["hello world"]
    );
    assert!(app.editor.diff.as_ref().unwrap().right_is_unsaved);
    app.handle_key(key(KeyCode::Home, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Delete, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        ["ello world"]
    );
    app.handle_key(key(KeyCode::F(7), KeyModifiers::NONE))
        .unwrap();
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());
}

/// #1604: left side and read-only git-command diffs stay read-only and show a
/// status hint instead of silently swallowing typed keys.
#[test]
fn typing_on_left_side_or_readonly_diff_shows_hint_and_keeps_text_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "old\n").unwrap();
    std::fs::write(&b, "new\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);

    // Caret on Left side: read-only hint, left_lines untouched.
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Left, 0, 0);
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().left_lines, vec!["old"]);
    assert!(
        app.status.contains("read-only"),
        "expected read-only hint, got: {:?}",
        app.status
    );

    // Read-only GitCommand diff: right side refuses typing with a hint.
    app.editor.diff.as_mut().unwrap().source = crate::widgets::diff::DiffSource::GitCommand {
        root: tmp.path().to_path_buf(),
        kind: crate::widgets::diff::GitDiffKind::Staged,
    };
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(crate::widgets::diff::DiffSide::Right, 0, 0);
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, vec!["new"]);
    assert!(
        app.status.contains("read-only"),
        "expected read-only hint, got: {:?}",
        app.status
    );
}

/// Unsaved data stays in the normal editor through a watcher event,
/// an explicit Save conflict and closing the comparison itself.
#[test]
fn diff_edit_refuses_external_overwrite_and_preserves_open_buffer() {
    use crate::widgets::diff::DiffSide;
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("old.txt");
    let b = tmp.path().join("current.txt");
    std::fs::write(&a, "old\n").unwrap();
    std::fs::write(&b, "current\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&b).unwrap();
    app.editor.insert_char('!');
    app.open_diff_across_groups(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);
    let comparison = app.editor.active_index();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(DiffSide::Right, 0, 8);
    type_keys(&mut app, " edit");
    assert_eq!(app.unsaved_count(), 1);
    assert_eq!(app.editor.editors[0].lines, ["!current edit"]);
    std::fs::write(&b, "external rewrite\n").unwrap();
    app.refresh_open_diff_views(false, &[], &[b.clone()].into_iter().collect());
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        ["!current edit"]
    );
    app.save();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "external rewrite\n");
    assert!(
        app.editor.diff.is_none() && app.editor.dirty,
        "{}",
        app.status
    );
    assert!(app.force_save_armed, "{}", app.status);
    app.request_close_tab(comparison);
    assert_eq!(app.editor.tab_count(), 1);
    assert_eq!(app.editor.lines, ["!current edit"]);
    assert!(app.editor.dirty);
}

/// A dragged selection maps through the aligned rows. Drop a line on
/// Enter with auto indentation, then check the normal save path keeps CRLF.
#[test]
fn diff_edit_selection_auto_indent_and_crlf_round_trip() {
    use crate::widgets::diff::{DiffSide, DiffWhitespace};
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("old.py");
    let b = tmp.path().join("current.py");
    std::fs::write(&a, "if ok:\n    ping()\n").unwrap();
    std::fs::write(&b, "if valid:\r\n    ping()\r\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);
    let diff = app.editor.diff.as_mut().unwrap();
    diff.set_whitespace_mode(DiffWhitespace::All);
    diff.start_selection(DiffSide::Right, 0, 3);
    diff.extend_selection_to(0, 8);
    type_keys(&mut app, "ready");
    app.handle_key(key(KeyCode::End, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "pass");
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.ws_mode, DiffWhitespace::All);
    assert_eq!(diff.right_lines, ["if ready:", "    pass", "    ping()"]);
    app.save();
    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "if ready:\r\n    pass\r\n    ping()\r\n"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());
}

/// A file can change between opening a comparison and the first edit.
/// Never apply an offset from stale text to the newly loaded file.
#[test]
fn diff_edit_stale_click_refreshes_without_applying_the_keystroke() {
    use crate::widgets::diff::DiffSide;
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .start_selection(DiffSide::Right, 0, 0);
    std::fs::write(&b, "replaced").unwrap();
    type_keys(&mut app, "x");
    assert!(app.status.contains("changed"), "{}", app.status);
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, ["replaced"]);
    assert_eq!(app.unsaved_count(), 0);
    let comparison = app.editor.active_index();
    app.editor.select(1);
    app.editor.insert_char('!');
    app.editor.select(comparison);
    assert!(app.sync_active_diff_buffer());
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, ["!replaced"]);
    assert!(!app.sync_active_diff_buffer());
    app.editor.close_tab(1);
    assert!(app.sync_active_diff_buffer());
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, ["replaced"]);
}

#[test]
fn diff_edit_cut_skips_deletion_gaps_and_respects_typing_preferences() {
    use crate::widgets::diff::DiffSide;
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("old.rs");
    let b = tmp.path().join("new.rs");
    std::fs::write(&a, "alpha\nremoved\nbeta\n").unwrap();
    std::fs::write(&b, "alpha\nbeta\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.auto_close_pairs = false;
    app.editor.open_diff(&a, &b).unwrap();
    app.focus_pane(Pane::Editor);

    // Cut across right-side lines `alpha` and `beta` separated by a deletion gap:
    // the clipboard gets the real buffer text ("alpha\nbeta"), not "alpha\n\nbeta".
    let (row_a, row_b) = {
        let diff = app.editor.diff.as_ref().unwrap();
        (diff.right_display_row(0), diff.right_display_row(1))
    };
    assert!(row_b > row_a + 1, "expected a deletion gap between lines");
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.start_selection(DiffSide::Right, row_a, 0);
        diff.extend_selection_to(row_b, 4);
    }
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.clipboard_text().as_deref(), Some("alpha\nbeta"));
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, [""]);
    app.handle_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        ["alpha", "beta"]
    );

    // Typing '(' with auto_close_pairs disabled inserts only '(' into the
    // freshly created backing buffer instead of auto-closing to "()".
    type_keys(&mut app, "(");
    assert_eq!(
        app.editor.diff.as_ref().unwrap().right_lines,
        ["alpha", "beta("]
    );
}

/// Diff keyboard (Up/Down/PageUp/PageDown/Home/End/Left/Right) and mouse wheel
/// (vertical + horizontal) scrolling and panning.
#[test]
fn diff_keyboard_and_mouse_scrolling_and_panning() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let f1 = tmp.path().join("a.txt");
    let f2 = tmp.path().join("b.txt");
    let pad: String = std::iter::repeat_n('x', 190).collect();
    let left: String = (0..30).map(|i| format!("left-{i:02}-{pad}\n")).collect();
    let right: String = (0..30).map(|i| format!("right-{i:02}-{pad}\n")).collect();
    std::fs::write(&f1, left).unwrap();
    std::fs::write(&f2, right).unwrap();
    app.editor.open_diff(&f1, &f2).unwrap();
    app.editor.last_inner = Rect {
        x: 0,
        y: 0,
        width: 80,
        height: 12,
    };
    app.editor.last_area = Rect {
        x: 0,
        y: 0,
        width: 80,
        height: 20,
    };
    app.editor.last_full_area = app.editor.last_area;
    app.focus_pane(Pane::Editor);

    // Vertical keyboard scroll (page = 10 for inner height 12).
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 1);
    app.handle_key(key(KeyCode::PageDown, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 11);
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 10);
    app.handle_key(key(KeyCode::PageUp, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 0);
    app.handle_key(key(KeyCode::End, KeyModifiers::NONE))
        .unwrap();
    let total = app.editor.diff.as_ref().unwrap().rows.len();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, total);
    app.handle_key(key(KeyCode::Home, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 0);

    // Horizontal keyboard panning; vertical Down still scrolls vertically.
    app.handle_key(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll_x, 4);
    app.handle_key(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll_x, 8);
    app.handle_key(key(KeyCode::Left, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll_x, 4);
    let before_y = app.editor.diff.as_ref().unwrap().scroll;
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.as_ref().unwrap().scroll >= before_y);
    app.editor.diff.as_mut().unwrap().scroll = 0;
    app.editor.diff.as_mut().unwrap().scroll_x = 0;

    // Mouse vertical and horizontal wheels.
    for (kind, want_y, want_x) in [
        (MouseEventKind::ScrollDown, 3, 0),
        (MouseEventKind::ScrollUp, 0, 0),
        (MouseEventKind::ScrollRight, 0, 4),
        (MouseEventKind::ScrollLeft, 0, 0),
    ] {
        app.handle_mouse(MouseEvent {
            kind,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::NONE,
        });
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!((diff.scroll, diff.scroll_x), (want_y, want_x), "{kind:?}");
    }
}

/// Compare-anchor shortcuts (Cmd+K S, Ctrl+D toggle/compare) and comparing an
/// unsaved buffer against a file on disk.
#[test]
fn compare_anchor_chords_and_unsaved_buffer_diff() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "alpha\nbravo\n").unwrap();
    std::fs::write(&b, "alpha\nBRAVO\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // Cmd+K then S selects the active editor file for compare.
    app.editor.path = Some(a.clone());
    app.handle_key(key(KeyCode::Char('k'), KeyModifiers::SUPER))
        .unwrap();
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.cmd_k_leader.is_none(), "chord consumes armed leader");
    assert_eq!(app.compare_anchor.as_deref(), Some(a.as_path()));

    // Ctrl+D on the already-anchored file toggles the anchor off.
    let a_idx = app.tree.nodes.iter().position(|n| n.path == a).unwrap();
    let b_idx = app.tree.nodes.iter().position(|n| n.path == b).unwrap();
    app.tree.selected = a_idx;
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.compare_anchor.is_none(), "second press toggles off");

    // Ctrl+D on a.txt anchors it, then Ctrl+D on b.txt opens a diff tab.
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.compare_anchor.as_deref(), Some(a.as_path()));
    app.tree.selected = b_idx;
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.compare_anchor.is_none(), "anchor consumed by compare");
    assert!(app.editor.diff.is_some(), "editor must now hold a diff tab");

    // CompareWithSelected diffs an unsaved buffer as it stands vs disk.
    let u = tmp.path().join("u.txt");
    let v = tmp.path().join("v.txt");
    std::fs::write(&u, "x\n").unwrap();
    std::fs::write(&v, "y\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&u).unwrap();
    app.focus_pane(Pane::Editor);
    type_keys(&mut app, "z");
    app.dispatch_menu_action(
        MenuAction::CompareWithSelected {
            anchor: u,
            other: v,
        },
        tmp.path().to_path_buf(),
    );
    let diff = app.editor.diff.as_ref().expect("a diff view is open");
    assert_eq!(diff.left_lines, ["zx"], "unsaved buffer, not disk");
    assert_eq!(diff.right_lines, ["y"], "closed file reads disk");
}

/// 从 Source Control 打开修改文件时停在首个变更 hunk，Alt+Down / Alt+Up
/// 逐个 hunk 跳转（退役的 F7 / Shift+F7 不再跳转），到达最后一个 hunk 后
/// 再按 Alt+Down 停住不回绕（单文件 CHANGES 没有下一个差异文件）。
#[test]
fn source_control_diff_auto_scrolls_and_alt_arrows_stop_at_ends() {
    let tmp = make_committed_repo();
    let original: String = (0..80).map(|i| format!("line {i}\n")).collect();
    std::fs::write(tmp.path().join("seed.txt"), &original).unwrap();
    let _ = git_succeeds(tmp.path(), &["add", "seed.txt"]);
    let _ = git_succeeds(tmp.path(), &["commit", "-q", "-m", "big seed"]);

    // Two hunks: one well past row 0, one near the very bottom inside the
    // clamped viewport region.
    let mut edited: Vec<String> = original.lines().map(str::to_string).collect();
    edited[28] = "edited-28".to_string();
    edited[78] = "edited-78".to_string();
    std::fs::write(tmp.path().join("seed.txt"), edited.join("\n") + "\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "seed.txt")
    });
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "seed.txt")
        .unwrap();
    app.open_source_control_entry(idx);

    let initial_scroll = app
        .editor
        .diff
        .as_ref()
        .expect("opening a Modified entry must build a diff")
        .scroll;
    assert!(
        (23..=28).contains(&initial_scroll),
        "diff must auto-scroll near the first change hunk; saw scroll={initial_scroll}"
    );

    // Small viewport forces render_diff to clamp scroll at the bottom hunk.
    let backend = ratatui::backend::TestBackend::new(120, 24);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    let first_scroll = app.editor.diff.as_ref().unwrap().scroll;
    let body_rows = app.editor.last_inner.height.saturating_sub(2) as usize;
    let centre = (body_rows - 1) / 2;
    assert_eq!(
        first_scroll + centre,
        28,
        "the first laid-out frame centres the first hunk: scroll={first_scroll} centre={centre}"
    );

    // Alt+Down advances to the bottom hunk; render triggers clamp writeback.
    app.handle_editor_key(key(KeyCode::Down, KeyModifiers::ALT));
    term.draw(|f| app.render(f)).unwrap();
    let bottom_scroll = app.editor.diff.as_ref().unwrap().scroll;
    assert!(
        bottom_scroll > first_scroll,
        "Alt+Down must advance to the bottom hunk (first={first_scroll}, bottom={bottom_scroll})"
    );

    // Alt+Up walks back to the prior hunk.
    app.handle_editor_key(key(KeyCode::Up, KeyModifiers::ALT));
    term.draw(|f| app.render(f)).unwrap();
    let prev_scroll = app.editor.diff.as_ref().unwrap().scroll;
    assert!(
        prev_scroll < bottom_scroll,
        "Alt+Up must walk back (bottom={bottom_scroll}, prev={prev_scroll})"
    );

    // Forward to the bottom hunk again, then forward once more stays put:
    // this single-file CHANGES list has no next diff file and the diff no
    // longer wraps to the first hunk.
    app.handle_editor_key(key(KeyCode::Down, KeyModifiers::ALT));
    term.draw(|f| app.render(f)).unwrap();
    app.handle_editor_key(key(KeyCode::Down, KeyModifiers::ALT));
    term.draw(|f| app.render(f)).unwrap();
    let end_scroll = app.editor.diff.as_ref().unwrap().scroll;
    assert_eq!(
        end_scroll, bottom_scroll,
        "forward from the last hunk must stay on it (saw {end_scroll}, expected {bottom_scroll})"
    );

    // The retired F7 / Shift+F7 no longer jump a diff view.
    for retired in [
        key(KeyCode::F(7), KeyModifiers::NONE),
        key(KeyCode::F(7), KeyModifiers::SHIFT),
    ] {
        app.handle_editor_key(retired);
        term.draw(|f| app.render(f)).unwrap();
        assert_eq!(
            app.editor.diff.as_ref().unwrap().scroll,
            bottom_scroll,
            "{retired:?} must not advance a diff hunk"
        );
    }
    // The old Ctrl+Alt+arrows no longer jump a diff hunk either: they may
    // still move the hidden Vim caret one row, but never set the hunk nav
    // anchor or change the diff view's hunk position.
    for retired in [
        key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT),
        key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT),
    ] {
        app.editor.diff.as_mut().unwrap().nav_anchor = None;
        app.handle_editor_key(retired);
        assert!(
            app.editor.diff.as_ref().unwrap().nav_anchor.is_none(),
            "{retired:?} must not jump a diff hunk"
        );
    }
}

/// Inline conflict markers render with distinct tints, refuse outside a block
/// or on non-text tabs, and resolve via the code-action picker in one undo step.
#[test]
fn inline_conflict_rendering_picker_guards_and_undo() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = app_with_open_file(tmp.path(), "a.rs", CONFLICTED_BODY);

    // Tinted backgrounds distinguish ours, theirs, and plain rows.
    let backend = ratatui::backend::TestBackend::new(100, 30);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|frame| app.render(frame)).unwrap();
    let x = app.editor.last_inner.x + app.editor.last_gutter_width as u16 + 1;
    let y0 = app.editor.last_inner.y;
    let buf = term.backend().buffer();
    let bg_at = |dy: u16| buf[(x, y0 + dy)].style().bg;
    assert_ne!(bg_at(2), bg_at(0), "ours row tints vs plain row");
    assert_ne!(bg_at(4), bg_at(0), "theirs row tints vs plain row");
    assert_ne!(bg_at(2), bg_at(4), "ours and theirs tint differently");

    // Outside a conflict block: reports and leaves buffer untouched.
    app.editor.cursor_row = 0;
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptCurrent);
    assert_eq!(app.status, "No merge conflict at the cursor");
    assert_eq!(app.editor.lines.len(), 7, "the buffer is untouched");

    // Inside the theirs section: picker resolves the whole block in one undo step.
    app.editor.cursor_row = 4;
    app.start_code_action();
    assert!(app.list_picker.is_some(), "the merge picker must open");
    app.confirm_list_picker(); // first row = Accept Current
    assert_eq!(app.editor.lines, ["fn main() {", "    ours();", "}"]);
    assert!(app.editor.dirty, "resolving a conflict dirties the buffer");
    assert!(app.editor.undo(), "resolution is one undo step");
    assert_eq!(app.editor.lines.len(), 7, "undo restores the marker block");

    // Non-text tab refuses without consulting a stale conflict cache.
    let png = tmp.path().join("p.png");
    image::RgbaImage::new(1, 1).save(&png).unwrap();
    app.editor.open(&png).unwrap();
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptCurrent);
    assert_eq!(app.status, "Merge conflict actions need a text file");
}

/// F7 / Shift+F7 cycle conflicts with wrap in a plain editor tab, and clicking
/// an inline header accept button resolves that conflict block.
#[test]
fn inline_conflict_f7_cycling_and_header_action_click() {
    use crossterm::event::{MouseButton, MouseEventKind};
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor
        .open_pinned(&tmp.path().join("shared.txt"))
        .unwrap();
    app.focus_pane(Pane::Editor);
    let headers: Vec<usize> = app
        .editor
        .conflicts()
        .iter()
        .map(|b| b.ours_start)
        .collect();
    assert_eq!(headers.len(), 2, "precondition: two conflict blocks");
    app.editor.cursor_row = 0;
    let f7 = |app: &mut App, shift: bool| {
        let mods = if shift {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        app.handle_key(key(KeyCode::F(7), mods)).unwrap();
    };
    f7(&mut app, false);
    assert_eq!(app.editor.cursor_row, headers[0], "first F7 -> conflict 1");
    assert!(app.status.contains("Conflict 1 of 2"), "{:?}", app.status);
    f7(&mut app, false);
    assert_eq!(app.editor.cursor_row, headers[1], "second F7 -> conflict 2");
    f7(&mut app, false);
    assert_eq!(app.editor.cursor_row, headers[0], "F7 wraps to conflict 1");
    f7(&mut app, true);
    assert_eq!(app.editor.cursor_row, headers[1], "Shift+F7 wraps back");

    // Header row renders accept buttons; clicking Accept Incoming resolves block 1.
    app.editor.cursor_row = 0;
    app.editor.scroll = 0;
    let backend = ratatui::backend::TestBackend::new(160, 44);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains(" Accept Current ") && text.contains(" Accept Incoming "),
        "the header row must carry the accept buttons"
    );
    let span = app
        .editor
        .merge_action_spans
        .iter()
        .find(|(_, _, _, res)| *res == crate::merge::Resolution::Incoming)
        .cloned()
        .expect("an incoming action span must be recorded");
    let before = app.editor.conflicts().len();
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        span.1.start,
        span.0,
    ));
    assert_eq!(
        app.editor.conflicts().len(),
        before - 1,
        "clicked block must resolve; status: {:?}",
        app.status
    );
    assert!(app.editor.lines.contains(&String::from("feature-one")));
    assert!(
        app.status.contains("Accepted incoming change"),
        "{:?}",
        app.status
    );
}

/// Taking either the incoming or current side's deletion in a modify/delete
/// conflict removes the file from disk, stages the deletion, and closes its tab.
#[test]
fn taking_either_sides_deletion_removes_the_file() {
    use crate::widgets::command_palette::Command;
    for (incoming_deleted, cmd, check_status_and_tab) in [
        (true, Command::MergeAcceptAllIncoming, true),
        (false, Command::MergeAcceptAllCurrent, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = open_modify_delete(tmp.path(), incoming_deleted);
        app.run_command(cmd);
        app.complete_merge();
        assert!(!tmp.path().join("gone.txt").exists(), "{}", app.status);
        assert_eq!(
            git_stdout_untrimmed(tmp.path(), &["ls-files", "gone.txt"]),
            ""
        );
        if check_status_and_tab {
            assert_eq!(
                git_stdout_untrimmed(tmp.path(), &["status", "--porcelain", "gone.txt"]),
                "D  gone.txt\n"
            );
            assert!(app.status.contains("removed gone.txt"), "{}", app.status);
            assert!(
                app.editor
                    .find_any_tab_with_path(&tmp.path().join("gone.txt"))
                    .is_none(),
                "the tab for the removed file closes"
            );
        }
    }
}

/// Merge editor: F7 / Shift+F7 and Ctrl+Alt+Down / Ctrl+Alt+Up all hop
/// conflicts with wrap. The chords must not fall through to the source-pane
/// scroll (`Alt+Up/Down`), and Shift+F7 from the first conflict wraps to
/// the last instead of collapsing onto the conflict it already sits on.
#[test]
fn merge_editor_ctrl_alt_arrows_and_f7_share_conflict_navigation() {
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert!(app.editor.merge.is_some());
    app.vim.enabled = true;
    let starts: Vec<usize> = app
        .editor
        .merge
        .as_ref()
        .unwrap()
        .conflicts
        .iter()
        .map(|c| c.result_start)
        .collect();
    assert_eq!(starts.len(), 2, "fixture has two conflicts");
    let down = key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let up = key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let ctrl_down = key(KeyCode::Down, KeyModifiers::CONTROL);
    let ctrl_up = key(KeyCode::Up, KeyModifiers::CONTROL);

    app.editor.cursor_row = 0;
    app.handle_key(key(KeyCode::F(7), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, starts[0]);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);

    app.handle_key(ctrl_down).unwrap();
    assert_eq!(
        app.editor.cursor_row, starts[1],
        "Ctrl+Down (Alt dropped) hops to the next conflict"
    );
    app.handle_key(ctrl_up).unwrap();
    assert_eq!(
        app.editor.cursor_row, starts[0],
        "Ctrl+Up (Alt dropped) hops to the previous conflict"
    );
    // The user-reported Shift+F7 encoding `CSI 31~` is decoded by crossterm
    // itself as Shift+F7 now (see the vendor parser test); Croft no longer
    // aliases a bare F14, so F(14) must not hop.
    app.editor.cursor_row = starts[1] + 1;
    app.handle_key(key(KeyCode::F(14), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.editor.cursor_row,
        starts[1] + 1,
        "bare F14 must not hop a merge conflict"
    );
    app.editor.cursor_row = starts[0];

    app.handle_key(down).unwrap();
    assert_eq!(app.editor.cursor_row, starts[1]);
    assert!(app.status.contains("Conflict 2 of 2"), "{}", app.status);
    app.handle_key(up).unwrap();
    assert_eq!(app.editor.cursor_row, starts[0]);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);

    app.handle_key(key(KeyCode::F(7), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, starts[1]);
    app.handle_key(key(KeyCode::F(7), KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(app.editor.cursor_row, starts[0]);
    app.handle_key(key(KeyCode::F(7), KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(
        app.editor.cursor_row, starts[1],
        "Shift+F7 at the first conflict wraps to the last"
    );
    app.handle_key(up).unwrap();
    assert_eq!(app.editor.cursor_row, starts[0]);

    // Ctrl+Alt+Shift+Down is not a conflict hop or a source-pane scroll:
    // it falls through to the editor's column selection.
    app.editor.cursor_row = starts[0];
    app.editor.cursor_col = 0;
    app.handle_key(key(
        KeyCode::Down,
        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
    ))
    .unwrap();
    assert_eq!(
        app.editor.cursor_row,
        starts[0] + 1,
        "column selection moves the head, not to the next conflict"
    );
    assert!(
        app.editor.has_multi_cursor(),
        "Ctrl+Alt+Shift+Down must start column selection"
    );
    assert!(
        app.status.contains("Conflict 1 of 2"),
        "column selection must not rewrite the conflict status: {}",
        app.status
    );
}

/// In a plain editor buffer with conflict markers, Ctrl+Alt+Down / Up (and
/// macOS Cmd+Opt) hop conflicts exactly like F7 / Shift+F7, skip the block
/// under the caret, leave Ctrl+Alt+Shift+* to column selection and yield to
/// Vim's half-typed command/search/pending input.
#[test]
fn inline_conflict_ctrl_alt_arrows_match_f7_and_yield_to_vim_input() {
    use crate::vim::VimMode;

    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor
        .open_pinned(&tmp.path().join("shared.txt"))
        .unwrap();
    app.focus_pane(Pane::Editor);
    assert!(app.editor.diff.is_none() && app.editor.merge.is_none());
    let headers: Vec<usize> = app
        .editor
        .conflicts()
        .iter()
        .map(|b| b.ours_start)
        .collect();
    assert_eq!(headers.len(), 2, "precondition: two conflict blocks");
    let (first, second) = (headers[0], headers[1]);
    let down = key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let up = key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let ctrl_down = key(KeyCode::Down, KeyModifiers::CONTROL);
    let ctrl_up = key(KeyCode::Up, KeyModifiers::CONTROL);
    let cmd_opt_down = key(KeyCode::Down, KeyModifiers::SUPER | KeyModifiers::ALT);
    let cmd_opt_up = key(KeyCode::Up, KeyModifiers::SUPER | KeyModifiers::ALT);
    let f7 = key(KeyCode::F(7), KeyModifiers::NONE);
    let shift_f7 = key(KeyCode::F(7), KeyModifiers::SHIFT);

    // Non-Vim first: Ctrl+Alt+Down used to fall through to Add Cursor here.
    app.editor.cursor_row = 0;
    app.handle_key(down).unwrap();
    assert_eq!(app.editor.cursor_row, first);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);
    app.handle_key(cmd_opt_down).unwrap();
    assert_eq!(app.editor.cursor_row, second);
    assert!(app.status.contains("Conflict 2 of 2"), "{}", app.status);
    app.editor.cursor_row = second + 1;
    app.handle_key(up).unwrap();
    assert_eq!(
        app.editor.cursor_row, first,
        "Ctrl+Alt+Up from inside block 2 skips it"
    );
    app.editor.cursor_row = second + 1;
    app.handle_key(cmd_opt_up).unwrap();
    assert_eq!(
        app.editor.cursor_row, first,
        "Cmd+Opt+Up from inside block 2 skips it"
    );
    app.editor.cursor_row = first + 1;
    app.handle_key(shift_f7).unwrap();
    assert_eq!(
        app.editor.cursor_row, second,
        "Shift+F7 from inside block 1 wraps to block 2"
    );

    // Plain Ctrl+Down/Up (the Alt-dropped encoding) hop the same conflicts.
    app.editor.cursor_row = 0;
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(app.editor.cursor_row, first);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);
    app.editor.cursor_row = first + 1;
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(app.editor.cursor_row, second);
    app.editor.cursor_row = second + 1;
    app.handle_key(ctrl_up).unwrap();
    assert_eq!(app.editor.cursor_row, first);

    // The user-reported Shift+F7 encoding `CSI 31~` is decoded by crossterm
    // itself as Shift+F7 now (vendor parser test); a bare F14 no longer
    // aliases to it in Croft and must not hop a conflict.
    app.editor.cursor_row = second + 1;
    app.handle_key(key(KeyCode::F(14), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.editor.cursor_row,
        second + 1,
        "bare F14 must not hop an inline conflict"
    );

    // Vim on: the same keys work in Normal mode; Ctrl+Alt+Shift+Down is
    // still column selection and does not hop.
    app.vim.enabled = true;
    app.editor.cursor_row = second;
    app.handle_key(f7).unwrap();
    assert_eq!(app.editor.cursor_row, first);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);
    app.handle_key(ctrl_alt_shift_down()).unwrap();
    assert_eq!(
        app.editor.cursor_row,
        first + 1,
        "column selection moves the head, not to the next conflict"
    );
    assert!(app.editor.has_multi_cursor());
    assert!(
        app.status.contains("Conflict 1 of 2"),
        "column selection must not rewrite the conflict status: {}",
        app.status
    );
    app.editor.collapse_carets();
    app.editor.clear_selection();

    // Vim half-typed input owns F7 / Shift+F7 / Ctrl+Alt+Up/Down too.
    app.editor.cursor_row = second;
    app.handle_key(f7).unwrap();
    assert_eq!(app.editor.cursor_row, first);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);
    type_char(&mut app, ':');
    assert_eq!(app.vim.mode(), VimMode::Command);
    for k in [
        f7,
        shift_f7,
        down,
        up,
        ctrl_down,
        ctrl_up,
        cmd_opt_down,
        cmd_opt_up,
    ] {
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Command);
        assert_eq!(
            app.editor.cursor_row, first,
            "no conflict hop while the `:` line is open"
        );
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    type_char(&mut app, '/');
    assert_eq!(app.vim.mode(), VimMode::Search);
    for k in [
        f7,
        shift_f7,
        down,
        up,
        ctrl_down,
        ctrl_up,
        cmd_opt_down,
        cmd_opt_up,
    ] {
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Search);
        assert_eq!(
            app.editor.cursor_row, first,
            "no conflict hop while the `/` line is open"
        );
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    for k in [
        f7,
        shift_f7,
        down,
        up,
        ctrl_down,
        ctrl_up,
        cmd_opt_down,
        cmd_opt_up,
    ] {
        type_char(&mut app, 'f');
        assert!(app.vim.has_pending(), "f arms the find-char prefix");
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Normal);
        assert!(
            !app.vim.has_pending(),
            "the chord must be left to Vim, not hop"
        );
        assert_eq!(app.editor.cursor_row, first);
    }
}

fn ctrl_alt_shift_down() -> KeyEvent {
    key(
        KeyCode::Down,
        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
    )
}

/// While Vim is halfway through a command (`:`, `/` or a pending prefix),
/// the merge editor's conflict-navigation keys belong to Vim's input and
/// must not hop the Result.
#[test]
fn merge_editor_navigation_yields_to_vim_input() {
    use crate::vim::VimMode;

    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert!(app.editor.merge.is_some());
    app.vim.enabled = true;
    let starts: Vec<usize> = app
        .editor
        .merge
        .as_ref()
        .unwrap()
        .conflicts
        .iter()
        .map(|c| c.result_start)
        .collect();
    let f7 = key(KeyCode::F(7), KeyModifiers::NONE);
    let shift_f7 = key(KeyCode::F(7), KeyModifiers::SHIFT);
    let ctrl_alt_down = key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let ctrl_alt_up = key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT);
    let ctrl_down = key(KeyCode::Down, KeyModifiers::CONTROL);
    let ctrl_up = key(KeyCode::Up, KeyModifiers::CONTROL);

    // Start on conflict 1 with its status in the bar.
    app.editor.cursor_row = 0;
    app.handle_key(f7).unwrap();
    assert_eq!(app.editor.cursor_row, starts[0]);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);

    // `:` command line: none of the chords jumps or leaves Command mode.
    type_char(&mut app, ':');
    assert_eq!(app.vim.mode(), VimMode::Command);
    for k in [
        f7,
        shift_f7,
        ctrl_alt_down,
        ctrl_alt_up,
        ctrl_down,
        ctrl_up,
    ] {
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Command);
        assert_eq!(
            app.editor.cursor_row, starts[0],
            "no conflict hop while the `:` line is open"
        );
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // `/` search line: same guarantee.
    type_char(&mut app, '/');
    assert_eq!(app.vim.mode(), VimMode::Search);
    for k in [
        f7,
        shift_f7,
        ctrl_alt_down,
        ctrl_alt_up,
        ctrl_down,
        ctrl_up,
    ] {
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Search);
        assert_eq!(
            app.editor.cursor_row, starts[0],
            "no conflict hop while the `/` line is open"
        );
    }
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Pending `f` prefix: the chords cancel the prefix in Vim instead of
    // hopping the Result.
    for k in [
        f7,
        shift_f7,
        ctrl_alt_down,
        ctrl_alt_up,
        ctrl_down,
        ctrl_up,
    ] {
        type_char(&mut app, 'f');
        assert!(app.vim.has_pending(), "f arms the find-char prefix");
        app.handle_key(k).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Normal);
        assert!(
            !app.vim.has_pending(),
            "the chord must be left to Vim, not hop"
        );
        assert_eq!(app.editor.cursor_row, starts[0]);
    }
}

/// Plain Ctrl+Down/Up (the Alt-dropped encoding) hops conflicts like
/// Ctrl+Alt+arrows, but yields to an open completion popup and a live inline
/// ghost. Ctrl+Alt+Down keeps its existing priority over both.
#[test]
fn ctrl_only_conflict_jump_yields_to_completion_and_inline_ghost() {
    let popup = |items: &[&str], path: &std::path::Path| {
        crate::widgets::completion_popup::CompletionPopup::new(
            items
                .iter()
                .map(|label| crate::lsp::CompletionItem {
                    label: (*label).to_string(),
                    ..Default::default()
                })
                .collect(),
            String::new(),
            (0, 0),
            path.to_path_buf(),
            1,
        )
    };
    let ctrl_down = key(KeyCode::Down, KeyModifiers::CONTROL);
    let ctrl_up = key(KeyCode::Up, KeyModifiers::CONTROL);
    let ctrl_alt_down = key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT);

    // --- Marker-only conflict buffer --------------------------------
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor
        .open_pinned(&tmp.path().join("shared.txt"))
        .unwrap();
    app.focus_pane(Pane::Editor);
    app.vim.enabled = false;
    let headers: Vec<usize> = app
        .editor
        .conflicts()
        .iter()
        .map(|b| b.ours_start)
        .collect();
    let (first, second) = (headers[0], headers[1]);

    // Without a popup/ghost the Ctrl-only fallback hops conflicts.
    app.editor.cursor_row = 0;
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(app.editor.cursor_row, first);
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);
    app.editor.cursor_row = first + 1;
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(app.editor.cursor_row, second);
    app.editor.cursor_row = second + 1;
    app.handle_key(ctrl_up).unwrap();
    assert_eq!(app.editor.cursor_row, first);

    // Completion popup open: Ctrl+Down moves the completion selection.
    app.editor.cursor_row = first + 1;
    app.completion.popup = Some(popup(&["one", "two"], &tmp.path().join("shared.txt")));
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(
        app.completion.popup.as_ref().unwrap().selected,
        1,
        "Ctrl+Down must move the completion selection while the popup is open"
    );
    assert_eq!(
        app.editor.cursor_row,
        first + 1,
        "the conflict caret must not move"
    );
    assert!(app.status.contains("Conflict 1 of 2"), "{}", app.status);

    // Ctrl+Alt+Down still hops while the popup is open.
    app.handle_key(ctrl_alt_down).unwrap();
    assert_eq!(app.editor.cursor_row, second);
    assert!(app.status.contains("Conflict 2 of 2"), "{}", app.status);
    app.completion.popup = None;

    // Live inline ghost: Ctrl+Down takes the next suggested line.
    app.status.clear();
    app.editor.cursor_row = first + 1;
    app.editor.cursor_col = app.editor.lines[first + 1].chars().count();
    let seq = app.editor.edit_seq;
    app.editor.ghost = Some(crate::inline_complete::Ghost::insert(
        app.editor.cursor_row,
        app.editor.cursor_col,
        seq,
        String::from("\nGHOST_ONE\nGHOST_TWO"),
    ));
    let rows_before = app.editor.lines.len();
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(
        app.editor.lines.len(),
        rows_before + 1,
        "Ctrl+Down must accept the ghost's next line"
    );
    assert!(
        app.editor.lines.iter().any(|l| l.contains("GHOST_ONE")),
        "the accepted ghost line should be inserted"
    );
    assert_ne!(
        app.editor.cursor_row, second,
        "inline ghost Ctrl+Down must not hop to the next conflict"
    );
    assert!(!app.status.contains("Conflict 2 of 2"), "{}", app.status);

    // Ctrl+Alt+Down still hops with live ghost text.
    let headers: Vec<usize> = app
        .editor
        .conflicts()
        .iter()
        .map(|b| b.ours_start)
        .collect();
    let second_after = headers[1];
    app.handle_key(ctrl_alt_down).unwrap();
    assert_eq!(app.editor.cursor_row, second_after);
    assert!(app.status.contains("Conflict 2 of 2"), "{}", app.status);

    // --- Merge editor Result ----------------------------------------
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert!(app.editor.merge.is_some());
    app.vim.enabled = false;
    let starts: Vec<usize> = app
        .editor
        .merge
        .as_ref()
        .unwrap()
        .conflicts
        .iter()
        .map(|c| c.result_start)
        .collect();

    app.editor.cursor_row = starts[0];
    app.editor.cursor_col = app.editor.lines[starts[0]].chars().count();
    app.completion.popup = Some(popup(&["one", "two"], &tmp.path().join("shared.txt")));
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(
        app.completion.popup.as_ref().unwrap().selected,
        1,
        "Ctrl+Down must move the merge Result completion selection"
    );
    assert_eq!(
        app.editor.cursor_row, starts[0],
        "the merge Result conflict caret must not move"
    );
    app.completion.popup = None;

    let seq = app.editor.edit_seq;
    app.editor.ghost = Some(crate::inline_complete::Ghost::insert(
        app.editor.cursor_row,
        app.editor.cursor_col,
        seq,
        String::from("\nMERGE_GHOST_ONE\nMERGE_GHOST_TWO"),
    ));
    let rows_before = app.editor.lines.len();
    app.handle_key(ctrl_down).unwrap();
    assert_eq!(
        app.editor.lines.len(),
        rows_before + 1,
        "Ctrl+Down must accept the merge Result ghost's next line"
    );
    assert!(
        app.editor
            .lines
            .iter()
            .any(|l| l.contains("MERGE_GHOST_ONE"))
    );
    assert_ne!(
        app.editor.cursor_row, starts[1],
        "inline ghost Ctrl+Down must not hop the merge Result conflicts"
    );

    let row_before = app.editor.cursor_row;
    app.handle_key(ctrl_alt_down).unwrap();
    assert!(
        app.status.contains("Conflict 2 of 2"),
        "Ctrl+Alt+Down must still hop with live ghost text: {}",
        app.status
    );
    assert_ne!(
        app.editor.cursor_row, row_before,
        "Ctrl+Alt+Down must move the merge Result caret to the next conflict"
    );
}

#[test]
fn merge_editor_accepts_toggles_and_manual_edits_update_the_counter() {
    let tmp = tempfile::tempdir().unwrap();
    conflicted_repo(tmp.path());
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let idx = wait_for_conflicted_entry(&mut app);
    app.open_source_control_entry(idx);
    assert!(app.editor.merge.is_some());

    // Accept Current on conflict 1 (cursor already there).
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptCurrent);
    assert_eq!(app.editor.lines[1], "main-one");
    // F7 lands on conflict 2; Accept Combination (Incoming First).
    app.merge_jump(false);
    assert!(app.status.contains("Conflict 2 of 2"), "{:?}", app.status);
    app.run_command(crate::widgets::command_palette::Command::MergeAcceptBothReverse);
    assert_eq!(
        app.editor.lines.join("\n"),
        "alpha\nmain-one\nm1\nm2\nm3\nm4\nm5\nfeature-two\nmain-two\nomega",
        "incoming-first combination splices theirs then ours"
    );
    assert_eq!(app.editor.merge.as_ref().unwrap().resolved_count(), 2);

    // Checkbox toggling: unchecking the only accepted side reverts the
    // region to base and the conflict back to unresolved.
    use crate::merge_editor::{CheckSide, ConflictState};
    app.merge_toggle_side(0, CheckSide::Incoming); // Current -> Both
    assert_eq!(
        app.editor.merge.as_ref().unwrap().conflicts[0].state,
        ConflictState::Both
    );
    assert_eq!(app.editor.lines[1], "main-one");
    assert_eq!(app.editor.lines[2], "feature-one");
    app.merge_toggle_side(0, CheckSide::Current); // Both -> Incoming
    app.merge_toggle_side(0, CheckSide::Incoming); // Incoming -> Unresolved
    let mv = app.editor.merge.as_ref().unwrap();
    assert_eq!(mv.conflicts[0].state, ConflictState::Unresolved);
    assert_eq!(app.editor.lines[1], "base-one", "back to base text");
    assert_eq!(mv.resolved_count(), 1);

    // A manual edit inside the region marks it manually resolved.
    let row = app.editor.merge.as_ref().unwrap().conflicts[0].result_start;
    app.editor.cursor_row = row;
    app.editor.cursor_col = 0;
    app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE))
        .unwrap();
    app.merge_view_sync();
    let mv = app.editor.merge.as_ref().unwrap();
    assert_eq!(mv.conflicts[0].state, ConflictState::Manual);
    assert_eq!(mv.resolved_count(), 2, "manual edits count as resolved");

    // Base pane toggle.
    assert!(!app.editor.merge.as_ref().unwrap().show_base);
    app.run_command(crate::widgets::command_palette::Command::MergeToggleBase);
    assert!(app.editor.merge.as_ref().unwrap().show_base);
    assert_eq!(app.status, "Base pane shown");
}

/// Marker-only merge editor synthesis, undo back to markers, 100-column pane
/// rendering, checkbox clicks, and labelled accept buttons (#1169).
#[test]
fn merge_editor_marker_synthesis_rendering_checkbox_and_accept_buttons() {
    use crate::merge_editor::ConflictState;
    use crate::widgets::command_palette::Command;
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("plain.txt");
    std::fs::write(
        &plain,
        "top\n<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> other\nbottom\n",
    )
    .unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&plain).unwrap();
    app.focus_pane(Pane::Editor);
    app.run_command(Command::MergeOpenEditor);

    let mv = app.editor.merge.as_ref().expect("marker synthesis worked");
    assert!(mv.from_markers);
    assert_eq!(mv.conflicts.len(), 1);
    assert_eq!(mv.conflicts[0].ours, ["mine"]);
    assert_eq!(mv.conflicts[0].theirs, ["yours"]);
    assert!(
        !app.editor.lines.iter().any(|l| l.starts_with("<<<<<<<")),
        "the Result holds no markers"
    );

    let screen = |term: &ratatui::Terminal<ratatui::backend::TestBackend>| {
        let buf = term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // Render at 100 columns: panes, counter, and checkboxes.
    let mut term100 = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term100.draw(|f| app.render(f)).unwrap();
    let text = screen(&term100);
    for needle in [
        "MERGE",
        "0/1 conflict resolved",
        "CURRENT (yours)",
        "INCOMING (theirs)",
        "RESULT (editable)",
        "[ ]",
    ] {
        assert!(text.contains(needle), "{needle:?} missing:\n{text}");
    }
    assert_eq!(
        app.editor.merge.as_ref().unwrap().check_spans.len(),
        2,
        "one checkbox per source pane"
    );

    // #1169: labelled accept buttons sit above the conflict alongside `[ ]`.
    let mut term160 = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 60)).unwrap();
    term160.draw(|f| app.render(f)).unwrap();
    let text = screen(&term160);
    for label in [" Accept Current ", " Accept Incoming ", " Accept Both "] {
        assert!(text.contains(label), "{label:?} must be painted:\n{text}");
    }
    assert!(text.contains("[ ]"), "checkboxes stay beside the buttons");

    // Clicking the Current checkbox accepts Current (re-draw at 100x30 first
    // so check_spans match the rendered coordinates).
    term100.draw(|f| app.render(f)).unwrap();
    let (y, xs, idx, _) = app.editor.merge.as_ref().unwrap().check_spans[0].clone();
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: xs.start,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.editor.merge.as_ref().unwrap().conflicts[idx].state,
        ConflictState::Current
    );
    assert_eq!(app.editor.lines[1], "mine");

    // Clicking the Accept Incoming button resolves to Incoming and ticks it.
    term160.draw(|f| app.render(f)).unwrap();
    let (y, xs, idx, _) = app
        .editor
        .merge
        .as_ref()
        .unwrap()
        .action_spans
        .iter()
        .find(|(_, _, _, s)| *s == ConflictState::Incoming)
        .cloned()
        .expect("the incoming pane records its Accept Incoming button");
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: xs.start,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        app.editor.merge.as_ref().unwrap().conflicts[idx].state,
        ConflictState::Incoming
    );
    assert_eq!(app.editor.lines[1], "yours", "the Result took incoming");
    term160.draw(|f| app.render(f)).unwrap();
    assert!(
        screen(&term160).contains("\u{2713} Accept Incoming"),
        "the button for the active state is ticked"
    );

    // Accept Both + two undos step back through accept and initial transform.
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&plain).unwrap();
    app.focus_pane(Pane::Editor);
    app.run_command(Command::MergeOpenEditor);
    app.run_command(Command::MergeAcceptBoth);
    assert_eq!(app.editor.lines.join("\n"), "top\nmine\nyours\nbottom");
    app.editor.undo();
    app.editor.undo();
    assert!(
        app.editor.lines.iter().any(|l| l.starts_with("<<<<<<<")),
        "the marker buffer is one undo chain away"
    );
}

/// #891: a tab in a source pane takes its cell, so a Makefile recipe is
/// drawn indented under its target rather than flush with it.
#[test]
fn merge_editor_source_panes_draw_a_tab_as_a_cell() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("Makefile"),
        "all:\n<<<<<<< HEAD\n\tmine\n=======\n\tyours\n>>>>>>> other\n",
    )
    .unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor
        .open_pinned(&tmp.path().join("Makefile"))
        .unwrap();
    app.focus_pane(Pane::Editor);
    app.run_command(crate::widgets::command_palette::Command::MergeOpenEditor);
    let backend = ratatui::backend::TestBackend::new(100, 30);
    let mut term = ratatui::Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    let buf = term.backend().buffer().clone();
    let a = buf.area;
    let x_of = |word: &str| {
        (a.y..a.bottom())
            .find_map(|y| {
                (a.x..a.right()).find(|&x| {
                    word.chars().enumerate().all(|(i, c)| {
                        let x = x + i as u16;
                        x < a.right() && buf[(x, y)].symbol() == c.to_string()
                    })
                })
            })
            .unwrap_or_else(|| panic!("{word} is drawn"))
    };
    assert_eq!(
        x_of("mine"),
        x_of("all:") + 4,
        "the recipe sits one Tab Size (4) in"
    );
}

/// #471: open HeadVsWorking and GitCommand::Staged diff views refresh in place
/// on their respective triggers (disk vs git-status/HEAD-moved) while preserving
/// viewport scroll and source metadata.
#[test]
fn open_git_diff_views_follow_working_tree_head_and_index() {
    use crate::widgets::diff::{DiffSource, GitDiffKind};

    let (tmp, f) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    std::fs::write(&f, "one\ntwo\nthree\n").unwrap();
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("seed.txt (HEAD)"),
            "one\ntwo\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(DiffSource::HeadVsWorking {
        root: root.clone(),
        rel: String::from("seed.txt"),
    });
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines.len(), 3);
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));

    // Working file grows: fs trigger rebuilds while keeping scroll and metadata.
    rewrite_later(&f, "one\ntwo\nthree\nfour\nfive\n");
    app.editor.diff.as_mut().unwrap().scroll = 1;
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    let d = app.editor.diff.as_ref().unwrap();
    assert_eq!(d.right_lines, ["one", "two", "three", "four", "five"]);
    assert_eq!(d.left_lines, ["one", "two"], "HEAD side untouched");
    assert_eq!(d.scroll, 1, "viewport kept");
    assert!(d.left_is_git_head);
    assert!(matches!(d.source, DiffSource::HeadVsWorking { .. }));
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));

    // Commit moves HEAD: only a git-status drain reporting THIS root re-reads HEAD.
    git_ok(&root, &["add", "."]);
    git_ok(&root, &["commit", "-m", "grow", "--quiet"]);
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));
    assert!(!app.refresh_open_diff_views(true, &[], &no_paths()));
    assert!(app.refresh_open_diff_views(true, std::slice::from_ref(&root), &no_paths()));
    let d = app.editor.diff.as_ref().unwrap();
    assert_eq!(d.left_lines, d.right_lines, "both sides agree after commit");

    // Staged git-command diff refreshes on git-status triggers only.
    app.editor.close_all();
    let raw = crate::git::diff_staged(&root).unwrap();
    app.editor
        .open_git_diff_side_by_side(std::path::Path::new("git diff --staged"), &raw)
        .unwrap();
    app.tag_open_diff(DiffSource::GitCommand {
        root: root.clone(),
        kind: GitDiffKind::Staged,
    });
    assert!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .right_lines
            .contains(&String::from("(no changes)"))
    );
    std::fs::write(&f, "one\ntwo\nthree\nfour\nfive\nbeta\n").unwrap();
    git_ok(&root, &["add", "seed.txt"]);
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));
    assert!(app.refresh_open_diff_views(true, &[], &no_paths()));
    assert!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .right_lines
            .iter()
            .any(|l| l == "beta")
    );
    assert!(!app.refresh_open_diff_views(true, &[], &no_paths()));
}

/// 提交比较的 GitCommand diff：AgainstCommit 随 git 状态刷新重建，
/// BetweenCommits 重建内容不变时保持视图不动。
#[test]
fn commit_compare_git_command_views_refresh() {
    use crate::widgets::diff::{DiffSource, GitDiffKind};
    let (tmp, f) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    let first = git_stdout(&root, &["rev-parse", "HEAD"]);
    rewrite_later(&f, "one\ntwo\nsecond\n");
    git_ok(&root, &["commit", "-qam", "second"]);
    let second = git_stdout(&root, &["rev-parse", "HEAD"]);

    let mut app = App::new(root.clone()).unwrap();
    let raw = crate::git::diff_against_commit(&root, &second).unwrap();
    app.editor
        .open_git_diff_side_by_side(std::path::Path::new("git diff second"), &raw)
        .unwrap();
    app.tag_open_diff(DiffSource::GitCommand {
        root: root.clone(),
        kind: GitDiffKind::AgainstCommit(second.clone()),
    });
    assert!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .right_lines
            .iter()
            .any(|l| l == "(no changes)")
    );
    rewrite_later(&f, "one\ntwo\nsecond\nworking\n");
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));
    assert!(app.refresh_open_diff_views(true, &[], &no_paths()));
    assert!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .right_lines
            .iter()
            .any(|l| l == "working")
    );
    assert!(!app.refresh_open_diff_views(true, &[], &no_paths()));

    app.editor.close_all();
    let raw = crate::git::diff_between_commits(&root, &first, &second).unwrap();
    app.editor
        .open_git_diff_side_by_side(std::path::Path::new("git diff first..second"), &raw)
        .unwrap();
    app.tag_open_diff(DiffSource::GitCommand {
        root: root.clone(),
        kind: GitDiffKind::BetweenCommits {
            left: first.clone(),
            right: second.clone(),
        },
    });
    let d = app.editor.diff.as_ref().unwrap();
    assert!(
        d.right_lines.iter().any(|l| l == "second"),
        "{:?}",
        d.right_lines
    );
    assert!(
        d.left_lines.iter().any(|l| l == "two"),
        "{:?}",
        d.left_lines
    );
    assert!(
        !app.refresh_open_diff_views(true, &[], &no_paths()),
        "两 commit diff 重建内容相同则保持视图"
    );
}

/// #471: FixedLeft snapshots, two-file diffs, and diffs in inactive splits all
/// refresh from disk while leaving the active diff's find/anchor untouched and
/// recomputing a background diff's find band in place.
#[test]
fn snapshot_two_file_and_background_split_diffs_refresh_and_preserve_find() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    let c = tmp.path().join("c.txt");
    let d = tmp.path().join("d.txt");
    let plain = tmp.path().join("plain.txt");
    std::fs::write(&a, "x\n").unwrap();
    std::fs::write(&b, "x\nneedle\n").unwrap();
    std::fs::write(&c, "p\n").unwrap();
    std::fs::write(&d, "p\nneedle\n").unwrap();
    std::fs::write(&plain, "hi\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();

    // FixedLeft snapshot: left never changes and cannot stage.
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("b.txt (local snapshot)"),
            "x\n",
            &b,
            false,
        )
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::FixedLeft {
        left_text: String::from("x\n"),
    });
    rewrite_later(&b, "x\nneedle\nz\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    let dd = app.editor.diff.as_ref().unwrap();
    assert_eq!(dd.right_lines, ["x", "needle", "z"]);
    assert_eq!(dd.left_lines, ["x"]);
    assert!(!dd.left_is_git_head);

    // Two real files: left side moving rebuilds and keeps left_is_real_file.
    app.editor.close_all();
    app.editor.open_diff(&a, &b).unwrap();
    let targets = app.polled_open_file_paths();
    assert!(targets.contains(&a) && targets.contains(&b));
    rewrite_later(&a, "x\nw\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    let dd = app.editor.diff.as_ref().unwrap();
    assert_eq!(dd.left_lines, ["x", "w"]);
    assert!(dd.left_is_real_file);
    assert!(!app.refresh_open_diff_views(false, &[], &no_paths()));

    // Give the a/b diff an active find match, then park it in an inactive split.
    app.open_editor_find();
    app.diff_find_set_query(String::from("needle"));
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_some());
    app.split_editor();
    app.editor.open_diff(&c, &d).unwrap();
    app.open_editor_find();
    app.diff_find_set_query(String::from("needle"));
    app.editor.diff.as_mut().unwrap().nav_anchor = Some(0);
    let active_before = app.editor.diff.as_ref().unwrap().clone();
    assert!(active_before.find.active.is_some());

    // Rebuilding the background split's diff leaves the active diff's anchor,
    // scroll, and active match alone, while refreshing the background diff's
    // lines and find band in place.
    rewrite_later(&b, "x\nstill a needle\nmore\nfourth\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    let active_after = app.editor.diff.as_ref().unwrap();
    assert_eq!(active_after.nav_anchor, Some(0));
    assert_eq!(active_after.scroll, active_before.scroll);
    assert_eq!(active_after.find.active, active_before.find.active);

    // Also verify when the focused split holds a plain file instead of a diff.
    app.editor.open_pinned(&plain).unwrap();
    assert!(app.editor.diff.is_none());
    rewrite_later(&b, "x\nstill a needle\nmore\nfourth\nfifth\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    let mut seen = 0;
    for group in app.editor_layout.inactive_groups_mut() {
        for ed in &group.editors {
            if let Some(bg) = ed.diff.as_ref().filter(|bg| bg.right_path == b) {
                seen += 1;
                assert_eq!(bg.right_lines.len(), 5, "inactive split diff refreshed");
                assert_eq!(bg.find.needle.as_deref(), Some("needle"));
                assert!(bg.find.active.is_some(), "find band recomputed in place");
            }
        }
    }
    assert!(seen >= 1, "background split still holds the diff");
}

#[test]
fn a_head_diff_tagged_with_the_repo_toplevel_refreshes_from_a_subdirectory_workspace() {
    // The Source Control opener tags a view with `scm_root()`, the git
    // TOPLEVEL. From a subdirectory workspace that is not the workspace
    // root the drain keys its HEAD-oid bookkeeping on, so `heads_moved`
    // has to record the toplevel (and compare canonically), or a commit
    // never re-reads the HEAD side. This drives the real drain.
    let (tmp, f) = repo_with_seed("one\n");
    let root = tmp.path().to_path_buf();
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let mut app = App::new(sub.clone()).unwrap();
    crate::test_budget::await_spawned(
        crate::test_budget::tests::RESTORED_SHELL_BASE,
        "the git worker's first status",
        || {
            app.try_install_pending_init();
            app.git.status().in_repo
        },
    );
    let scm = app.scm_root();
    assert_ne!(
        scm, sub,
        "precondition: the toplevel is not the workspace root"
    );

    std::fs::write(&f, "one\ntwo\n").unwrap();
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("seed.txt (HEAD)"),
            "one\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
        root: scm,
        rel: String::from("seed.txt"),
    });
    git_ok(&root, &["add", "."]);
    git_ok(&root, &["commit", "-m", "two", "--quiet"]);
    app.active_git_bypass_debounce();
    app.refresh_git_status_debounced();
    crate::test_budget::await_spawned(
        crate::test_budget::tests::RESTORED_SHELL_BASE,
        "the HEAD side to follow the commit through the status drain",
        || {
            app.try_install_pending_init();
            app.editor
                .diff
                .as_ref()
                .is_some_and(|d| d.left_lines == d.right_lines && d.right_lines.len() == 2)
        },
    );
}

#[test]
fn enter_opens_the_files_diff_and_esc_leaves_review() {
    // The cache-dir override is process-global; serialize with the
    // other tests that redirect it.
    let _guard = relay_test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    with_relay_home(home.path(), || {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf()).unwrap();
        app.open_pr_review(crate::widgets::pr_review::tests::sample(), "o/r#579".into());
        let patch = "diff --git a/src/sarif/view.rs b/src/sarif/view.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/sarif/view.rs\n@@ -0,0 +1,2 @@\n+fn a() {}\n+fn b() {}\n";
        app.editor.pr_review.as_mut().unwrap().diff =
            Some(crate::pr_review::split_diff_by_file(patch));
        let pr_tab = app.editor.active_index();
        app.handle_pr_review_key(key(KeyCode::Enter, KeyModifiers::NONE));
        assert!(
            app.editor.diff.is_some(),
            "a diff tab opened: {}",
            app.status
        );
        assert_ne!(app.editor.active_index(), pr_tab, "in its own tab");
        app.editor.select(pr_tab);
        app.handle_pr_review_key(key(KeyCode::Esc, KeyModifiers::NONE));
        assert!(
            (0..app.editor.tab_count()).all(|i| {
                app.editor.select(i);
                app.editor.pr_review.is_none()
            }),
            "Esc leaves review: the PR tab is closed"
        );
    });
}

/// Source Control diff fallbacks: #858 reports git's single `fatal:` line when
/// `HEAD~1` is missing, and a modified binary file still opens without a diff.
#[test]
fn source_control_diff_error_and_binary_fallbacks() {
    // #858: View Changes vs previous on a one-commit repo names git's fatal line.
    let tmp = make_committed_repo();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.view_previous_commit_diff_source_control();
    assert!(app.source_control.commit_feedback_is_error);
    assert_eq!(
        app.status,
        "View Changes vs previous failed: fatal: ambiguous argument 'HEAD~1': unknown revision or path not in the working tree."
    );
    assert_one_line_858(&app);

    // A modified binary file still opens without a diff.
    let (tmp, _) = encoded_repo("blob.bin", b"\x00\xff\x01bin\n", b"\x00\xfemore\n");
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    wait_for_changes(&mut app, |a| {
        a.source_control
            .entries
            .iter()
            .any(|e| e.path == "blob.bin")
    });
    let idx = app
        .source_control
        .entries
        .iter()
        .position(|e| e.path == "blob.bin")
        .unwrap();
    app.open_source_control_entry(idx);
    assert!(app.editor.diff.is_none());
}

/// The disk-conflict prompt starts empty with a discard warning, ignores empty
/// Enter, and keeps unsaved edits if the user keeps typing + Enter or presses Esc.
#[test]
fn disk_conflict_prompt_keeps_unsaved_edits_on_empty_enter_typing_or_escape() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, _) = app_with_a_disk_conflict(tmp.path());
    let prompt = app.input_prompt.as_ref().unwrap();
    assert_eq!(prompt.value, "", "nothing pre-filled for a stray Enter");
    assert!(prompt.title.starts_with("tax.py "), "{}", prompt.title);
    let said = format!(
        "{} {}",
        prompt.placeholder,
        prompt.hint.clone().unwrap_or_default()
    );
    assert!(said.contains("discard"), "{said}");

    // Empty Enter does nothing.
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_some());
    assert!(app.editor.dirty);

    // Typing on into the prompt + Enter keeps unsaved edits.
    type_keys(&mut app, "    print(tax(100))");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none(), "prompt is dismissed");
    assert!(app.editor.lines.join("\n").contains("def tax(amount):"));
    assert!(app.editor.dirty);
    assert!(
        app.status.contains("Kept your unsaved edits"),
        "{}",
        app.status
    );

    // Escape also keeps unsaved edits.
    let tmp2 = tempfile::tempdir().unwrap();
    let (mut app, _) = app_with_a_disk_conflict(tmp2.path());
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none());
    assert!(app.editor.lines.join("\n").contains("def tax(amount):"));
}

/// #1588: a merge editor in an inactive editor group is not backed up to hot exit.
#[test]
fn a_merge_editor_in_another_group_is_not_backed_up_either() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut app, file) = app_with_merge_editor_open(tmp.path());
    let other = tmp.path().join("other.txt");
    std::fs::write(&other, "x\n").unwrap();
    app.run_command(crate::widgets::command_palette::Command::SplitEditor);
    app.editor.open_pinned(&other).unwrap();
    assert!(
        app.editor_layout
            .inactive_groups()
            .any(|g| g.editors.iter().any(|e| e.merge.is_some())),
        "setup: the merge editor is in the other group"
    );
    assert!(
        !app.capture_hot_exit()
            .buffers
            .iter()
            .any(|b| b.tab.path.as_deref() == Some(file.as_path()))
    );
}

/// #993: typing `compare` in the changed-on-disk conflict prompt keeps the
/// unsaved buffer intact and opens a diff of the fresh disk contents against
/// the live dirty buffer; `File: Compare Active File with Saved` and
/// `File: Compare Active File with Clipboard` also open non-destructive diff
/// tabs, and the save refusal points to Compare with the platform save chord.
#[test]
fn compare_active_file_with_saved_clipboard_and_disk_conflict_prompt() {
    use crate::widgets::command_palette::Command;
    let tmp = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        let pipe = tmp.path().join("pipe");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(crate::widgets::editor::read_regular_text_bytes(&pipe).is_err());
        std::fs::remove_file(pipe).unwrap();
    }
    let (mut app, file) = app_with_a_disk_conflict(tmp.path());

    // 1. Typing `compare` in the disk-conflict prompt keeps the dirty buffer
    //    intact and opens a diff tab showing fresh disk text on the left and
    //    the unsaved buffer on the right.
    type_keys(&mut app, "compare");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none(), "conflict prompt dismissed");
    assert_eq!(app.editor.tab_count(), 2, "original dirty tab stays open");
    let diff = app
        .editor
        .diff
        .as_ref()
        .expect("compare opens a side-by-side diff view");
    assert!(
        diff.left_lines
            .iter()
            .any(|l| l.contains("RATE = 0.2  # from the other branch")),
        "left side must read fresh disk contents: {:?}",
        diff.left_lines
    );
    assert!(
        diff.right_lines
            .iter()
            .any(|l| l.contains("def tax(amount):")),
        "right side must show the unsaved buffer: {:?}",
        diff.right_lines
    );
    assert!(diff.right_is_unsaved);

    // Switch back to the dirty tab — unsaved edits are untouched, and Cmd+S
    // refuses with the platform save chord + Compare hint (not a blind close).
    app.editor.select(0);
    assert!(app.editor.dirty);
    assert!(app.editor.lines.join("\n").contains("def tax(amount):"));
    app.save();
    let expected_save = if cfg!(target_os = "macos") {
        "Cmd+S again"
    } else {
        "Ctrl+S again"
    };
    let expected_compare = if cfg!(target_os = "macos") {
        "Cmd+K Cmd+D"
    } else {
        "Ctrl+K Ctrl+D"
    };
    assert!(
        app.status.contains("changed on disk")
            && app.status.contains(expected_save)
            && app.status.contains(expected_compare),
        "unexpected save refusal status: {}",
        app.status
    );

    // 2. Running File: Compare Active File with Saved reuses the existing
    //    diff tab instead of piling up duplicates and reflects newer disk edits.
    std::fs::write(&file, "qty: int = 0\n").unwrap();
    app.run_command(Command::CompareActiveFileWithSaved);
    assert_eq!(
        app.editor.tab_count(),
        2,
        "re-running Compare with Saved reuses its diff tab"
    );
    let diff = app.editor.diff.as_ref().expect("diff tab active");
    assert_eq!(diff.left_lines, vec!["qty: int = 0".to_string()]);
    assert!(
        diff.right_lines
            .iter()
            .any(|l| l.contains("def tax(amount):")),
        "{:?}",
        diff.right_lines
    );

    // 3. File: Compare Active File with Clipboard opens a Clipboard <-> file diff.
    app.editor.select(0);
    app.clipboard_reader = || Some(String::from("clipboard snippet\n"));
    app.run_command(Command::CompareActiveFileWithClipboard);
    assert_eq!(app.editor.tab_count(), 3);
    let clip_diff = app.editor.diff.as_ref().expect("clipboard diff open");
    assert_eq!(clip_diff.left_path, std::path::PathBuf::from("Clipboard"));
    assert_eq!(clip_diff.left_lines, vec!["clipboard snippet".to_string()]);
    assert!(
        clip_diff
            .right_lines
            .iter()
            .any(|l| l.contains("def tax(amount):")),
        "{:?}",
        clip_diff.right_lines
    );
}

/// #993: a clean CRLF buffer is compared in the line endings a save would
/// write, so Compare with Saved on an untouched CRLF file shows no change
/// and no "bytes differ" warning, the same as a dirty buffer would.
#[test]
fn compare_with_saved_matches_an_untouched_crlf_file() {
    use crate::widgets::command_palette::Command;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("win.txt");
    std::fs::write(&file, "alpha\r\nbeta\r\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    assert!(!app.editor.dirty);

    app.run_command(Command::CompareActiveFileWithSaved);
    let diff = app.editor.diff.as_ref().expect("compare opens a diff");
    assert!(!diff.right_is_unsaved);
    assert_eq!(diff.first_change_row(), None, "{:?}", diff.rows);
    assert!(
        !diff.bytes_differ_but_lines_equal,
        "an untouched CRLF buffer matches its file byte for byte"
    );
}

/// #993: `compare` in the changed-on-disk prompt for a CSV edited in the
/// grid refuses instead of diffing the disk against itself, which read as
/// "no changes" while the cell edits were still pending; the edits stay.
#[test]
fn conflict_prompt_compare_refuses_a_sheet_with_pending_cell_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("d.csv");
    std::fs::write(&file, "name,qty\nwidget,3\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    assert!(app.editor.sheet.is_some(), "the CSV opens in the grid");
    app.handle_sheet_key(key(KeyCode::Right, KeyModifiers::NONE));
    type_into_sheet(&mut app, "99");
    app.handle_sheet_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(app.editor.dirty, "the cell edit is pending");
    std::fs::write(&file, "name,qty\nwidget,7\ngadget,5\n").unwrap();
    app.reload_open_file_after_external_change();
    assert!(
        matches!(
            app.input_prompt.as_ref().map(|p| &p.purpose),
            Some(crate::widgets::input_prompt::InputPurpose::ReloadConflict { .. })
        ),
        "the conflict prompt opens"
    );

    type_keys(&mut app, "compare");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.input_prompt.is_none(), "the prompt is answered");
    assert_eq!(app.editor.tab_count(), 1, "no diff tab opens");
    assert!(app.editor.diff.is_none());
    assert!(
        app.status.contains("only text buffers can be compared"),
        "{}",
        app.status
    );
    assert!(app.editor.dirty, "the cell edit is kept");
    let sheet = app.editor.sheet.as_ref().expect("still the grid");
    assert_eq!(sheet.sheets[0].cell(0, 1), "99");
}

/// #993: a format-on-save that lands while Compare with Saved is in front
/// writes the edited buffer, not the diff of the same file, which carries
/// its path but has nothing to save.
#[test]
fn a_pending_format_save_writes_the_buffer_behind_a_compare_with_saved_diff() {
    use crate::widgets::command_palette::Command;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("m.py");
    std::fs::write(&file, "x=1\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.focus_pane(Pane::Editor);
    app.editor.insert_char('y');
    assert!(app.editor.dirty);
    // The save is waiting on its formatter...
    app.save_after_format = Some(file.clone());
    // ...when the user opens Compare with Saved for the same file.
    app.run_command(Command::CompareActiveFileWithSaved);
    assert!(app.editor.diff.is_some(), "the diff is in front");
    assert_eq!(app.editor.path.as_deref(), Some(file.as_path()));

    app.complete_pending_save();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "yx=1\n");
    let buffer = app
        .editor
        .editors
        .iter()
        .find(|e| e.diff.is_none() && e.path.as_deref() == Some(file.as_path()))
        .expect("the buffer tab is still open");
    assert!(!buffer.dirty, "the buffer was saved");
}

/// 标题栏 `◧` / `◨` 两个比较图标的真实鼠标路由：TwoFiles diff 两侧各自与
/// working 同路径文件比较，打开新的 `WorkingCompare` 标签；新标签的图标按
/// 当前显示的两栏推导（左 = 当前快照，右 = 当前 working 文件），不沿用原
/// diff 的其他版本；同一视图重复点击复用标签；working 变化时右侧刷新而左侧
/// 快照不变。
#[test]
fn compare_icons_open_working_views_from_a_two_file_diff() {
    use crate::widgets::diff::{DiffSide, DiffSideSource, DiffSource};
    use crossterm::event::{MouseButton, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&left, "alpha\nbeta\n").unwrap();
    std::fs::write(&right, "alpha\nBETA\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;

    draw(&mut app, 160, 40);
    let left_btn = app.editor.diff_compare_left_button;
    let right_btn = app.editor.diff_compare_right_button;
    assert!(
        left_btn.width > 0 && right_btn.width > 0,
        "宽 diff 标题栏应画出 ◧ ◨ 两个比较图标"
    );
    assert_eq!(
        app.ui_tooltip_at(left_btn.x, left_btn.y),
        Some("Compare left file with working tree")
    );
    assert_eq!(
        app.ui_tooltip_at(right_btn.x, right_btn.y),
        Some("Compare right file with working tree")
    );

    // 点击 ◧：比较左侧文件与 working 中同路径的 left.txt。
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        left_btn.x,
        left_btn.y,
    ));
    assert_eq!(app.editor.tab_count(), 2, "打开新的比较标签，不覆盖原 diff");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));
        assert_eq!(diff.left_path, left);
        assert_eq!(diff.right_path, left);
        assert_eq!(diff.left_lines, ["alpha", "beta"]);
        assert_eq!(diff.right_lines, ["alpha", "beta"]);
        assert!(
            diff.working_compare.is_none(),
            "新视图不沿用原 diff 的显式来源"
        );
        // 图标来源按当前两栏推导：左 = 当前左栏快照，右 = working 文件。
        assert_eq!(
            diff.working_compare_side(DiffSide::Left),
            Some(crate::widgets::diff::DiffCompareSide {
                label: left.clone(),
                working_path: left.clone(),
                source: DiffSideSource::Text(String::from("alpha\nbeta\n")),
            })
        );
        assert_eq!(
            diff.working_compare_side(DiffSide::Right),
            Some(crate::widgets::diff::DiffCompareSide {
                label: left.clone(),
                working_path: left.clone(),
                source: DiffSideSource::File(left.clone()),
            })
        );
    }

    // 新视图标题栏同样画出比较图标；在其上点击 ◨ 比较的是当前右栏
    // （working 的 left.txt）与 working 自身，按标签复用当前视图。
    draw(&mut app, 160, 40);
    assert!(app.editor.diff_compare_left_button.width > 0);
    assert!(app.editor.diff_compare_right_button.width > 0);
    let new_right_btn = app.editor.diff_compare_right_button;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        new_right_btn.x,
        new_right_btn.y,
    ));
    assert_eq!(app.editor.tab_count(), 2, "当前两栏相同的比较复用现有视图");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_path, left);
        assert_eq!(diff.right_path, left);
        assert_eq!(diff.left_lines, ["alpha", "beta"]);
        assert_eq!(diff.right_lines, ["alpha", "beta"]);
    }

    // 回到原 TwoFiles diff 点 ◨：打开左侧为 right.txt 的比较标签。
    app.editor.select(0);
    draw(&mut app, 160, 40);
    let orig_right_btn = app.editor.diff_compare_right_button;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        orig_right_btn.x,
        orig_right_btn.y,
    ));
    assert_eq!(app.editor.tab_count(), 3);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_path, right);
        assert_eq!(diff.right_path, right);
        assert_eq!(diff.left_lines, ["alpha", "BETA"]);
        assert_eq!(diff.right_lines, ["alpha", "BETA"]);
    }

    // 重复打开同一个 (左标签, working 路径) 复用现有标签。
    draw(&mut app, 160, 40);
    let again_btn = app.editor.diff_compare_right_button;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        again_btn.x,
        again_btn.y,
    ));
    assert_eq!(app.editor.tab_count(), 3, "同来源的比较视图复用标签");

    // working 文件在磁盘上变化：WorkingCompare 右侧刷新，左快照保持不变。
    std::fs::write(&right, "alpha\nBETA\ngamma\n").unwrap();
    assert!(app.refresh_open_diff_views(
        false,
        &[],
        &std::collections::BTreeSet::from([right.clone()]),
    ));
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.left_lines, ["alpha", "BETA"], "左栏保持打开时的快照");
    assert_eq!(diff.right_lines, ["alpha", "BETA", "gamma"]);
    assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));

    // 切回最初的 TwoFiles 标签：来源不受影响，标题栏两个图标仍在。
    app.editor.select(0);
    draw(&mut app, 160, 40);
    assert!(matches!(
        app.editor.diff.as_ref().unwrap().source,
        DiffSource::TwoFiles
    ));
    assert!(app.editor.diff_compare_left_button.width > 0);
}

/// WorkingCompare 视图把左侧 hunk 写回右侧 working 文件：目标缺失时递归
/// 建目录并创建 0 字节文件后写入；`u` / `Ctrl+U` 撤销重做；磁盘外部变化、
/// 非 UTF-8 或右侧未保存时拒绝覆盖；无变化行时提示。
#[test]
fn working_compare_revert_hunk_creates_missing_file_and_supports_undo_redo() {
    let tmp = tempfile::tempdir().unwrap();
    let working = tmp.path().join("nested/deep/tracked.txt");
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.focus = Pane::Editor;
    app.editor.open_working_compare_tab(
        PathBuf::from("tracked.txt @ abc"),
        "alpha\nbeta\n",
        &working,
        "",
        tmp.path().to_path_buf(),
    );
    let first_hunk = |app: &App| {
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .first_change_row()
            .expect("视图中应有变化 hunk")
    };

    app.revert_working_compare_hunk_at_row(first_hunk(&app));
    assert!(working.parent().unwrap().is_dir(), "缺失的父目录应递归创建");
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "alpha\nbeta\n");
    assert_eq!(app.status, "Reverted hunk in tracked.txt");
    assert_eq!(app.diff_history_status(), (true, false));

    // u 撤销回 0 字节（视图右侧也回到空、重新出现 hunk），Ctrl+U 重做。
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "");
    assert_eq!(app.status, "Undid: revert hunk in tracked.txt");
    assert_eq!(app.diff_history_status(), (false, true));

    // 磁盘被外部改写：视图有变化 hunk 时拒绝覆盖，保留外部内容。
    std::fs::write(&working, "external\n").unwrap();
    app.revert_working_compare_hunk_at_row(first_hunk(&app));
    assert!(app.status.contains("changed on disk"), "{}", app.status);
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "external\n");
    // 恢复成与视图右侧一致后，Ctrl+U 仍可重做上次写回。
    std::fs::write(&working, "").unwrap();
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "alpha\nbeta\n");
    assert_eq!(app.status, "Redid: revert hunk in tracked.txt");

    // 再撤销回到有 hunk 的状态，检查其它守卫。
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "");

    // 右侧未保存：拒绝写回。
    app.editor.diff.as_mut().unwrap().right_is_unsaved = true;
    app.revert_working_compare_hunk_at_row(first_hunk(&app));
    assert_eq!(
        app.status,
        "Save the file first: hunk actions apply to the file on disk"
    );
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "");
    app.editor.diff.as_mut().unwrap().right_is_unsaved = false;

    // 非 UTF-8 diff：拒绝写回。
    app.editor.diff.as_mut().unwrap().text_encoding = encoding_rs::WINDOWS_1252;
    app.revert_working_compare_hunk_at_row(first_hunk(&app));
    assert!(app.status.contains("UTF-8 files only"), "{}", app.status);
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "");
    app.editor.diff.as_mut().unwrap().text_encoding = encoding_rs::UTF_8;

    // 两侧一致的视图没有变化 hunk：提示，不改磁盘。
    let same = tmp.path().join("same.txt");
    app.editor.open_working_compare_tab(
        PathBuf::from("same.txt"),
        "alpha\n",
        &same,
        "alpha\n",
        tmp.path().to_path_buf(),
    );
    app.revert_working_compare_hunk_at_row(0);
    assert_eq!(app.status, "No change hunk at the cursor");
    assert!(!same.exists(), "无变化 hunk 时不应创建或改写文件");
    assert_eq!(std::fs::read_to_string(&working).unwrap(), "");
}

/// `commit_detail_working_compare` 为 commit 详情 diff 生成真实 Git 版本来源
/// （单 commit 父版本/本版本、两 commit 比较左右端，重命名时左侧用旧路径）；
/// 点击图标沿来源读取历史内容，缺失版本按 0 字节；working 文件缺失时递归
/// 创建；显式 File/Text/Empty 来源与读取错误也按相同语义处理。
#[test]
fn working_compare_git_sources_and_missing_files_open_with_empty_side() {
    use crate::widgets::diff::{
        DiffCompareSide, DiffSide, DiffSideSource, DiffSource, DiffWorkingCompare,
    };
    use crate::widgets::source_control::CommitDetailMode;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    app.focus = Pane::Editor;

    // 当前 diff 不存在比较来源（Static 且无显式 pair）时报错，不打开新视图。
    app.editor.open_working_compare_tab(
        PathBuf::from("string snapshot"),
        "left\n",
        &root.join("new.txt"),
        "right\n",
        root.clone(),
    );
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.source = DiffSource::Static;
        diff.working_compare = None;
    }
    let tabs_before = app.editor.tab_count();
    app.compare_diff_side_with_working(DiffSide::Left);
    assert_eq!(
        app.status,
        "Compare with working tree needs a single-file diff"
    );
    assert_eq!(app.editor.tab_count(), tabs_before);

    // 真实 git 仓库：第一提交 old.txt，第二提交改名为 new.txt。
    git_init(&root);
    std::fs::write(root.join("old.txt"), "v1\n").unwrap();
    git_ok(&root, &["add", "old.txt"]);
    git_ok(&root, &["commit", "-m", "one", "--quiet"]);
    let first = git_stdout(&root, &["rev-parse", "HEAD"]).trim().to_string();
    std::fs::remove_file(root.join("old.txt")).unwrap();
    std::fs::write(root.join("new.txt"), "v2\n").unwrap();
    git_ok(&root, &["add", "-A"]);
    git_ok(&root, &["commit", "-m", "two", "--quiet"]);
    let second = git_stdout(&root, &["rev-parse", "HEAD"]).trim().to_string();

    let mode = CommitDetailMode::Single {
        hash: second.clone(),
        short: String::from("two"),
    };
    let parent_short = git_stdout(&root, &["rev-parse", "--short", &format!("{second}^1")])
        .trim()
        .to_string();
    let pair = crate::app::commit_detail_working_compare(&root, &mode, "new.txt", Some("old.txt"));
    assert_eq!(
        pair.left.label,
        PathBuf::from(format!("old.txt @ {parent_short}")),
        "左标题显示父提交的真实短 hash，而不是 two^1"
    );
    assert_eq!(pair.left.working_path, root.join("old.txt"));
    assert_eq!(
        pair.left.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: format!("{second}^1"),
            rel: String::from("old.txt"),
        }
    );
    assert_eq!(pair.right.label, PathBuf::from("new.txt @ two"));
    assert_eq!(pair.right.working_path, root.join("new.txt"));
    assert_eq!(
        pair.right.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: second.clone(),
            rel: String::from("new.txt"),
        }
    );
    // 空 old_path 回退到当前路径；Compare 模式左右分别用左右 commit 版本。
    let empty_old = crate::app::commit_detail_working_compare(&root, &mode, "new.txt", Some(""));
    assert_eq!(
        empty_old.left.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: format!("{second}^1"),
            rel: String::from("new.txt"),
        }
    );
    let compare_mode = CommitDetailMode::Compare {
        left: first.clone(),
        left_short: String::from("one"),
        right: second.clone(),
        right_short: String::from("two"),
    };
    let compare_pair =
        crate::app::commit_detail_working_compare(&root, &compare_mode, "new.txt", Some("old.txt"));
    assert_eq!(compare_pair.left.label, PathBuf::from("old.txt @ one"));
    assert_eq!(
        compare_pair.left.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: first.clone(),
            rel: String::from("old.txt"),
        }
    );
    assert_eq!(compare_pair.right.label, PathBuf::from("new.txt @ two"));
    assert_eq!(
        compare_pair.right.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: second.clone(),
            rel: String::from("new.txt"),
        }
    );

    // WorkingTree 模式：左栏是 commit 版本，右栏是 working 同路径文件。
    let working_mode = CommitDetailMode::WorkingTree {
        hash: second.clone(),
        short: String::from("two"),
    };
    let working_pair =
        crate::app::commit_detail_working_compare(&root, &working_mode, "new.txt", Some("old.txt"));
    assert_eq!(working_pair.left.label, PathBuf::from("old.txt @ two"));
    assert_eq!(
        working_pair.left.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: second.clone(),
            rel: String::from("old.txt"),
        }
    );
    assert_eq!(
        working_pair.right.label,
        PathBuf::from("new.txt @ working tree")
    );
    assert_eq!(working_pair.right.working_path, root.join("new.txt"));
    assert_eq!(
        working_pair.right.source,
        DiffSideSource::File(root.join("new.txt"))
    );

    // 模拟历史详情 diff：工作区已删除 old.txt；点击 ◧ 读取父版本 old.txt
    // （v1），working 缺失时递归创建 0 字节文件。
    app.editor.open_working_compare_tab(
        PathBuf::from("new.txt @ two"),
        "v2\n",
        &root.join("new.txt"),
        "v2\n",
        root.clone(),
    );
    let orig_tab = app.editor.active_index();
    app.editor.diff.as_mut().unwrap().working_compare = Some(pair.clone());
    assert!(!root.join("old.txt").exists());
    app.compare_diff_side_with_working(DiffSide::Left);
    assert_eq!(std::fs::read_to_string(root.join("old.txt")).unwrap(), "");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(
            diff.left_path,
            PathBuf::from(format!("old.txt @ {parent_short}"))
        );
        assert_eq!(diff.right_path, root.join("old.txt"));
        assert_eq!(diff.left_lines, ["v1"], "从 git 版本读取真实旧文件内容");
        assert!(
            diff.right_lines.is_empty(),
            "缺失的 working 文件按 0 字节处理"
        );
        assert!(matches!(diff.source, DiffSource::WorkingCompare { .. }));
        assert!(
            diff.working_compare.is_none(),
            "新视图不继承原 diff 的显式版本来源"
        );
    }

    // 切回原 diff 点击 ◨ 读取提交版本 new.txt 并与工作区 new.txt 比较。
    app.editor.select(orig_tab);
    app.compare_diff_side_with_working(DiffSide::Right);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_path, PathBuf::from("new.txt @ two"));
        assert_eq!(diff.right_path, root.join("new.txt"));
        assert_eq!(diff.left_lines, ["v2"]);
        assert_eq!(diff.right_lines, ["v2"]);
        assert!(diff.working_compare.is_none());
    }

    // 在这个 commit ↔ working 视图里再点 ◧：应比较当前左栏（提交版本 v2
    // 的快照）与最新 working 内容（v3），而不是原 diff 的父版本 v1；
    // 相同 (标签, working 路径) 复用当前标签。
    std::fs::write(root.join("new.txt"), "v3\n").unwrap();
    let tabs_before = app.editor.tab_count();
    app.compare_diff_side_with_working(DiffSide::Left);
    assert_eq!(app.editor.tab_count(), tabs_before, "同标签复用比较视图");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_path, PathBuf::from("new.txt @ two"));
        assert_eq!(diff.right_path, root.join("new.txt"));
        assert_eq!(
            diff.left_lines,
            ["v2"],
            "左栏保持当前视图快照，而不是跳到父版本 v1"
        );
        assert_eq!(diff.right_lines, ["v3"], "右栏读取 working 最新内容");
        assert_eq!(
            diff.working_compare_side(DiffSide::Left),
            Some(DiffCompareSide {
                label: PathBuf::from("new.txt @ two"),
                working_path: root.join("new.txt"),
                source: DiffSideSource::Text(String::from("v2\n")),
            })
        );
    }
    std::fs::write(root.join("new.txt"), "v2\n").unwrap();

    // 第一提交是根提交（无父版本）且树里没有 new.txt：左来源为 Empty（不报
    // 无法解析 rev 的错误），右来源从 Git 读取该路径缺失 → 按 0 字节处理；
    // working 中的现有 new.txt 保持不变。
    let mode_missing = CommitDetailMode::Single {
        hash: first.clone(),
        short: String::from("one"),
    };
    let missing_pair =
        crate::app::commit_detail_working_compare(&root, &mode_missing, "new.txt", None);
    assert_eq!(missing_pair.left.source, DiffSideSource::Empty);
    assert_eq!(
        missing_pair.left.label,
        PathBuf::from("new.txt @ /dev/null"),
        "根提交没有父版本，左侧标签不指向不存在的 hash^1"
    );
    assert_eq!(missing_pair.right.label, PathBuf::from("new.txt @ one"));
    assert_eq!(
        missing_pair.right.source,
        DiffSideSource::Git {
            root: root.clone(),
            rev: first.clone(),
            rel: String::from("new.txt"),
        }
    );
    app.editor.open_working_compare_tab(
        PathBuf::from("new.txt @ one"),
        "",
        &root.join("new.txt"),
        "v2\n",
        root.clone(),
    );
    let missing_tab = app.editor.active_index();
    app.editor.diff.as_mut().unwrap().working_compare = Some(missing_pair);
    app.compare_diff_side_with_working(DiffSide::Left);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(diff.left_lines.is_empty(), "不存在的 git 版本按 0 字节处理");
        assert_eq!(diff.right_lines, ["v2"], "working 文件已有内容保持不变");
        assert_eq!(
            std::fs::read_to_string(root.join("new.txt")).unwrap(),
            "v2\n"
        );
    }
    // 切回原 diff 点击 ◨：Git 该提交树里没有 new.txt（路径缺失，而非读取
    // 错误）→ 左栏仍按 0 字节处理。
    app.editor.select(missing_tab);
    app.compare_diff_side_with_working(DiffSide::Right);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(
            diff.left_lines.is_empty(),
            "该 git 版本确实没有此路径时按 0 字节处理"
        );
        assert_eq!(diff.right_lines, ["v2"]);
        assert_eq!(
            std::fs::read_to_string(root.join("new.txt")).unwrap(),
            "v2\n"
        );
    }

    // 显式 File(NotFound) 来源：空内容 + 递归创建缺失目录与 0 字节文件。
    let missing = root.join("a/b/c/missing.txt");
    let explicit = DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("missing.txt"),
            working_path: missing.clone(),
            source: DiffSideSource::File(missing.clone()),
        },
        right: DiffCompareSide {
            label: PathBuf::from("snapshot"),
            working_path: missing.clone(),
            source: DiffSideSource::Empty,
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder"),
        "placeholder\n",
        &root.join("new.txt"),
        "v2\n",
        root.clone(),
    );
    app.editor.diff.as_mut().unwrap().working_compare = Some(explicit);
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        missing.is_file() && missing.parent().unwrap().is_dir(),
        "递归创建缺失父目录与 0 字节文件"
    );
    assert_eq!(std::fs::metadata(&missing).unwrap().len(), 0);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_path, PathBuf::from("missing.txt"));
        assert!(diff.left_lines.is_empty());
        assert!(diff.right_lines.is_empty());
    }

    // Text 来源固定文本 + 缺失 working 文件也创建 0 字节。
    let text_working = root.join("text_working.txt");
    let text_pair = DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("saved snapshot"),
            working_path: text_working.clone(),
            source: DiffSideSource::Text(String::from("snapshot\n")),
        },
        right: DiffCompareSide {
            label: PathBuf::from("text_working.txt"),
            working_path: text_working.clone(),
            source: DiffSideSource::File(text_working.clone()),
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder2"),
        "placeholder\n",
        &root.join("new.txt"),
        "v2\n",
        root.clone(),
    );
    app.editor.diff.as_mut().unwrap().working_compare = Some(text_pair);
    app.compare_diff_side_with_working(DiffSide::Left);
    assert_eq!(std::fs::read_to_string(&text_working).unwrap(), "");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_lines, ["snapshot"]);
        assert!(diff.right_lines.is_empty());
    }

    // 读取该侧遇到非 NotFound 错误（路径是目录）：报错且不打开新视图。
    let dir_path = root.join("a");
    let err_pair = DiffWorkingCompare {
        left: DiffCompareSide {
            label: dir_path.clone(),
            working_path: root.join("elsewhere.txt"),
            source: DiffSideSource::File(dir_path.clone()),
        },
        right: DiffCompareSide {
            label: PathBuf::from("r"),
            working_path: root.join("elsewhere.txt"),
            source: DiffSideSource::Empty,
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("error-left"),
        "left\n",
        &root.join("elsewhere.txt"),
        "",
        root.clone(),
    );
    app.editor.diff.as_mut().unwrap().working_compare = Some(err_pair);
    let tabs_before = app.editor.tab_count();
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status
            .starts_with("Compare with working tree failed: reading"),
        "{}",
        app.status
    );
    assert_eq!(app.editor.tab_count(), tabs_before);

    // working 路径是目录（不是可写文件）：报错且不打开新视图。
    let dir_working_pair = DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("saved snapshot"),
            working_path: dir_path.clone(),
            source: DiffSideSource::Text(String::from("snapshot\n")),
        },
        right: DiffCompareSide {
            label: PathBuf::from("r"),
            working_path: dir_path.clone(),
            source: DiffSideSource::Empty,
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("error-working"),
        "left\n",
        &root.join("elsewhere.txt"),
        "",
        root.clone(),
    );
    app.editor.diff.as_mut().unwrap().working_compare = Some(dir_working_pair);
    let tabs_before = app.editor.tab_count();
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status.starts_with("Compare with working tree failed:")
            && app.status.contains(&dir_path.display().to_string()),
        "{}",
        app.status
    );
    assert_eq!(app.editor.tab_count(), tabs_before);
}

/// Source Control 的工作区删除文件打开 unified 删除视图时，也带上左侧 Git
/// HEAD / 右侧空（0 字节）的比较来源：标题栏图标可见；点击 ◨ 按 0 字节打开
/// 并在 working 中重新创建 0 字节文件。
#[test]
fn deleted_file_view_compares_with_working_tree_as_empty() {
    use crate::git::{ChangeEntry, ChangeKind};
    use crate::widgets::diff::{DiffSide, DiffSideSource};

    let (tmp, seed) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    std::fs::remove_file(&seed).unwrap();
    let mut app = App::new(root.clone()).unwrap();
    app.focus = Pane::Editor;
    app.source_control.entries = vec![ChangeEntry {
        path: String::from("seed.txt"),
        kind: ChangeKind::Deleted,
        ..Default::default()
    }];
    app.open_source_control_entry_in(&root, 0);
    {
        let diff = app.editor.diff.as_ref().expect("删除视图已打开");
        assert!(diff.shows_working_compare_buttons());
        let pair = diff
            .working_compare
            .as_ref()
            .expect("删除视图带 working 比较来源");
        assert_eq!(
            pair.left.source,
            DiffSideSource::Git {
                root: root.clone(),
                rev: String::from("HEAD"),
                rel: String::from("seed.txt"),
            }
        );
        assert_eq!(pair.right.source, DiffSideSource::Empty);
        assert_eq!(pair.left.working_path, root.join("seed.txt"));
        assert_eq!(pair.right.working_path, root.join("seed.txt"));
    }
    draw(&mut app, 160, 40);
    assert!(app.editor.diff_compare_left_button.width > 0);
    assert!(app.editor.diff_compare_right_button.width > 0);

    // 点击 ◨（右侧为空版本）：左栏为空，working 缺失文件被创建为 0 字节。
    app.compare_diff_side_with_working(DiffSide::Right);
    assert!(root.join("seed.txt").is_file());
    assert_eq!(std::fs::metadata(root.join("seed.txt")).unwrap().len(), 0);
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.left_path, PathBuf::from("seed.txt"));
    assert_eq!(diff.right_path, root.join("seed.txt"));
    assert!(diff.left_lines.is_empty() && diff.right_lines.is_empty());
}

/// 标题栏 `↗` 打开 working 文件图标：右侧路径优先、左侧兜底；存在时直接
/// 打开为普通编辑标签不弹窗；都不存在时弹确认创建弹窗，N 取消不触碰磁盘，
/// Enter 确认后递归创建缺失父目录与 0 字节文件并打开。没有 working 目标的
/// diff 不显示该图标。
#[test]
fn open_file_icon_opens_existing_working_file_or_confirms_recursive_create() {
    use crate::widgets::diff::DiffSource;
    use crossterm::event::{MouseButton, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("nested/deep/right.txt");
    std::fs::create_dir_all(right.parent().unwrap()).unwrap();
    std::fs::write(&left, "alpha\nleft\n").unwrap();
    std::fs::write(&right, "alpha\nright\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;

    let click_open = |app: &mut App, rect: Rect| {
        app.handle_mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            rect.x,
            rect.y,
        ));
    };
    draw(&mut app, 160, 40);
    let open_btn = app.editor.diff_open_file_button;
    assert!(
        open_btn.width > 0,
        "宽 TwoFiles diff 标题栏应画出 ↗ 打开文件图标"
    );
    assert!(
        open_btn.x < app.editor.diff_compare_left_button.x,
        "↗ 应画在 ◧ ◨ 左侧"
    );
    assert_eq!(
        app.ui_tooltip_at(open_btn.x, open_btn.y),
        Some("Open file in working tree")
    );
    assert_eq!(
        app.editor.diff.as_ref().unwrap().working_open_paths(),
        vec![right.clone(), left.clone()]
    );

    // 1) 两侧都存在：右侧优先打开，不弹创建窗。
    let tabs = app.editor.tab_count();
    click_open(&mut app, open_btn);
    assert_eq!(app.editor.tab_count(), tabs + 1, "打开 working 文件为普通标签");
    assert_eq!(app.editor.path.as_deref(), Some(right.as_path()));
    assert_eq!(app.status, "Opened nested/deep/right.txt");
    assert!(
        app.pending_diff_open_create.is_none(),
        "存在文件不应弹创建窗"
    );

    // 2) 右侧（连同父目录）缺失、左侧存在：回退打开左侧。
    app.editor.select(0);
    std::fs::remove_dir_all(tmp.path().join("nested")).unwrap();
    draw(&mut app, 160, 40);
    let open_btn = app.editor.diff_open_file_button;
    click_open(&mut app, open_btn);
    assert_eq!(app.editor.path.as_deref(), Some(left.as_path()));
    assert_eq!(app.status, "Opened left.txt");
    assert!(
        app.pending_diff_open_create.is_none(),
        "左侧存在时不应弹创建窗"
    );

    // 3) 两侧都不存在：弹窗默认右侧优先；N 取消不创建、不打开标签。
    app.editor.select(0);
    std::fs::remove_file(&left).unwrap();
    draw(&mut app, 160, 40);
    let open_btn = app.editor.diff_open_file_button;
    click_open(&mut app, open_btn);
    let pending = app
        .pending_diff_open_create
        .as_ref()
        .expect("目标缺失应弹确认创建弹窗");
    assert_eq!(pending.path, right);
    assert_eq!(pending.root.as_path(), tmp.path());
    assert!(
        app.status.contains("No file at nested/deep/right.txt"),
        "{}",
        app.status
    );
    let tabs = app.editor.tab_count();
    app.handle_key(key(KeyCode::Char('n'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.pending_diff_open_create.is_none(), "N 取消创建");
    assert_eq!(app.status, "Not created: nested/deep/right.txt");
    assert!(
        !right.exists() && !right.parent().unwrap().exists(),
        "取消不得触碰磁盘"
    );
    assert_eq!(app.editor.tab_count(), tabs, "取消不应打开标签");

    // 4) 再点击并 Enter 确认：递归建目录与 0 字节文件并打开。
    draw(&mut app, 160, 40);
    let open_btn = app.editor.diff_open_file_button;
    click_open(&mut app, open_btn);
    assert!(app.pending_diff_open_create.is_some());
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.pending_diff_open_create.is_none());
    assert!(right.is_file(), "确认创建应创建文件");
    assert_eq!(std::fs::metadata(&right).unwrap().len(), 0);
    assert!(right.parent().unwrap().is_dir(), "缺失父目录应递归创建");
    assert_eq!(app.editor.path.as_deref(), Some(right.as_path()));
    assert_eq!(app.status, "Created nested/deep/right.txt");

    // 5) 无 working 目标的 diff（Static 且无显式来源对）不显示 `↗`。
    app.editor.select(0);
    if let Some(diff) = app.editor.diff.as_mut() {
        diff.source = DiffSource::Static;
        diff.working_compare = None;
    }
    draw(&mut app, 160, 40);
    assert_eq!(
        app.editor.diff_open_file_button,
        Rect::default(),
        "无 working 目标的 diff 不显示开文件图标"
    );
    app.open_diff_working_file();
    assert!(
        app.status.contains("no file path in this diff"),
        "{}",
        app.status
    );
}

/// 打开 working 文件图标对不安全路径的拒绝：目标是符号链接（含悬空）时
/// 直接报错不弹创建窗；父目录是指向仓库外的符号链接时确认创建也会失败，
/// 不在外部创建文件、不打开标签。
#[cfg(unix)]
#[test]
fn open_file_icon_refuses_symlinked_target_and_parent_on_create() {
    use crate::widgets::diff::{
        DiffCompareSide, DiffSideSource, DiffWorkingCompare,
    };
    use crossterm::event::{MouseButton, MouseEventKind};
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    std::fs::create_dir(&root).unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let mut app = App::new(root.clone()).unwrap();
    app.focus = Pane::Editor;
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder"),
        "placeholder\n",
        &root.join("placeholder.txt"),
        "",
        root.clone(),
    );
    let set_target = |app: &mut App, target: &Path| {
        let side = DiffCompareSide {
            label: PathBuf::from("target.txt"),
            working_path: target.to_path_buf(),
            source: DiffSideSource::Text(String::from("left\n")),
        };
        app.editor.diff.as_mut().unwrap().working_compare = Some(DiffWorkingCompare {
            left: side.clone(),
            right: DiffCompareSide {
                source: DiffSideSource::Empty,
                ..side
            },
        });
    };
    let click_open = |app: &mut App| {
        draw(app, 160, 40);
        let rect = app.editor.diff_open_file_button;
        assert!(rect.width > 0);
        app.handle_mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            rect.x,
            rect.y,
        ));
    };

    // 1) 目标本身是悬空符号链接：直接报错，不弹创建窗，外部不创建。
    let dangling = root.join("dangling.txt");
    let outside_target = outside.join("should_not_exist.txt");
    symlink(&outside_target, &dangling).unwrap();
    set_target(&mut app, &dangling);
    let tabs = app.editor.tab_count();
    click_open(&mut app);
    assert!(
        app.status.starts_with("Open file failed:")
            && app.status.contains("is not a regular file"),
        "{}",
        app.status
    );
    assert!(app.pending_diff_open_create.is_none(), "符号链接目标不应弹创建窗");
    assert!(!outside_target.exists());
    assert_eq!(app.editor.tab_count(), tabs);

    // 2) 父目录是指向仓库外的符号链接：缺失目标的点击会弹窗，但确认创建
    //    被路径校验拒绝，不在外部创建目录/文件。
    symlink(&outside, root.join("outlink")).unwrap();
    let via_parent = root.join("outlink/new.txt");
    set_target(&mut app, &via_parent);
    click_open(&mut app);
    assert!(
        app.pending_diff_open_create.is_some(),
        "缺失路径应弹确认创建窗"
    );
    app.confirm_pending_diff_open_create();
    assert!(
        app.status.starts_with("Create file failed:") && app.status.contains("not a real directory"),
        "{}",
        app.status
    );
    assert!(app.pending_diff_open_create.is_none());
    assert!(!outside.join("new.txt").exists(), "不得在符号链接父目录外部创建文件");
    assert_eq!(app.editor.tab_count(), tabs);
}

/// working 比较的创建与写回拒绝符号链接/越界父目录：目标本身是悬空或有效
/// 符号链接、父目录是指向仓库外的符号链接时都报错且不在外部创建/改写文件；
/// 工作区根自身是合法符号链接时仍可递归创建（不误伤 macOS `/var` 一类根）。
#[cfg(unix)]
#[test]
fn working_compare_blocks_symlink_targets_and_accepts_symlinked_root() {
    use crate::widgets::diff::{DiffCompareSide, DiffSide, DiffSideSource, DiffWorkingCompare};
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    std::fs::create_dir(&root).unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let mut app = App::new(root.clone()).unwrap();
    app.focus = Pane::Editor;

    // 1) 目标是悬空 symlink（指向仓库外）：点击图标打开比较时报错，不在外部
    //    创建目标文件，也不打开新视图。
    let dangling = root.join("dangling.txt");
    let outside_target = outside.join("should_not_exist.txt");
    symlink(&outside_target, &dangling).unwrap();
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder"),
        "placeholder\n",
        &root.join("placeholder.txt"),
        "",
        root.clone(),
    );
    let tabs = app.editor.tab_count();
    app.editor.diff.as_mut().unwrap().working_compare = Some(DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("dangling.txt"),
            working_path: dangling.clone(),
            source: DiffSideSource::Text(String::from("left\n")),
        },
        right: DiffCompareSide {
            label: PathBuf::from("dangling.txt"),
            working_path: dangling.clone(),
            source: DiffSideSource::Empty,
        },
    });
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status.starts_with("Compare with working tree failed:")
            && app.status.contains("is not a regular file"),
        "{}",
        app.status
    );
    assert!(
        !outside_target.exists(),
        "不得跟随悬空符号链接在外部创建文件"
    );
    assert_eq!(app.editor.tab_count(), tabs);

    // 2) 父目录是指向仓库外的 symlink：缺失目标不得在仓库外创建。
    symlink(&outside, root.join("outlink")).unwrap();
    let via_parent = root.join("outlink/new.txt");
    app.editor.diff.as_mut().unwrap().working_compare = Some(DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("new.txt"),
            working_path: via_parent.clone(),
            source: DiffSideSource::Text(String::from("left\n")),
        },
        right: DiffCompareSide {
            label: PathBuf::from("new.txt"),
            working_path: via_parent.clone(),
            source: DiffSideSource::Empty,
        },
    });
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status.starts_with("Compare with working tree failed:")
            && app.status.contains("is not a real directory"),
        "{}",
        app.status
    );
    assert!(
        !outside.join("new.txt").exists(),
        "不得经过符号链接父目录在仓库外创建文件"
    );
    assert_eq!(app.editor.tab_count(), tabs);

    // 3) 写回 hunk 拒绝 symlink 目标，且不改写其指向的外部文件内容。
    let outside_file = outside.join("target.txt");
    std::fs::write(&outside_file, "outside\n").unwrap();
    let symlink_file = root.join("write_link.txt");
    symlink(&outside_file, &symlink_file).unwrap();
    app.editor.open_working_compare_tab(
        PathBuf::from("left"),
        "left\n",
        &symlink_file,
        "outside\n",
        root.clone(),
    );
    let row = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .first_change_row()
        .expect("左侧与右侧不同应有 hunk");
    app.revert_working_compare_hunk_at_row(row);
    assert!(
        app.status.starts_with("Revert hunk failed:")
            && app.status.contains("is not a regular file"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&outside_file).unwrap(),
        "outside\n",
        "不得经符号链接改写外部文件"
    );

    // 4) 写回缺失目标时父目录是 symlink：拒绝，不在外部创建新文件。
    let missing_via_link = root.join("outlink/write.txt");
    app.editor.open_working_compare_tab(
        PathBuf::from("left"),
        "left\n",
        &missing_via_link,
        "",
        root.clone(),
    );
    let row = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .first_change_row()
        .expect("左侧与空右侧不同应有 hunk");
    app.revert_working_compare_hunk_at_row(row);
    assert!(
        app.status.starts_with("Revert hunk failed:")
            && app.status.contains("is not a real directory"),
        "{}",
        app.status
    );
    assert!(
        !outside.join("write.txt").exists(),
        "不得经符号链接父目录在仓库外创建写回目标"
    );

    // 5) 合法的符号链接工作区根：允许递归创建目录与 0 字节文件后写回。
    let real_ws = tmp.path().join("real_ws");
    std::fs::create_dir(&real_ws).unwrap();
    let link_ws = tmp.path().join("link_ws");
    symlink(&real_ws, &link_ws).unwrap();
    let ok_target = link_ws.join("nested/ok.txt");
    app.editor.open_working_compare_tab(
        PathBuf::from("missing"),
        "alpha\n",
        &ok_target,
        "",
        link_ws.clone(),
    );
    let row = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .first_change_row()
        .expect("左侧与空右侧不同应有 hunk");
    app.revert_working_compare_hunk_at_row(row);
    assert_eq!(app.status, "Reverted hunk in ok.txt");
    assert_eq!(
        std::fs::read_to_string(real_ws.join("nested/ok.txt")).unwrap(),
        "alpha\n",
        "合法符号链接根下仍应递归创建并写回"
    );
}

/// Git 侧读取必须区分“该版本确实没有此路径”（按 0 字节）与真实错误：
/// 非 UTF-8 历史内容、无法解析的版本和存在但不可解码的 File 源都会报错，
/// 不打开空内容的比较视图，也不会在写回时误清空 working 文件。
#[test]
fn working_compare_reports_git_and_file_decode_errors_instead_of_empty() {
    use crate::widgets::diff::{DiffCompareSide, DiffSide, DiffSideSource, DiffWorkingCompare};
    use crate::widgets::source_control::CommitDetailMode;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    git_init(&root);
    let bin = root.join("bin.txt");
    std::fs::write(&bin, [b'a', 0xff, b'\n']).unwrap();
    git_ok(&root, &["add", "bin.txt"]);
    git_ok(&root, &["commit", "-m", "bin", "--quiet"]);
    std::fs::write(&bin, "v2\n").unwrap();
    git_ok(&root, &["add", "bin.txt"]);
    git_ok(&root, &["commit", "-m", "text", "--quiet"]);
    let second = git_stdout(&root, &["rev-parse", "HEAD"]).trim().to_string();
    // working 当前是有效 UTF-8，但先保持与第二提交内容一致；验证读取失败时
    // 磁盘不被修改。
    std::fs::write(&bin, "v2\n").unwrap();

    let mut app = App::new(root.clone()).unwrap();
    app.focus = Pane::Editor;
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder"),
        "placeholder\n",
        &bin,
        "v2\n",
        root.clone(),
    );
    let tabs = app.editor.tab_count();
    let mode = CommitDetailMode::Single {
        hash: second.clone(),
        short: String::from("two"),
    };
    let pair = crate::app::commit_detail_working_compare(&root, &mode, "bin.txt", None);

    // 点击 ◧：读取父版本（非 UTF-8 二进制内容）→ 报错，不打开空内容视图。
    app.editor.diff.as_mut().unwrap().working_compare = Some(pair.clone());
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status
            .starts_with("Compare with working tree failed: reading bin.txt at"),
        "{}",
        app.status
    );
    assert!(app.status.contains("not valid UTF-8"), "{}", app.status);
    assert_eq!(app.editor.tab_count(), tabs);
    assert_eq!(std::fs::read_to_string(&bin).unwrap(), "v2\n");

    // 点击 ◨：读取合法的提交版本 → 正常打开比较。
    app.compare_diff_side_with_working(DiffSide::Right);
    assert_eq!(app.editor.tab_count(), tabs + 1);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(diff.left_lines, ["v2"]);
        assert_eq!(diff.right_lines, ["v2"]);
    }

    // 无法解析的 Git 版本属于真实错误，而不是“该版本无此路径”的 0 字节。
    let bad_rev_pair = DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("bin.txt @ dead"),
            working_path: bin.clone(),
            source: DiffSideSource::Git {
                root: root.clone(),
                rev: String::from("0000000000000000000000000000000000000000"),
                rel: String::from("bin.txt"),
            },
        },
        right: DiffCompareSide {
            label: PathBuf::from("bin.txt"),
            working_path: bin.clone(),
            source: DiffSideSource::Empty,
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder2"),
        "placeholder\n",
        &bin,
        "v2\n",
        root.clone(),
    );
    let tabs_before = app.editor.tab_count();
    app.editor.diff.as_mut().unwrap().working_compare = Some(bad_rev_pair);
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status
            .starts_with("Compare with working tree failed: reading bin.txt at"),
        "{}",
        app.status
    );
    assert_eq!(app.editor.tab_count(), tabs_before);

    // 存在但非 UTF-8 的 File 源：同样报错，不打开视图。
    let bad_file = root.join("bad_bytes.bin");
    std::fs::write(&bad_file, [b'a', 0xff, b'\n']).unwrap();
    let bad_file_pair = DiffWorkingCompare {
        left: DiffCompareSide {
            label: PathBuf::from("bad_bytes.bin"),
            working_path: bad_file.clone(),
            source: DiffSideSource::File(bad_file.clone()),
        },
        right: DiffCompareSide {
            label: PathBuf::from("r"),
            working_path: bad_file.clone(),
            source: DiffSideSource::Empty,
        },
    };
    app.editor.open_working_compare_tab(
        PathBuf::from("placeholder3"),
        "placeholder\n",
        &bin,
        "v2\n",
        root.clone(),
    );
    let tabs_before = app.editor.tab_count();
    app.editor.diff.as_mut().unwrap().working_compare = Some(bad_file_pair);
    app.compare_diff_side_with_working(DiffSide::Left);
    assert!(
        app.status
            .starts_with("Compare with working tree failed: reading")
            && app.status.contains("not valid UTF-8"),
        "{}",
        app.status
    );
    assert_eq!(app.editor.tab_count(), tabs_before);
}

/// 点击标题栏中间的 `↔`：命中矩形 hover 显示 `Swap left and right`，
/// 点击后交换左右标题/内容/commit tips 的悬停归属，再点恢复；交换后
/// TwoFiles 的打开文件图标仍可用且优先新右侧。
#[test]
fn diff_swap_click_exchanges_sides_and_commit_hover_tips() {
    use crate::widgets::diff::DiffCommitInfo;
    use crossterm::event::{MouseButton, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&left, "alpha\nleft\n").unwrap();
    std::fs::write(&right, "alpha\nright\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.left_title = Some(String::from("left.txt @ 1111111"));
        diff.right_title = Some(String::from("right.txt @ 2222222"));
        diff.commit_infos = vec![
            DiffCommitInfo {
                short: String::from("1111111"),
                message: String::from("old commit"),
                author: String::from("Alice"),
                timestamp: 0,
            },
            DiffCommitInfo {
                short: String::from("2222222"),
                message: String::from("new commit"),
                author: String::from("Bob"),
                timestamp: 60,
            },
        ];
    }
    let click = |app: &mut App, x: u16, y: u16| {
        app.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, y));
    };
    draw(&mut app, 160, 40);
    let swap = app.editor.diff_swap_button;
    assert_eq!((swap.width, swap.height), (1, 1));
    assert_eq!(
        app.ui_tooltip_text_at(swap.x, swap.y).as_deref(),
        Some("Swap left and right")
    );
    let hint_for = |app: &App, short: &str| {
        let (_, rect) = app
            .editor
            .diff
            .as_ref()
            .unwrap()
            .commit_hover_regions
            .iter()
            .find(|(s, _)| s == short)
            .unwrap_or_else(|| panic!("标题栏缺少 {short} 的悬停区域"));
        app.ui_tooltip_text_at(rect.x, rect.y)
            .map(|c| c.into_owned())
    };
    let old_tip = hint_for(&app, "1111111").expect("左侧短号应显示 tips");
    assert_eq!(
        old_tip.lines().next(),
        Some("Author: Alice  Date: 1970-01-01 08:00:00 (+08:00)"),
        "发送者和时间应合并放第一行：{old_tip:?}"
    );
    assert!(
        old_tip.ends_with("old commit") && !old_tip.contains("\nAuthor:"),
        "发送者和时间不应再放消息末尾：{old_tip:?}"
    );
    let new_tip = hint_for(&app, "2222222").expect("右侧短号应显示 tips");
    assert!(
        new_tip.contains("new commit") && new_tip.contains("Author: Bob"),
        "{new_tip:?}"
    );
    assert_eq!(
        app.diff_commit_hover_hint_at(0, 0),
        None,
        "标题栏外不显示 diff commit tips"
    );
    assert!(
        app.ui_tooltip_text_at(0, 0)
            .is_none_or(|t| !t.contains("Author:")),
        "标题栏外不显示 commit tips"
    );

    // 交换：左右路径、文本与标题对换，commit 短号区域跟着新标题移动。
    click(&mut app, swap.x, swap.y);
    assert_eq!(app.status, "Swapped diff left and right");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(diff.swapped);
        assert_eq!(diff.left_path, right);
        assert_eq!(diff.right_path, left);
        assert_eq!(diff.left_lines, ["alpha", "right"]);
        assert_eq!(diff.right_lines, ["alpha", "left"]);
        assert_eq!(diff.left_title.as_deref(), Some("right.txt @ 2222222"));
        assert_eq!(diff.right_title.as_deref(), Some("left.txt @ 1111111"));
    }
    draw(&mut app, 160, 40);
    let swap = app.editor.diff_swap_button;
    assert_eq!(swap.width, 1, "交换后 ↔ 仍可点击");
    let old_tip = hint_for(&app, "1111111").expect("交换后原左短号仍在标题栏");
    assert!(
        old_tip.contains("old commit") && old_tip.contains("Author: Alice"),
        "交换后 tips 仍对应原 commit：{old_tip:?}"
    );
    let new_tip = hint_for(&app, "2222222").expect("交换后原右短号仍在标题栏");
    assert!(
        new_tip.contains("new commit") && new_tip.contains("Author: Bob"),
        "{new_tip:?}"
    );
    let regions = &app.editor.diff.as_ref().unwrap().commit_hover_regions;
    let x_of = |short: &str| {
        regions
            .iter()
            .find(|(s, _)| s == short)
            .map(|(_, r)| r.x)
            .unwrap()
    };
    assert!(
        x_of("2222222") < swap.x && swap.x < x_of("1111111"),
        "交换后右侧 commit 短号移到 ↔ 左边"
    );
    // TwoFiles 交换后仍有工作路径且右侧优先为新右（原左文件）。
    assert_eq!(
        app.editor.diff.as_ref().unwrap().working_open_paths(),
        vec![left.clone(), right.clone()]
    );
    assert!(app.editor.diff_open_file_button.width > 0);

    // 再点恢复原方向与标题。
    click(&mut app, swap.x, swap.y);
    assert_eq!(app.status, "Diff sides restored");
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(!diff.swapped);
        assert_eq!(diff.left_path, left);
        assert_eq!(diff.right_path, right);
        assert_eq!(diff.left_lines, ["alpha", "left"]);
        assert_eq!(diff.left_title.as_deref(), Some("left.txt @ 1111111"));
    }

    // 标签栏短号 hover：走真实鼠标 Moved 路径（同一 tab 内从左侧文件名滑
    // 到 commit 短号），验证先显示普通路径 tips，再切换为 commit tips。
    draw(&mut app, 160, 40);
    let (start, width) = app.editor.tab_screen_x(0).expect("标签栏已渲染");
    let tab_y = app.editor.tab_strip_y_for_test();
    let tones = crate::theme::tones(app.theme).is_some();
    let (short_x, info) = (start..start + width)
        .find_map(|x| {
            app.editor
                .commit_hover_info_at(0, x, tab_y, tones)
                .filter(|i| i.short == "1111111")
                .map(|i| (x, i))
        })
        .expect("标签栏短号 1111111 可命中");
    assert_eq!(info.author, "Alice");
    let icon_w = if tones { 2 } else { 0 };
    let name_x = start + 1 + icon_w;
    assert!(
        app.editor
            .commit_hover_info_at(0, name_x, tab_y, tones)
            .is_none(),
        "文件名格不是 commit 短号"
    );
    app.handle_mouse(mouse(MouseEventKind::Moved, name_x, tab_y));
    app.tab_tooltip = None;
    assert!(!app.poll_tab_hover(), "未停留到 HOVER_DELAY 不显示");
    std::thread::sleep(HOVER_DELAY + std::time::Duration::from_millis(20));
    assert!(app.poll_tab_hover(), "文件名停留到期后显示路径 tips");
    let path_tip = app
        .tab_tooltip
        .as_ref()
        .expect("路径 tips 已生成")
        .lines
        .join("\n");
    assert!(
        !path_tip.contains("Author:"),
        "文件名上的普通路径 tips 不应是 commit tips：{path_tip:?}"
    );
    // 同一 tab 内真实 Moved 到短号：提示类别变化，立即清掉旧路径提示并
    // 重新计时，停留到期后显示 commit tips。
    app.handle_mouse(mouse(MouseEventKind::Moved, short_x, tab_y));
    assert!(
        app.tab_tooltip.is_none(),
        "从文件名滑到短号时立即清掉旧的路径提示"
    );
    std::thread::sleep(HOVER_DELAY + std::time::Duration::from_millis(20));
    assert!(
        app.poll_tab_hover(),
        "同一 tab 内滑到短号后，停留到期生成 commit tips"
    );
    let tip = app
        .tab_tooltip
        .as_ref()
        .expect("标签栏 tips 已生成")
        .lines
        .join("\n");
    assert_eq!(
        tip.lines().next(),
        Some("Author: Alice  Date: 1970-01-01 08:00:00 (+08:00)"),
        "标签栏短号 tips 第一行应是发送者和时间：{tip:?}"
    );
    assert!(
        tip.ends_with("old commit"),
        "标签栏短号 tips 的消息应在发送者和时间之后：{tip:?}"
    );
}

/// 交换后恢复原方向时，右侧工作文件的未保存标记按当前打开的 dirty 文件
/// 标签重新检测，避免交换期间丢失后放行覆盖未保存内容。
#[test]
fn swap_diff_sides_restores_unsaved_flag_from_open_buffer() {
    use crate::widgets::diff::DiffSource;

    let (tmp, f) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.editor.lines.push(String::from("unsaved"));
    app.editor.dirty = true;
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("seed.txt (HEAD)"),
            "one\ntwo\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(DiffSource::HeadVsWorking {
        root: root.clone(),
        rel: String::from("seed.txt"),
    });
    assert!(
        app.editor.diff.as_ref().unwrap().right_is_unsaved,
        "打开工作区 diff 时右侧来自未保存 buffer"
    );
    app.swap_diff_sides();
    assert!(app.editor.diff.as_ref().unwrap().swapped);
    assert!(!app.editor.diff.as_ref().unwrap().right_is_unsaved);
    app.swap_diff_sides();
    assert!(!app.editor.diff.as_ref().unwrap().swapped);
    assert!(
        app.editor.diff.as_ref().unwrap().right_is_unsaved,
        "交换回来时重新检测到 dirty 文件标签"
    );

    // 清除 dirty（保存）后再交换往返：未保存保护不再设置。
    app.editor.select(0);
    app.editor.lines.retain(|l| l != "unsaved");
    app.editor.dirty = false;
    app.editor.select(1);
    app.swap_diff_sides();
    app.swap_diff_sides();
    assert!(
        !app.editor.diff.as_ref().unwrap().right_is_unsaved,
        "dirty 标签保存后交换回来不再标记未保存"
    );
}

/// 交换后的非两文件工作区 diff：方向敏感写回全部拒绝并提示先交换回来，
/// 磁盘不变；刷新保持交换方向并显示新内容；交换回来后写回恢复正常。
#[test]
fn swapped_head_diff_blocks_hunk_actions_and_refresh_keeps_direction() {
    use crate::widgets::diff::DiffSource;

    let (tmp, f) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    std::fs::write(&f, "one\ntwo\nthree\n").unwrap();
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("seed.txt (HEAD)"),
            "one\ntwo\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(DiffSource::HeadVsWorking {
        root: root.clone(),
        rel: String::from("seed.txt"),
    });
    app.focus = Pane::Editor;
    draw(&mut app, 160, 40);
    app.swap_diff_sides();
    assert_eq!(app.status, "Swapped diff left and right");
    let row = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .first_change_row()
        .expect("工作区差异应有 hunk");

    // 各类写回入口在交换后都被拒绝且不改磁盘。
    for (what, action) in [
        ("revert_hunk_at_row", 0),
        ("revert_hunk_at_caret", 1),
        ("overwrite_hunk_left_to_right", 2),
    ] {
        match action {
            0 => app.revert_hunk_at_row(row),
            1 => app.revert_hunk_at_caret(),
            _ => app.overwrite_hunk_left_to_right(),
        }
        assert_eq!(
            app.status, "Swap the diff sides back before applying hunk actions",
            "{what} 在交换后应被拒绝"
        );
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "one\ntwo\nthree\n",
            "{what} 不得改写磁盘"
        );
    }
    app.diff_toggle_group_by_seat();
    assert_eq!(
        app.status,
        "Swap the diff sides back before grouping by seat"
    );

    // WorkingCompare 视图交换后写回同样被拒绝。
    let wc = tmp.path().join("wc.txt");
    std::fs::write(&wc, "alpha\nwork\n").unwrap();
    app.editor.open_working_compare_tab(
        std::path::PathBuf::from("wc.txt @ aaaaaaa"),
        "alpha\n",
        &wc,
        "alpha\nwork\n",
        root.clone(),
    );
    app.swap_diff_sides();
    assert!(app.editor.diff.as_ref().unwrap().swapped);
    let wc_row = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .first_change_row()
        .expect("WorkingCompare 应有 hunk");
    app.revert_working_compare_hunk_at_row(wc_row);
    assert_eq!(
        app.status,
        "Swap the diff sides back before applying hunk actions"
    );
    assert_eq!(std::fs::read_to_string(&wc).unwrap(), "alpha\nwork\n");
    // WorkingCompare 交换后外部改写工作文件：刷新同样保持交换方向，新内容在左。
    rewrite_later(&wc, "alpha\nwork\nchanged\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(diff.swapped, "WorkingCompare 刷新后保持交换方向");
        assert_eq!(diff.left_lines, ["alpha", "work", "changed"]);
        assert_eq!(diff.right_lines, ["alpha"], "固定左侧内容不变");
    }
    // 回到原来的 HeadVsWorking diff 继续验证刷新。
    app.editor.select(0);
    draw(&mut app, 160, 40);

    // 外部改写工作文件触发刷新：保持交换方向（工作文件仍在左）并显示新内容。
    rewrite_later(&f, "one\ntwo\nthree\nfour\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(diff.swapped, "刷新后保持交换方向");
        assert_eq!(diff.left_path, f);
        assert_eq!(diff.left_lines, ["one", "two", "three", "four"]);
        assert_eq!(diff.right_lines, ["one", "two"], "右侧仍是 HEAD 标签内容");
        assert!(matches!(diff.source, DiffSource::HeadVsWorking { .. }));
    }

    // 交换回来后写回恢复正常。
    app.swap_diff_sides();
    assert_eq!(app.status, "Diff sides restored");
    assert!(!app.editor.diff.as_ref().unwrap().swapped);
    app.revert_hunk_at_row(0);
    assert!(
        app.status.contains("Reverted hunk"),
        "恢复方向后应允许写回：{}",
        app.status
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\ntwo\n");
}

/// TwoFiles 交换后双向 hunk 覆盖仍按当前左右方向工作：Alt+→ 用当前左
/// （原右文件）覆盖当前右（原左文件）。
#[test]
fn swapped_two_file_diff_overwrites_in_current_direction() {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&left, "alpha\nleft\n").unwrap();
    std::fs::write(&right, "alpha\nright\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;
    app.swap_diff_sides();
    assert!(app.editor.diff.as_ref().unwrap().swapped);
    app.overwrite_hunk_left_to_right();
    assert!(
        app.status.starts_with("Overwrote"),
        "交换后写回应成功：{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        "alpha\nright\n",
        "当前右（原左文件）被当前左（原右文件）的 hunk 覆盖"
    );
    assert_eq!(std::fs::read_to_string(&right).unwrap(), "alpha\nright\n");
}

/// GitCommand（`git diff --staged`）交换后刷新重建仍保持交换方向：新构建的
/// diff 先按正常左右顺序解析，再交换回来，暂存区内容继续在左、HEAD 在右。
#[test]
fn swapped_git_command_diff_refresh_keeps_direction() {
    use crate::widgets::diff::{DiffSource, GitDiffKind};
    let (tmp, f) = repo_with_seed("one\ntwo\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    std::fs::write(&f, "one\ntwo\nstaged\n").unwrap();
    git_ok(&root, &["add", "seed.txt"]);
    let raw = crate::git::diff_staged(&root).unwrap();
    app.editor
        .open_git_diff_side_by_side(std::path::Path::new("git diff --staged"), &raw)
        .unwrap();
    app.tag_open_diff(DiffSource::GitCommand {
        root: root.clone(),
        kind: GitDiffKind::Staged,
    });
    app.focus = Pane::Editor;
    app.swap_diff_sides();
    assert!(app.editor.diff.as_ref().unwrap().swapped);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert!(
            d.left_lines.iter().any(|l| l == "staged"),
            "交换后暂存区在左"
        );
        assert!(
            !d.right_lines.iter().any(|l| l == "staged"),
            "HEAD 在右，不含新增的暂存行"
        );
    }
    // 暂存区再变动后由 git 状态触发重建：方向保持，新内容出现在左侧。
    rewrite_later(&f, "one\ntwo\nstaged\nextra\n");
    git_ok(&root, &["add", "seed.txt"]);
    assert!(app.refresh_open_diff_views(true, &[], &no_paths()));
    let d = app.editor.diff.as_ref().unwrap();
    assert!(d.swapped, "GitCommand 刷新后保持交换方向");
    assert!(
        d.left_lines.iter().any(|l| l == "extra"),
        "刷新后新暂存内容出现在左侧：{:?}",
        d.left_lines
    );
    assert!(
        !d.right_lines.iter().any(|l| l == "extra"),
        "HEAD 仍在右侧：{:?}",
        d.right_lines
    );
    assert_eq!(d.left_path, PathBuf::new(), "交换后标签在右");
    assert_eq!(d.right_path, PathBuf::from("git diff --staged"));
    assert!(matches!(
        d.source,
        DiffSource::GitCommand {
            kind: GitDiffKind::Staged,
            ..
        }
    ));
}
