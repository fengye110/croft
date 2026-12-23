//! Read-only Vim support in the diff view.

use super::*;
use crate::vim::{FindKind, VimMode};
use crate::widgets::diff::{DiffCursor, DiffData, DiffSide};

/// A two-sided diff over two real files, with Vim enabled and a rendered
/// layout so diff motions know their viewport.
fn diff_vim_app() -> (
    App,
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(
        &left,
        "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\n",
    )
    .unwrap();
    std::fs::write(
        &right,
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\nlet extra = 4;\n",
    )
    .unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);
    (app, tmp, left, right)
}

fn cursor(app: &App) -> (DiffSide, usize, usize) {
    app.editor
        .diff
        .as_ref()
        .expect("diff is open")
        .caret()
        .expect("a diff caret exists")
}

#[test]
fn diff_vim_navigation_motions_search_visual_and_yank() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let rows = app.editor.diff.as_ref().unwrap().rows.len();
    assert_eq!(rows, 6);

    // First motion creates a Normal cursor on the right column.
    type_char(&mut app, 'j');
    assert_eq!(cursor(&app), (DiffSide::Right, 1, 0));
    type_char(&mut app, 'k');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));
    type_char(&mut app, 'l');
    type_char(&mut app, 'l');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 2));
    type_char(&mut app, 'h');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 1));
    type_char(&mut app, '$');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 9));
    type_char(&mut app, '0');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));

    // Ex line address and file start/end.
    type_keys(&mut app, ":3");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app).1, 2);
    assert_eq!(cursor(&app).2, 0);
    type_char(&mut app, 'G');
    assert_eq!(cursor(&app).1, rows - 1);
    type_keys(&mut app, "gg");
    assert_eq!(cursor(&app).1, 0);

    // Word motions over `let beta = 1;`.
    type_keys(&mut app, ":3");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_char(&mut app, '0');
    type_char(&mut app, 'w');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 4));
    type_char(&mut app, 'e');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 7));
    type_char(&mut app, 'b');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 4));
    type_char(&mut app, 'b');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0));

    // `f`/`t`/`;`/`,` char search on the repeated digit row.
    type_char(&mut app, 'G');
    assert_eq!(cursor(&app).1, 5);
    type_keys(&mut app, "k0");
    assert_eq!(cursor(&app), (DiffSide::Right, 4, 0));
    type_char(&mut app, 'k');
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0));
    type_keys(&mut app, "f2");
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 12));
    type_char(&mut app, ';');
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 13));
    type_char(&mut app, ',');
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 12));

    // `/` search with Enter, then `n` wrapping, then `?` backwards.
    type_keys(&mut app, "gg");
    type_keys(&mut app, "/GAMMA");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 4));
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_some());
    type_char(&mut app, 'n');
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 4));
    type_keys(&mut app, "?alpha");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
    type_char(&mut app, 'N');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));

    // Incremental search previews while typing and Esc restores the origin
    // without touching the diff text.
    let before = app.editor.diff.as_ref().unwrap().left_lines.clone();
    type_keys(&mut app, "/beta");
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 2, 4),
        "incsearch preview jumps to the first match while typing"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_none());
    assert!(app.status.is_empty(), "cancelled incsearch clears status");
    assert_eq!(app.editor.diff.as_ref().unwrap().left_lines, before);

    // Visual swap ends `o` moves the cursor to the other endpoint.
    type_keys(&mut app, "vll");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 5));
    assert_eq!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .selection_text()
            .as_deref(),
        Some("alp")
    );
    type_char(&mut app, 'o');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 0, 3),
        "o swaps the Visual endpoints"
    );
    assert_eq!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .selection_text()
            .as_deref(),
        Some("alp")
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Characterwise Visual selection: `vll` covers "alp" inclusively.
    type_char(&mut app, 'v');
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_keys(&mut app, "ll");
    // Cmd+C keeps its copy path even with Vim on and Visual active.
    app.handle_key(key(KeyCode::Char('c'), KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(
        crate::clipboard::read_string().as_deref(),
        Some("alp"),
        "Cmd+C copies the diff Visual selection"
    );
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_char(&mut app, 'y');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 5));
    assert_eq!(
        app.vim_registers.get(Some('0')).map(|e| (e.text, e.kind)),
        Some((
            "alp".to_string(),
            crate::vim_registers::RegisterKind::Charwise
        ))
    );

    // Visual Line over two rows copies each full line with newlines.
    type_keys(&mut app, "ggVj");
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    type_char(&mut app, 'y');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.vim_registers.get(None).map(|e| (e.text, e.kind)),
        Some((
            "fn alpha()\n\n".to_string(),
            crate::vim_registers::RegisterKind::Linewise
        ))
    );

    // `2yy`, `y$`, `yw` operators.
    type_keys(&mut app, "gg2yy");
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("fn alpha()\n\n".to_string())
    );
    type_keys(&mut app, ":3");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "0y$");
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("let beta = 1;".to_string())
    );
    type_keys(&mut app, "0yw");
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("let ".to_string()),
        "yw includes the trailing blank after the word"
    );
    type_char(&mut app, 'Y');
    assert_eq!(
        app.vim_registers.get(None).map(|e| (e.text, e.kind)),
        Some((
            "let beta = 1;\n".to_string(),
            crate::vim_registers::RegisterKind::Linewise
        )),
        "Y yanks the current line"
    );

    // `gv` reselects the last Visual range.
    type_keys(&mut app, "vll");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_keys(&mut app, "gv");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    assert_eq!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .selection_text()
            .as_deref(),
        Some("let")
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Tab switches the active side-by-side column; Shift+Tab switches back.
    assert_eq!(cursor(&app).0, DiffSide::Right);
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app).0, DiffSide::Left);
    app.handle_key(key(KeyCode::BackTab, KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(cursor(&app).0, DiffSide::Right);

    // `%` jumps to the matching bracket on the right side, and `Ctrl+d`
    // pages through the short document.
    type_keys(&mut app, "gg0%");
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 0, 9),
        "`fn alpha()` opens at 3 and closes at 9"
    );
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(cursor(&app).1, rows - 1);

    // `*` searches for the word under the cursor in the active column.
    type_keys(&mut app, "gg0fa");
    type_char(&mut app, '*');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
    assert_eq!(app.status, "/\\<alpha\\>");
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("let beta = 1;\n".to_string()),
        "search motions are read-only"
    );
    // `#` searches backward for the same word.
    type_char(&mut app, '#');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
    assert_eq!(app.status, "?\\<alpha\\>");
}

#[test]
fn diff_vim_extra_motions_cover_documented_keys() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let before = app.editor.diff.as_ref().unwrap().left_lines.clone();

    // Arrow keys map to the same cursor motions.
    app.handle_key(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 1));
    app.handle_key(key(KeyCode::Left, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 1, 0));
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));

    // WORD motions and their backward-end variants.
    type_keys(&mut app, "gg0W");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3), "W to alpha()");
    type_char(&mut app, 'B');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));
    type_char(&mut app, 'E');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 1), "E ends fn");
    type_char(&mut app, 'E');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 9), "E ends alpha()");
    type_keys(&mut app, "gg$ge");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 7), "ge ends alpha");
    type_keys(&mut app, "gE");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 1), "gE ends fn");

    // First/last non-blank and line-entry motions.
    type_keys(&mut app, "3G$^");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), "^ first non-blank");
    type_keys(&mut app, "g_");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 12), "g_ last non-blank");
    type_char(&mut app, '_');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), "_ first non-blank");
    type_char(&mut app, '+');
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0), "+ next line");
    type_char(&mut app, '-');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), "- previous line");

    // Column, line, percentage and file position motions.
    type_keys(&mut app, "3|");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 2), "3| column 3");
    type_keys(&mut app, "50%");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), "50% row 3 of 6");
    type_keys(&mut app, "5G");
    assert_eq!(cursor(&app), (DiffSide::Right, 4, 0), "5G row 5");
    type_keys(&mut app, "1G");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0), "1G row 1");

    // Paragraph, sentence, section and viewport motions.
    type_keys(&mut app, "gg0}");
    assert_eq!(
        cursor(&app).1,
        1,
        "close-brace motion moves to the blank line"
    );
    type_char(&mut app, '}');
    assert_eq!(cursor(&app).1, 5, "close-brace at the end reaches EOF");
    type_char(&mut app, '{');
    assert_eq!(cursor(&app).1, 1, "open-brace returns to the blank line");
    type_char(&mut app, '{');
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));
    type_keys(&mut app, "gg0)");
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 1, 0),
        ") next sentence boundary"
    );
    type_char(&mut app, ')');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), ") next block");
    type_char(&mut app, ')');
    assert_eq!(cursor(&app).1, 5);
    type_char(&mut app, '(');
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0), "( previous block");
    type_keys(&mut app, "gg0]]");
    assert_eq!(cursor(&app).1, 5, "]] last row with no section");
    type_keys(&mut app, "[[");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0), "[[ back to the top");
    type_char(&mut app, 'H');
    assert_eq!(cursor(&app).1, 0, "H top of viewport");
    type_char(&mut app, 'M');
    assert_eq!(cursor(&app).1, 2, "M middle of viewport");
    type_char(&mut app, 'L');
    assert_eq!(cursor(&app).1, 5, "L bottom of viewport");

    // Ctrl+g shows diff location; the read-only diff text is untouched.
    app.handle_key(key(KeyCode::Char('g'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(
        app.status.starts_with("diff 6/6 col "),
        "status={:?}",
        app.status
    );
    assert_eq!(app.editor.diff.as_ref().unwrap().left_lines, before);
}

#[test]
fn diff_vim_unified_deletion_supports_cursor_selection_and_hit_test() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let gone = tmp.path().join("gone.txt");
    std::fs::write(&gone, "removed line\nsecond line\nthird line\n").unwrap();
    app.editor.open_pinned(&gone).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    let label = tmp.path().join("gone.txt (HEAD)");
    app.editor.diff = Some(DiffData::build_unified_deletion(
        label,
        "removed line\nsecond line\nthird line\n",
    ));
    draw(&mut app, 100, 30);
    assert!(app.editor.diff.as_ref().unwrap().unified);

    // `j` creates the single-column Left cursor and renders a real caret.
    type_char(&mut app, 'j');
    assert_eq!(cursor(&app), (DiffSide::Left, 1, 0));
    assert!(
        app.editor.diff_caret_screen_pos().is_some(),
        "a unified deletion view must draw the Vim caret"
    );

    // Tab is a no-op in a single-column view.
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Left, 1, 0));

    // Clicking the body maps to (Left, row, column).
    let diff = app.editor.diff.as_ref().unwrap();
    let inner = app.editor.last_inner;
    let gutter = (diff.left_lines.len() + 1).to_string().len() as u16 + 1;
    let text_x = inner.x + gutter + 2;
    let body_top = inner.y + 1;
    let hit = crate::widgets::editor::diff_hit_test(diff, inner, text_x, body_top + 1);
    assert_eq!(hit, Some((DiffSide::Left, 1, 0)));
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: text_x,
        row: body_top + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(cursor(&app), (DiffSide::Left, 1, 0));

    // Visual selection copies the selected text and highlights without panic.
    type_keys(&mut app, "v2ly");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("sec".to_string())
    );

    // A click outside the text body clears both selection and Vim caret.
    let inner = app.editor.last_inner;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + inner.width / 2,
        row: inner.y + inner.height - 1,
        modifiers: KeyModifiers::NONE,
    });
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(diff.cursor.is_none(), "click outside clears the Vim caret");
    assert!(diff.selection.is_none());
    let _ = draw_buffer(&mut app, 100, 30);
}

/// A unified deletion view paints find hits (both active and inactive) from
/// the same state the side-by-side renderer reads.
#[test]
fn diff_vim_unified_search_draws_find_highlights() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let gone = tmp.path().join("gone.txt");
    std::fs::write(&gone, "removed line\nsecond line\nthird line\n").unwrap();
    app.editor.open_pinned(&gone).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.diff = Some(DiffData::build_unified_deletion(
        tmp.path().join("gone.txt (HEAD)"),
        "removed line\nsecond line\nthird line\n",
    ));
    draw(&mut app, 100, 30);

    let (text_x, body_top) = {
        let diff = app.editor.diff.as_ref().unwrap();
        let inner = app.editor.last_inner;
        let geo = crate::widgets::editor::diff_geometry(diff, inner);
        let (_, left_cols, right_cols) = app.diff_find_viewport();
        assert_eq!(
            left_cols, geo.unified_text_w as usize,
            "Cmd+F viewport shares the unified text width"
        );
        assert_eq!(right_cols, 0, "unified has no right column");
        (geo.unified_text_x, geo.body_top)
    };
    let before = draw_buffer(&mut app, 100, 30);
    let row_bg_before = |row: u16, col: u16| before[(text_x + col, body_top + row)].bg;

    // `/line` lands on the first hit in row 0, column 8 (`removed line`);
    // row 1 also contains `line` at column 7 as an inactive match.
    type_keys(&mut app, "/line");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let active = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .find
        .active
        .expect("search sets an active diff match");
    assert_eq!((active.row, active.col_chars, active.len_chars), (0, 8, 4));
    assert_eq!(active.side, DiffSide::Left);

    let after = draw_buffer(&mut app, 100, 30);
    // Active match cells in row 0 changed background.
    for col in 8..12u16 {
        assert_ne!(
            after[(text_x + col, body_top)].bg,
            row_bg_before(0, col),
            "active unified find match at col {col} must be highlighted"
        );
    }
    // Inactive match cells in row 1 changed background too.
    for col in 7..11u16 {
        assert_ne!(
            after[(text_x + col, body_top + 1)].bg,
            row_bg_before(1, col),
            "inactive unified find match at col {col} must be highlighted"
        );
    }
    // Surrounding cells keep their original background.
    assert_eq!(
        after[(text_x + 7, body_top)].bg,
        row_bg_before(0, 7),
        "cell before the match stays untouched"
    );
    assert_eq!(
        after[(text_x + 12, body_top)].bg,
        row_bg_before(0, 12),
        "cell after the match stays untouched"
    );
}

#[test]
fn diff_vim_read_only_refuses_edits_and_leaves_hidden_buffer_and_file_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let buf = tmp.path().join("buf.txt");
    std::fs::write(&buf, "keep me\n").unwrap();
    let left = tmp.path().join("l.txt");
    let right = tmp.path().join("r.txt");
    std::fs::write(&left, "old line\n").unwrap();
    std::fs::write(&right, "new line\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&buf).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);
    let text_tab = app.editor.active_index();
    app.editor.open_diff(&left, &right).unwrap();
    draw(&mut app, 120, 40);
    let diff_tab = app.editor.active_index();
    assert_ne!(text_tab, diff_tab);
    let diff_lines_before = app.editor.lines.clone();
    let left_before = std::fs::read_to_string(&left).unwrap();
    let right_before = std::fs::read_to_string(&right).unwrap();
    let buf_before = std::fs::read_to_string(&buf).unwrap();

    // Every editing motion/command must be refused and return to Normal.
    for seq in [
        "i", "a", "o", "x", "dd", "~", "p", "J", "diw", "ci\"", "Ctrl+r", "3i",
    ] {
        if seq == "Ctrl+r" {
            app.handle_key(key(KeyCode::Char('r'), KeyModifiers::CONTROL))
                .unwrap();
        } else {
            type_keys(&mut app, seq);
        }
        assert_eq!(
            app.vim.mode(),
            VimMode::Normal,
            "{seq} must be refused in a diff view"
        );
        assert!(
            app.status.contains("read-only"),
            "{seq} must say the diff is read-only, got {:?}",
            app.status
        );
        assert_eq!(
            app.editor.lines, diff_lines_before,
            "{seq} must not edit the hidden editor buffer"
        );
        assert!(!app.editor.dirty, "{seq} must not dirty the diff tab");
        assert_eq!(std::fs::read_to_string(&left).unwrap(), left_before);
        assert_eq!(std::fs::read_to_string(&right).unwrap(), right_before);
        assert_eq!(std::fs::read_to_string(&buf).unwrap(), buf_before);
        // Clear the status before the next sequence checks it.
        app.status.clear();
    }

    // `ZZ` is a save-and-close intent; in a diff it is refused, not saved.
    type_keys(&mut app, "ZZ");
    assert!(app.status.contains("read-only"));
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.active_index(), diff_tab);
    assert!(app.editor.diff.is_some());
    assert_eq!(std::fs::read_to_string(&buf).unwrap(), buf_before);

    // Returning to the text tab still has the untouched buffer and can edit.
    app.editor.select(text_tab);
    assert_eq!(app.editor.lines, vec!["keep me".to_string()]);
    assert!(!app.editor.dirty);
    assert!(app.editor.diff.is_none());
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert, "text tab keeps Insert");
    type_char(&mut app, 'Z');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.lines, vec!["Zkeep me".to_string()]);
    assert_eq!(std::fs::read_to_string(&buf).unwrap(), buf_before);
    // The diff tab never appeared in the text tab.
    app.editor.select(diff_tab);
    assert_eq!(std::fs::read_to_string(&left).unwrap(), left_before);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), right_before);
}

#[test]
fn diff_vim_sur_keep_hunk_keys_and_pending_input_wins() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();

    // Bare `s`/`u` are the diff hunk shortcuts, so a static diff answers
    // with the hunk-action error instead of the Vim read-only error.
    type_char(&mut app, 's');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.status.contains("working-tree diff"),
        "bare s must stage the hunk, got {:?}",
        app.status
    );
    app.status.clear();
    type_char(&mut app, 'u');
    assert!(
        app.status.contains("working-tree diff"),
        "bare u must unstage the hunk, got {:?}",
        app.status
    );
    app.status.clear();
    type_char(&mut app, 'S');
    assert!(
        app.status.contains("working-tree diff"),
        "uppercase S must keep the stage-hunk shortcut, got {:?}",
        app.status
    );
    app.status.clear();
    type_char(&mut app, 'U');
    assert!(
        app.status.contains("working-tree diff"),
        "uppercase U must keep the unstage-hunk shortcut, got {:?}",
        app.status
    );
    app.status.clear();

    // A pending count owns the following `s`: `2s` is a Vim change-lines
    // command, refused as read-only, not a hunk shortcut.
    type_keys(&mut app, "2s");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.status.contains("read-only"),
        "2s must go through Vim's change operator, got {:?}",
        app.status
    );
    app.status.clear();

    // `f` then `s`: the pending find consumes `s` as its target character.
    type_char(&mut app, 'f');
    assert!(app.vim.has_pending(), "f arms a pending character find");
    type_char(&mut app, 's');
    assert_eq!(
        app.vim_last_find,
        Some((FindKind::CharForward, 's')),
        "s after f is the find target, not a hunk shortcut"
    );
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim.has_pending());
    assert!(
        app.status.is_empty(),
        "fs must not trigger a hunk action; status={:?}",
        app.status
    );

    // `:` command mode owns s as part of the Ex command line.
    type_keys(&mut app, ":s/a/b/");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.status.contains("read-only"),
        ":s/// must be refused as read-only, got {:?}",
        app.status
    );

    // `:noh` clears the search highlight; `:q` closes the diff tab.
    type_keys(&mut app, "/alpha");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_some());
    type_keys(&mut app, ":noh");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(diff.find.active.is_none());
    assert!(diff.find.needle.is_none());

    // `Ctrl+l` clears the highlighted search too.
    type_keys(&mut app, "/GAMMA");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_some());
    app.handle_key(key(KeyCode::Char('l'), KeyModifiers::CONTROL))
        .unwrap();
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(diff.find.active.is_none());
    assert!(diff.find.needle.is_none());

    // Invalid and missing patterns report a status and leave no highlight.
    type_keys(&mut app, "/[");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.status.contains("Invalid pattern"),
        "status={:?}",
        app.status
    );
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_none());
    app.status.clear();
    type_keys(&mut app, "/zzzz");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.status.contains("Pattern not found"),
        "status={:?}",
        app.status
    );
    app.status.clear();

    // `d/pat` is an editing operator: refused without moving the cursor.
    type_keys(&mut app, "gg0");
    let before = cursor(&app);
    type_keys(&mut app, "d/alpha");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        cursor(&app),
        before,
        "refused search operator leaves the cursor"
    );
    assert!(app.status.contains("read-only"), "status={:?}", app.status);
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_none());
}

#[test]
fn diff_vim_visual_selection_feeds_hunk_stage_unstage_and_revert_keys() {
    let tmp = make_committed_repo();
    let root = tmp.path();
    let f = root.join("v.txt");
    std::fs::write(&f, "one\ntwo\nthree\n").unwrap();
    git_ok(root, &["add", "v.txt"]);
    git_ok(root, &["commit", "-q", "-m", "v"]);
    std::fs::write(&f, "one\nTWO\nthree\n").unwrap();

    let mut app = App::new(root.to_path_buf()).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("v.txt (HEAD)"),
            "one\ntwo\nthree\n",
            &f,
            true,
        )
        .unwrap();
    draw(&mut app, 120, 40);
    let replaced = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .position(|r| matches!(r, crate::diff::DiffRow::Replaced { .. }))
        .expect("the fixture has a replaced row");

    // Visual select the replaced row, then `s`: the hunk is staged, and Vim
    // leaves Visual mode with the selection cleared.
    type_keys(&mut app, "j");
    assert_eq!(cursor(&app).1, replaced);
    type_keys(&mut app, "vl");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_keys(&mut app, "s");
    assert_eq!(app.vim.mode(), VimMode::Normal, "{}", app.status);
    assert!(
        app.editor
            .diff
            .as_ref()
            .is_none_or(|d| d.selection.is_none()),
        "s must leave Visual mode without a stale selection"
    );
    let staged = git_stdout(root, &["diff", "--cached"]);
    assert!(
        staged.contains("+TWO"),
        "s in a diff must stage the hunk under the Vim selection: {staged}\n{}",
        app.status
    );

    // `u` on a staged hunk takes it back out of the index.
    app.editor.select(app.editor.active_index());
    if app.editor.diff.is_some() {
        // `s` refreshes the diff view; park the cursor back on the change.
        type_char(&mut app, 'G');
        type_char(&mut app, 'k');
        type_char(&mut app, 'u');
        let staged_after = git_stdout(root, &["diff", "--cached"]);
        assert!(
            !staged_after.contains("+TWO"),
            "u in a diff must unstage the hunk: {staged_after}\n{}",
            app.status
        );
    }

    // `R` asks for confirmation and leaves the working file untouched until
    // confirmed; cancelling keeps both disk and the new selection state.
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("v.txt (HEAD)"),
            "one\ntwo\nthree\n",
            &f,
            true,
        )
        .unwrap();
    draw(&mut app, 120, 40);
    type_keys(&mut app, "jR");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.diff.as_ref().unwrap().selection, None);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\nTWO\nthree\n");
    app.cancel_pending_revert_hunk();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\nTWO\nthree\n");
}

#[test]
fn diff_vim_window_actions_clear_visual_and_pending_state() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, "vll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_some());

    // `Ctrl+w v` splits into a side-by-side group, leaving the diff in
    // clean Normal mode with no Visual selection or stale prefix.
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    type_char(&mut app, 'v');
    assert!(app.editor_layout.is_split(), "Ctrl+w v creates a split");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim_pane_window);
    assert!(!app.vim.has_pending());
    assert!(!app.vim.has_pending_operator());

    // `Ctrl+w w` cycles to the other group and still clears modal state.
    let before = app.editor_layout.active_dfs_index();
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    type_char(&mut app, 'w');
    assert_ne!(app.editor_layout.active_dfs_index(), before);
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim_pane_window);
    assert!(!app.vim.has_pending());

    // `Ctrl+w` followed by Esc drops the pane prefix and does not leak it.
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(app.vim.is_pending_window());
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(!app.vim.is_pending_window());
    assert_eq!(app.vim.mode(), VimMode::Normal);
}

#[test]
fn diff_vim_ctrl_w_s_is_a_split_and_hjkl_move_between_groups() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // `s` is the stage-hunk shortcut, but after `Ctrl+w` the pending window
    // prefix owns it: this splits, it does not stage anything.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 's');
    assert!(
        app.editor_layout.is_split(),
        "Ctrl+w s must split, not run stage-hunk"
    );
    assert_eq!(
        app.editor_layout.root_split_dir(),
        Some(crate::app::editor_layout::SplitDir::Vertical)
    );
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim.is_pending_window());
    assert!(!app.vim.has_pending());
    assert!(
        !app.status.contains("Hunk actions"),
        "Ctrl+w s must not reach the hunk action: {:?}",
        app.status
    );

    // The new focused group is the on-disk text file, where `i` inserts.
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Ctrl+w k moves up to the diff: `i` is refused as read-only.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'k');
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.status.contains("read-only"), "status={:?}", app.status);
    app.status.clear();

    // Ctrl+w j moves back down to the text group: `i` enters Insert.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
}

#[test]
fn diff_vim_remap_and_keybinding_context_match_normal_and_visual_modes() {
    use crate::keymap::Keymap;
    use crate::vim_remap::RemapMode;

    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.keymap = Keymap::from_json(
        r#"[
            {"key": "Z", "vim": "G", "when": "vim_normal"},
            {"key": "Q", "vim": "gg", "when": "vim_any_visual"}
        ]"#,
    );
    app.rebuild_vim_remap();

    assert_eq!(app.vim_input_context(), Some(RemapMode::Normal));
    let ctx = app.key_context_full();
    assert!(ctx.vim_active, "diff tab is a Vim input context");
    assert_eq!(ctx.vim_mode, RemapMode::Normal);

    // A `vim_normal` remap fires in the diff: `Z` -> `G` goes to the end.
    type_char(&mut app, 'Z');
    assert_eq!(cursor(&app).1, 5);

    // Visual context is reflected by both shared predicates.
    type_char(&mut app, 'v');
    assert_eq!(app.vim_input_context(), Some(RemapMode::Visual));
    assert_eq!(app.key_context_full().vim_mode, RemapMode::Visual);
    type_char(&mut app, 'Q');
    assert_eq!(cursor(&app).1, 0, "visual Q -> gg in the diff");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim_input_context(), Some(RemapMode::Normal));

    // The search command line is its own remap bucket and does not fall back
    // to the text editor.
    type_char(&mut app, '/');
    assert_eq!(app.vim_input_context(), Some(RemapMode::Search));
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
}

#[test]
fn diff_cursor_is_the_single_source_for_caret_actions_and_rebuilds() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.action_row(), 0);

    // Vim cursor drives hunk action_row and Enter's target row.
    type_keys(&mut app, "jj");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 0));
    assert_eq!(app.editor.diff.as_ref().unwrap().action_row(), 2);
    assert_eq!(app.editor.diff.as_ref().unwrap().caret_row(), Some(2));

    // Mouse selection sets the cursor too, and clearing a Visual selection
    // keeps it on the last selected character (not one past the end).
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.set_normal_cursor(DiffCursor::new(DiffSide::Right, 0, 1));
        diff.set_visual_selection(
            DiffSide::Right,
            (0, 1),
            DiffCursor::new(DiffSide::Right, 0, 3),
        );
        diff.clear_selection();
        assert_eq!(diff.caret(), Some((DiffSide::Right, 0, 3)));
    }
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.select_word_at(DiffSide::Left, 0, 5);
        assert_eq!(diff.selection_text().as_deref(), Some("alpha"));
        assert_eq!(
            diff.caret(),
            Some((DiffSide::Left, 0, 7)),
            "word selection leaves the cursor on its last character"
        );
    }

    // `carry_view_from` keeps the clamped cursor across a view rebuild when
    // the rows are unchanged.
    {
        let old = app.editor.diff.as_ref().unwrap();
        let mut fresh = DiffData::build(
            old.left_path.clone(),
            old.right_path.clone(),
            old.left_lines.clone(),
            old.right_lines.clone(),
        );
        fresh.carry_view_from(old);
        assert_eq!(
            fresh.caret(),
            Some((DiffSide::Left, 0, 7)),
            "carry_view_from preserves the caret column clamped to the side"
        );

        // Across rebuilt rows the old index would name whatever now sits
        // there, and `action_row` reads it before falling back to `scroll`,
        // so the cursor is dropped instead of clamped onto the wrong row.
        let mut tiny = DiffData::build(
            old.left_path.clone(),
            old.right_path.clone(),
            vec![String::from("a")],
            vec![String::from("b")],
        );
        tiny.carry_view_from(old);
        assert_eq!(
            tiny.caret(),
            None,
            "carry_view_from drops a cursor that names old rows"
        );
        tiny.scroll = 0;
        assert_eq!(
            tiny.action_row(),
            0,
            "hunk actions fall back to the viewport after rows are rebuilt"
        );
    }
}

/// A refresh that rewrites the rows must drop the Vim cursor, and the next
/// hunk action must read the new rows rather than the stale cursor index.
#[test]
fn diff_vim_refresh_drops_stale_cursor_before_hunk_actions() {
    let (tmp, f) = repo_with_seed("a\nb\nc\nd\ne\n");
    let root = tmp.path().to_path_buf();
    let mut app = App::new(root.clone()).unwrap();
    std::fs::write(&f, "a\nB\nc\nd\nE\n").unwrap();
    app.editor
        .open_head_diff_with_text(
            std::path::PathBuf::from("seed.txt (HEAD)"),
            "a\nb\nc\nd\ne\n",
            &f,
            true,
        )
        .unwrap();
    app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
        root: root.clone(),
        rel: String::from("seed.txt"),
    });
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);

    // Park the Vim cursor on the trailing `e -> E` hunk.
    type_char(&mut app, 'G');
    let stale_row = cursor(&app).1;
    assert_eq!(stale_row, 4);
    assert_eq!(app.editor.diff.as_ref().unwrap().action_row(), 4);
    // Make sure the cursor is the input to the hunk action.
    assert!(app.editor.diff.as_ref().unwrap().nav_anchor.is_none());

    // A new change above shifts the hunk under the remembered index.
    rewrite_later(&f, "A\nB\nc\nd\nE\n");
    assert!(app.refresh_open_diff_views(false, &[], &no_paths()));
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(
            diff.caret(),
            None,
            "the cursor must not survive rows it no longer describes"
        );
        assert_eq!(
            diff.action_row(),
            diff.scroll,
            "hunk actions fall back to the viewport after a rebuilt diff"
        );
        assert_ne!(diff.action_row(), stale_row);
    }

    // `S` stages the hunk at the viewport (`A` and `B` rows), not the stale
    // trailing hunk the old cursor pointed at.
    type_char(&mut app, 'S');
    assert_eq!(
        git_stdout_untrimmed(&root, &["show", ":0:seed.txt"]),
        "A\nB\nc\nd\ne\n",
        "S after refresh must stage the viewport hunk, not the old row: {:?}",
        app.status
    );
}

/// Vim search keeps zero-width matches (`^`, `$`, `^$`, `\<`, ...) that the
/// highlighter skips because they cover no cells.
#[test]
fn diff_vim_search_keeps_zero_width_matches() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();

    // `/^$` lands on the empty row between the first and third rows.
    type_keys(&mut app, "/^$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 1, 0));
    let active = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .find
        .active
        .expect("zero-width `^$` match must be found");
    assert_eq!((active.row, active.col_chars, active.len_chars), (1, 0, 0));

    // `/^` hops to the next line start.
    type_keys(&mut app, "gg/^");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 1, 0));

    // `/$` matches at the end of the current row; the Normal cursor clamps
    // to its last character while the match keeps its zero-width end column.
    type_keys(&mut app, "gg/$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let row0_len = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .side_line_len(0, DiffSide::Right);
    assert_eq!(cursor(&app), (DiffSide::Right, 0, row0_len - 1));
    let active = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .find
        .active
        .expect("zero-width `$` match must be found");
    assert_eq!(
        (active.row, active.col_chars, active.len_chars),
        (0, row0_len, 0)
    );

    // Repeating `/$` with `n` starts from the exact row-end hit, not the
    // clamped cursor column: it moves to the next row's end instead of
    // selecting row 0's end again.
    let row_len = |app: &App, row: usize| {
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .side_line_len(row, DiffSide::Right)
    };
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 1, 0),
        "n from row 0's end lands on the empty row's end"
    );
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 2, row_len(&app, 2) - 1),
        "n advances to the next row's end"
    );
    type_char(&mut app, 'N');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 1, 0),
        "N steps back to the previous row's end"
    );

    // Wrapping: from the last row's end `n` returns to row 0's end, and from
    // row 0's end `N` wraps to the last row's end.
    type_keys(&mut app, "G/$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    let last = 5;
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, last, row_len(&app, last) - 1)
    );
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 0, row_len(&app, 0) - 1),
        "n wraps to the first row's end"
    );
    type_char(&mut app, 'N');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, last, row_len(&app, last) - 1),
        "N wraps to the last row's end"
    );

    // After moving away from the active hit, `n` searches from the caret
    // again rather than from the old active row end.
    type_keys(&mut app, "gg/$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "gg");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 0));
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 0, row_len(&app, 0) - 1),
        "n from row 0 col 0 finds row 0's end, not row 1's"
    );

    // `\<` (start of word) finds the next word boundary at column 3.
    type_keys(&mut app, "gg0/\\<");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
}

#[test]
fn diff_vim_long_diff_keeps_cursor_and_scroll_in_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    let left_text: String = (0..80).map(|i| format!("line {i:02}\n")).collect();
    let right_text: String = (0..80)
        .map(|i| {
            if i % 20 == 5 {
                format!("CHANGED {i:02}\n")
            } else {
                format!("line {i:02}\n")
            }
        })
        .collect();
    std::fs::write(&left, &left_text).unwrap();
    std::fs::write(&right, &right_text).unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left, &right).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 20);
    assert!(app.editor.last_inner.height >= 5);
    let body_rows = app.editor.last_inner.height as usize - 2;
    assert!(body_rows >= 3, "test needs a multi-row viewport");

    // Moving past the bottom of the viewport scrolls the diff with the
    // cursor, and the caret screen position stays available after render.
    for _ in 0..body_rows + 3 {
        type_char(&mut app, 'j');
    }
    draw(&mut app, 120, 20);
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(diff.scroll > 0, "cursor past the fold must scroll the view");
    let (side, row, _) = cursor(&app);
    assert!(
        (diff.scroll..diff.scroll + body_rows).contains(&row),
        "cursor row {row} must stay inside {}..{} (side {side:?})",
        diff.scroll,
        diff.scroll + body_rows
    );
    assert!(
        app.editor.diff_caret_screen_pos().is_some(),
        "scrolled caret must still be painted"
    );

    // `G` reaches the last row and `gg` returns to the top, resetting scroll.
    type_char(&mut app, 'G');
    draw(&mut app, 120, 20);
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(cursor(&app).1, diff.rows.len() - 1);
    assert!(app.editor.diff_caret_screen_pos().is_some());
    type_keys(&mut app, "gg");
    draw(&mut app, 120, 20);
    assert_eq!(cursor(&app).1, 0);
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 0);

    // Page and line scrolling motions stay inside the long diff.
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);
    app.handle_key(ctrl('f')).unwrap();
    assert!(cursor(&app).1 > 0, "Ctrl+f pages down");
    app.handle_key(ctrl('b')).unwrap();
    assert_eq!(cursor(&app).1, 0, "Ctrl+b pages back up");
    app.handle_key(ctrl('d')).unwrap();
    let half_row = cursor(&app).1;
    assert!(
        half_row > 0 && half_row < body_rows,
        "Ctrl+d moves half a page: {half_row}"
    );
    app.handle_key(ctrl('u')).unwrap();
    assert_eq!(cursor(&app).1, 0, "Ctrl+u moves half a page back up");
    app.handle_key(ctrl('e')).unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().scroll,
        1,
        "Ctrl+e scrolls one line down"
    );
    app.handle_key(ctrl('y')).unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().scroll,
        0,
        "Ctrl+y scrolls one line back"
    );
    type_keys(&mut app, "gg");

    // `zt`/`zz`/`zb` reposition the viewport around the cursor row.
    type_keys(&mut app, "20jzt");
    draw(&mut app, 120, 20);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert_eq!(cursor(&app).1, 20);
        assert_eq!(diff.scroll, 20, "zt puts the cursor row at the top");
    }
    type_char(&mut app, 'L');
    draw(&mut app, 120, 20);
    assert_eq!(
        cursor(&app).1,
        20 + body_rows - 1,
        "L lands at the bottom of the viewport"
    );
    type_char(&mut app, 'H');
    draw(&mut app, 120, 20);
    assert_eq!(cursor(&app).1, 20, "H lands at the top of the viewport");
    type_char(&mut app, 'M');
    draw(&mut app, 120, 20);
    assert_eq!(
        cursor(&app).1,
        20 + (body_rows - 1) / 2,
        "M lands in the middle of the viewport"
    );
    type_char(&mut app, 'H');
    draw(&mut app, 120, 20);
    assert_eq!(cursor(&app).1, 20);
    type_keys(&mut app, "zz");
    draw(&mut app, 120, 20);
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(
            diff.scroll < 20,
            "zz centers the cursor row: scroll={} row={} body_rows={body_rows} inner={:?}",
            diff.scroll,
            cursor(&app).1,
            app.editor.last_inner
        );
        assert!(diff.scroll + body_rows > 20);
    }
    type_keys(&mut app, "zb");
    draw(&mut app, 120, 20);
    assert!(app.editor.diff_caret_screen_pos().is_some());
}

#[test]
fn diff_vim_refuses_text_object_yank_edits_and_closes_read_only_with_q() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let before = app.editor.diff.as_ref().unwrap().left_lines.clone();

    // Text objects are not implemented in the diff yank path yet: refuse
    // cleanly instead of changing the buffer or entering operator pending.
    type_keys(&mut app, "yiw");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim.has_pending());
    assert!(app.status.contains("read-only"));
    assert_eq!(app.editor.diff.as_ref().unwrap().left_lines, before);

    // `:q` closes the read-only diff tab without prompting.
    type_keys(&mut app, ":q");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.is_none());
}

#[test]
fn diff_vim_enter_visual_opens_file_and_ex_quit_variants() {
    // `:q!` closes the read-only diff without prompting.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, ":q!");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.is_none(), ":q! closes the diff tab");

    // `Ctrl+w q` closes the diff tab through the window-action path.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    type_char(&mut app, 'q');
    assert!(app.editor.diff.is_none(), "Ctrl+w q closes the diff tab");

    // Enter in Visual leaves Visual first and opens the file/line under the
    // preserved cursor.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, "jlvll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.editor.selection.is_none(),
        "Visual selection is dropped"
    );
    assert!(
        app.editor.diff.is_none(),
        "Enter opens the file under the caret"
    );
    assert!(app.editor.path.is_some());

    // `:qa` quits when nothing is unsaved; `:qa!` quits and drops changes.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, ":qa");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.quit, ":qa quits a clean editor");

    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, ":qa!");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.quit, ":qa! quits");
}

#[test]
fn diff_vim_qa_asks_before_dropping_unsaved_text_tab() {
    let tmp = tempfile::tempdir().unwrap();
    let buf = tmp.path().join("buf.txt");
    let left = tmp.path().join("l.txt");
    let right = tmp.path().join("r.txt");
    std::fs::write(&buf, "keep\n").unwrap();
    std::fs::write(&left, "old\n").unwrap();
    std::fs::write(&right, "new\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&buf).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    draw(&mut app, 120, 40);
    type_char(&mut app, 'i');
    type_char(&mut app, 'Z');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.dirty);
    app.editor.open_diff(&left, &right).unwrap();
    draw(&mut app, 120, 40);

    type_keys(&mut app, ":qa");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.pending_unsaved, Some(crate::app::UnsavedExit::Quit));
    assert!(
        !app.quit,
        "an unsaved text tab must not be dropped silently"
    );
}

#[test]
fn diff_vim_normalizes_modes_when_switching_between_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    let buf = tmp.path().join("buf.txt");
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&buf, "keep me\n").unwrap();
    std::fs::write(&left, "old line\nsecond\n").unwrap();
    std::fs::write(&right, "new line\nsecond\n").unwrap();

    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&buf).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);
    let text_tab = app.editor.active_index();
    let lines_before = app.editor.lines.clone();
    app.editor.open_diff(&left, &right).unwrap();
    draw(&mut app, 120, 40);
    let diff_tab = app.editor.active_index();
    assert_ne!(text_tab, diff_tab);

    // Insert left over on a text tab is normalized before a diff key can
    // reach the hidden buffer.
    app.editor.select(text_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'x');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.status.contains("read-only"), "status={:?}", app.status);
    app.status.clear();
    app.editor.select(text_tab);
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.lines, lines_before);
    assert!(!app.editor.dirty, "x must not dirty the hidden text buffer");
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);

    // A Visual mode whose diff selection vanished normalizes on the next key.
    type_char(&mut app, 'v');
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.editor.diff.as_mut().unwrap().selection = None;
    type_char(&mut app, 'j');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());

    // Leaving a diff Visual for an editable tab clears the modal state
    // before the next key acts on the text buffer.
    type_keys(&mut app, "ggvll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.status.clear();
    app.editor.select(text_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'l');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.editor.selection.is_none(),
        "no Visual selection leaked into the text tab"
    );
    assert!(app.status.is_empty());
    assert_eq!(app.editor.lines, lines_before);
}

#[test]
fn text_visual_block_on_empty_line_survives_the_next_key() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("block.txt");
    std::fs::write(&f, "\nabc\ndef\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 100, 30);

    // On the empty first line `vim_block_select` leaves `editor.selection`
    // empty even though the Visual Block is live. The next `j` must grow the
    // block instead of being normalized back to Normal mode.
    app.handle_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert!(app.editor.selection.is_none());
    assert!(app.vim_block_anchor.is_some());
    type_char(&mut app, 'j');
    assert_eq!(
        app.vim.mode(),
        VimMode::VisualBlock,
        "the empty-line block must survive the next key"
    );
    assert!(app.vim_block_anchor.is_some());
    assert!(
        app.editor.selection.is_some(),
        "moving onto a non-empty row paints the block"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.selection.is_none());
}

/// The Visual Block anchor/head live on `App`, not on an editor tab. A tab
/// switch that bypasses `leave_editor_tab` (tab-bar click, Cmd+number, quick
/// open) must still drop the old tab's block before the next key can act on
/// the new buffer.
#[test]
fn text_visual_block_does_not_leak_across_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    let one = tmp.path().join("one.txt");
    let two = tmp.path().join("two.txt");
    // An empty first line keeps `editor.selection` empty while the App-level
    // block anchor/head are live, the state the stale check must catch.
    std::fs::write(&one, "\nabc\ndef\n").unwrap();
    std::fs::write(&two, "keep me\nsecond\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&one).unwrap();
    app.editor.open_pinned(&two).unwrap();
    assert_eq!(app.editor.tab_count(), 2, "precondition: two text tabs");
    app.editor.select(0);
    assert_eq!(app.editor.path.as_deref(), Some(one.as_path()));
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 100, 30);

    // Hatch a live Visual Block in tab 0: the empty-line start leaves
    // `editor.selection` None, then `j` grows it across both following rows.
    app.handle_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert!(app.editor.selection.is_none());
    assert!(app.vim_block_anchor.is_some());
    assert!(app.vim_block_editor.is_some());
    type_char(&mut app, 'j');
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert!(app.editor.selection.is_some());
    type_char(&mut app, 'j');
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert!(
        !app.editor.carets.is_empty(),
        "precondition: the block painted extra carets on the other rows"
    );

    // Switch straight through `Editor::select`, the path taken by a tab-bar
    // click, Cmd+number and quick open: `leave_editor_tab` never runs, and
    // tab 1 has no selection of its own.
    app.editor.select(1);
    assert_eq!(app.editor.path.as_deref(), Some(two.as_path()));

    // The first key in tab 1 must normalize the stale block before `d` can
    // act on it. In Normal `d` only starts a pending operator; a leaked
    // Visual Block would delete the block's rows from tab 1.
    type_char(&mut app, 'd');
    assert_eq!(
        app.vim.mode(),
        VimMode::Normal,
        "the old tab's block must be normalized before acting"
    );
    assert!(!app.vim_visual_block, "no block state leaks into tab 1");
    assert!(app.vim_block_anchor.is_none());
    assert!(app.vim_block_head.is_none());
    assert!(app.vim_block_editor.is_none());
    assert_eq!(
        app.editor.lines,
        vec!["keep me".to_string(), "second".to_string()],
        "tab 1's buffer must not be deleted by the stale block"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.editor.lines,
        vec!["keep me".to_string(), "second".to_string()]
    );

    // Returning to tab 0 must clear the selection and extra carets the
    // dropped block left on that editor, so `i` types into one place only.
    app.editor.select(0);
    assert_eq!(app.editor.path.as_deref(), Some(one.as_path()));
    let lines_before = app.editor.lines.clone();
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert!(
        app.editor.selection.is_none(),
        "the old block selection is cleared on return"
    );
    assert!(
        app.editor.carets.is_empty(),
        "the old block's extra carets are cleared on return"
    );
    type_char(&mut app, 'Z');
    let changed = app
        .editor
        .lines
        .iter()
        .zip(&lines_before)
        .filter(|(now, before)| now != before)
        .count();
    assert_eq!(
        changed, 1,
        "only the primary caret types after returning: {:?}",
        app.editor.lines
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
}

#[test]
fn diff_vim_visual_colon_range_and_exit_clear_visual_state() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();

    // `v:` then Esc leaves Visual and clears the diff selection/anchor.
    type_keys(&mut app, "vll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_char(&mut app, ':');
    assert_eq!(app.vim.mode(), VimMode::Command);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());
    assert!(
        app.vim.visual_anchor().is_none(),
        "stale Visual anchor cleared"
    );
    // A fresh `v` anchors at the current cursor, not the old selection.
    type_char(&mut app, 'v');
    assert_eq!(
        app.editor
            .diff
            .as_ref()
            .unwrap()
            .selection_text()
            .as_deref(),
        Some(" "),
        "new Visual starts at the current cursor"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // A search highlight is cleared by `:noh` typed from Visual mode, whose
    // Ex line was prefilled with the `'<,'>` range.
    type_keys(&mut app, "/alpha");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_some());
    type_keys(&mut app, "ggvll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_char(&mut app, ':');
    type_keys(&mut app, "noh");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.status, "Search highlight cleared");
    let diff = app.editor.diff.as_ref().unwrap();
    assert!(
        diff.selection.is_none(),
        "Visual selection cleared after :noh"
    );
    assert!(diff.find.active.is_none());
    assert!(diff.find.needle.is_none());
    assert!(!app.vim_visual_line && !app.vim_visual_block);
    assert!(app.vim.visual_anchor().is_none());

    // `v:` -> `:q` also strips the range and closes the diff tab.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    type_keys(&mut app, "vll");
    type_char(&mut app, ':');
    type_keys(&mut app, "q");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.diff.is_none(), "Visual :q closes the diff tab");
}

#[test]
fn diff_vim_search_origin_is_dropped_when_clicking_another_tab() {
    use crossterm::event::MouseButton;

    let tmp = tempfile::tempdir().unwrap();
    let buf = tmp.path().join("buf.txt");
    let left = tmp.path().join("left.txt");
    let right = tmp.path().join("right.txt");
    std::fs::write(&buf, "keep me\n").unwrap();
    std::fs::write(
        &left,
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\n",
    )
    .unwrap();
    std::fs::write(
        &right,
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\nlet extra = 4;\n",
    )
    .unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&buf).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);
    let text_tab = app.editor.active_index();
    app.editor.open_diff(&left, &right).unwrap();
    draw(&mut app, 120, 40);
    let diff_tab = app.editor.active_index();
    assert_ne!(text_tab, diff_tab);

    // Start a preview from row 1, leaving the preview cursor on `beta` (row 2).
    type_char(&mut app, 'j');
    type_keys(&mut app, "/beta");
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 4));
    assert!(app.diff_vim_incsearch_origin.is_some());

    // Clicking the text tab drops the half-typed search and its diff origin.
    // Aim inside the tab's label (not its left edge, which can sit on the
    // sidebar seam in the test layout).
    let (tab_x, tab_y) = tab_cell(&app, text_tab);
    let text_cell = (tab_x + 2, tab_y);
    assert_eq!(app.editor.tab_at(text_cell.0, text_cell.1), Some(text_tab));
    press(&mut app, MouseButton::Left, text_cell);
    assert_eq!(app.editor.active_index(), text_tab);
    assert!(app.editor.diff.is_none());
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim.has_half_typed_command());
    assert!(
        app.diff_vim_incsearch_origin.is_none(),
        "diff search origin must not survive a tab switch"
    );

    // Back in the diff, a new search starts from the current cursor and Esc
    // restores that new origin, not the abandoned search's row 1.
    draw(&mut app, 120, 40);
    let (diff_x, diff_y) = tab_cell(&app, diff_tab);
    let diff_cell = (diff_x + 2, diff_y);
    assert_eq!(app.editor.tab_at(diff_cell.0, diff_cell.1), Some(diff_tab));
    press(&mut app, MouseButton::Left, diff_cell);
    draw(&mut app, 120, 40);
    assert_eq!(cursor(&app), (DiffSide::Right, 2, 4));
    type_keys(&mut app, "/alpha");
    assert_eq!(cursor(&app), (DiffSide::Right, 0, 3));
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 2, 4),
        "Esc restores the new search origin"
    );
    assert!(app.status.is_empty());
    assert!(app.editor.diff.as_ref().unwrap().find.active.is_none());
}
