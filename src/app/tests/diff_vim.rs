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

/// Park the diff's Normal cursor on `row` in the right column and draw a
/// laid-out frame so hunk actions know the viewport.
fn park_diff_row(app: &mut App, row: usize) {
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, row, 0));
    draw(app, 120, 40);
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
    let scr = draw_screen(&mut app, 100, 30);
    assert!(app.editor.diff.as_ref().unwrap().unified);
    assert_eq!(
        app.editor.diff_hunk_hints,
        (false, false),
        "a unified deletion view has no two-file overwrite directions"
    );
    assert!(
        scr.lines().any(|l| l.trim_end().ends_with(": 1/1")),
        "unified deletion footer keeps its hunk counter:\n{scr}"
    );
    assert!(!scr.contains("Ctrl + Alt"));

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
fn diff_vim_sr_keep_hunk_keys_and_pending_input_wins() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();

    // Bare `s`/`S` keep the stage-hunk shortcut, so a static diff answers
    // with the hunk-action error instead of the Vim read-only error.
    type_char(&mut app, 's');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(
        app.status.contains("working-tree diff"),
        "bare s must stage the hunk, got {:?}",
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

    // Bare `u`/`U` are the diff undo-hunk-edit chord now (unstage moved to
    // the palette command): a static diff with no recorded edit reports
    // Nothing to undo rather than staging/unstaging anything.
    type_char(&mut app, 'u');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.status, "Nothing to undo");
    app.status.clear();
    type_char(&mut app, 'U');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.status, "Nothing to undo");
    app.status.clear();
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(app.status, "Nothing to redo");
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

    // `f` then `u`: the pending find consumes `u` as its target character,
    // not the diff undo chord.
    type_char(&mut app, 'f');
    assert!(app.vim.has_pending());
    type_char(&mut app, 'u');
    assert_eq!(
        app.vim_last_find,
        Some((FindKind::CharForward, 'u')),
        "u after f is the find target, not the undo chord"
    );
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.vim.has_pending());
    assert_ne!(app.status, "Nothing to undo");

    // `:` command mode owns s/u as part of the Ex command line.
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
fn diff_vim_visual_selection_feeds_hunk_stage_revert_and_undo_keys() {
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

    // `u` is the diff undo chord now, not unstage: with no recorded hunk
    // edit it reports Nothing to undo and leaves the staged hunk alone.
    // Unstage stays on the palette command (`unstage_hunk_at_caret`).
    app.editor.select(app.editor.active_index());
    if app.editor.diff.is_some() {
        // `s` refreshes the diff view; park the cursor back on the change.
        type_char(&mut app, 'G');
        type_char(&mut app, 'k');
        let staged_before = git_stdout(root, &["diff", "--cached"]);
        type_char(&mut app, 'u');
        assert!(
            app.status.contains("Nothing to undo"),
            "u must be the undo chord: {:?}",
            app.status
        );
        let staged_after = git_stdout(root, &["diff", "--cached"]);
        assert_eq!(staged_after, staged_before, "u must not unstage the hunk");
        app.status.clear();

        app.unstage_hunk_at_caret();
        let staged_after = git_stdout(root, &["diff", "--cached"]);
        assert!(
            !staged_after.contains("+TWO"),
            "unstage_hunk_at_caret must take the hunk back out of the index: {staged_after}\n{}",
            app.status
        );
    }

    // `R` reverts the hunk under the cursor immediately, with no confirm
    // dialog, leaving disk on the left side and Vim in clean Normal mode.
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
    assert!(
        app.status.contains("Reverted hunk"),
        "R must revert without a confirm: {}",
        app.status
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\ntwo\nthree\n");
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

/// `n` reuses `diff.find.active` only when the needle and options match the
/// Vim search. After an unrelated Cmd+F find state, `n` still starts from
/// the caret instead of the stale active row.
#[test]
fn diff_vim_repeat_search_ignores_unrelated_find_state() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let row0_end = |app: &App| {
        let diff = app.editor.diff.as_ref().unwrap();
        (
            DiffSide::Right,
            0,
            diff.side_line_len(0, DiffSide::Right) - 1,
        )
    };

    // `/$` lands on row 0's end: the clamped cursor is col len-1 while the
    // zero-width active hit is col len.
    type_keys(&mut app, "/$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), row0_end(&app));

    // A different needle (as left by Cmd+F): `n` searches `$` from the caret;
    // an active-based start would skip to row 1's end.
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.find.needle = Some(String::from("beta"));
    }
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        row0_end(&app),
        "a different find needle must not donate its active position"
    );

    // Restore the `$` find state, then change only the find options: the
    // same guard applies.
    type_keys(&mut app, "gg/$");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(cursor(&app), row0_end(&app));
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.find.opts.case_sensitive = !diff.find.opts.case_sensitive;
    }
    type_char(&mut app, 'n');
    assert_eq!(
        cursor(&app),
        row0_end(&app),
        "different find options must not donate the active position"
    );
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
    // Ctrl+U is the diff's redo-hunk-edit chord now, not Vim's half-page
    // scroll: with nothing to redo it leaves the cursor where it landed.
    app.handle_key(ctrl('u')).unwrap();
    assert_eq!(
        cursor(&app).1,
        half_row,
        "Ctrl+U is diff redo, not half-page up"
    );
    assert_eq!(app.status, "Nothing to redo");
    app.status.clear();
    let scroll_before = app.editor.diff.as_ref().unwrap().scroll;
    app.handle_key(ctrl('e')).unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().scroll,
        scroll_before + 1,
        "Ctrl+e scrolls one line down"
    );
    app.handle_key(ctrl('y')).unwrap();
    assert_eq!(
        app.editor.diff.as_ref().unwrap().scroll,
        scroll_before,
        "Ctrl+y scrolls one line back"
    );
    type_keys(&mut app, "gg");
    draw(&mut app, 120, 20);
    assert_eq!(cursor(&app).1, 0, "gg returns to the top after scrolling");
    assert_eq!(app.editor.diff.as_ref().unwrap().scroll, 0);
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

/// The diff header's `↑` / `↓` arrows name the `Alt+Up` / `Alt+Down`
/// shortcuts on hover, a writable left side's seam `←` button names
/// `Right over left (Alt+Left)`, and a Source Control diff's seam `→`
/// revert-block button names `Revert hunk (Alt+Right)` on hover.
#[test]
fn diff_header_and_seam_button_tooltips_name_their_actions() {
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    draw(&mut app, 120, 40);
    let prev = app.editor.diff_prev_arrow;
    let next = app.editor.diff_next_arrow;
    assert!(prev.width > 0 && next.width > 0);
    assert_eq!(
        app.ui_tooltip_at(prev.x, prev.y),
        Some("Previous change (Alt+Up)")
    );
    assert_eq!(
        app.ui_tooltip_at(next.x, next.y),
        Some("Next change (Alt+Down)")
    );
    assert_eq!(app.ui_tooltip_at(prev.x.saturating_sub(1), prev.y), None);

    // A two-file diff's writable left side gets `←` buttons on its hunks,
    // naming the right-over-left action and chord on hover.
    let left_buttons = app.editor.diff_overwrite_left_buttons.clone();
    assert_eq!(left_buttons.len(), 2, "one ← per visible hunk");
    for &(rect, _) in &left_buttons {
        assert_eq!(
            app.ui_tooltip_at(rect.x, rect.y),
            Some("Right over left (Alt+Left)")
        );
    }

    // As a Source Control working-tree diff the seam instead paints the `→`
    // revert buttons; hovering names `Revert hunk (Alt+Right)`.
    app.editor.diff.as_mut().unwrap().left_is_git_head = true;
    draw(&mut app, 120, 40);
    let (rect, row) = app
        .editor
        .diff_revert_buttons
        .first()
        .copied()
        .expect("a working-tree diff paints a revert button");
    assert_eq!(row, 3);
    assert_eq!(
        app.ui_tooltip_at(rect.x, rect.y),
        Some("Revert hunk (Alt+Right)")
    );
    assert!(app.editor.diff_overwrite_left_buttons.is_empty());
}

/// A two-file diff's seam `←` button overwrites the clicked hunk's left
/// side with the right side, using the button's own hunk rather than the
/// caret: clicking the Added hunk's button adds the extra line on the left
/// first, and the remaining button rewrites the Replaced hunk, leaving both
/// files equal.
#[test]
fn seam_left_arrow_overwrites_left_hunk_from_right() {
    use crossterm::event::{MouseButton, MouseEventKind};

    let (mut app, _tmp, left, right) = diff_vim_app();
    draw(&mut app, 120, 40);
    let mut buttons = app.editor.diff_overwrite_left_buttons.clone();
    assert_eq!(buttons.len(), 2, "one ← per visible hunk");
    buttons.sort_by_key(|&(rect, _)| rect.y);
    for &(rect, _) in &buttons {
        assert_eq!(
            app.ui_tooltip_at(rect.x, rect.y),
            Some("Right over left (Alt+Left)")
        );
    }
    let right_before = std::fs::read_to_string(&right).unwrap();

    // The lower button is the Added hunk (row 5); with no caret the action
    // row would select the Replaced hunk (row 3), so the click must use the
    // button's own hunk.
    let (rect, row) = buttons[1];
    assert_eq!(row, 5);
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        rect.x,
        rect.y,
    ));
    assert!(
        app.status
            .contains("Overwrote left.txt with the right hunk"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n",
        "the clicked Added hunk is copied onto the left file"
    );
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        right_before,
        "the right side stays untouched"
    );

    // The diff refreshed to its remaining Replaced hunk, whose button
    // overwrites the left side with the right side and makes both files
    // equal.
    draw(&mut app, 120, 40);
    let rest = app.editor.diff_overwrite_left_buttons.clone();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].1, 3);
    assert_eq!(
        app.ui_tooltip_at(rest[0].0.x, rest[0].0.y),
        Some("Right over left (Alt+Left)")
    );
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        rest[0].0.x,
        rest[0].0.y,
    ));
    assert!(
        app.status
            .contains("Overwrote left.txt with the right hunk"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        std::fs::read_to_string(&right).unwrap(),
        "right over left leaves both files equal"
    );
    assert!(app.editor.diff.as_ref().unwrap().hunk_starts().is_empty());
}

/// Dragging the centre seam of a side-by-side diff resizes the left and
/// right columns live, clamps at both edges so both still hold a text cell,
/// ends on release, and works on a Source Control HEAD diff as well as a
/// two-file diff. A drag never writes either file or moves a hunk.
#[test]
fn diff_seam_drag_resizes_columns_and_clamps() {
    use crossterm::event::{MouseButton, MouseEventKind};

    let (mut app, _tmp, left, right) = diff_vim_app();
    let left_before = std::fs::read_to_string(&left).unwrap();
    let right_before = std::fs::read_to_string(&right).unwrap();
    draw(&mut app, 120, 40);
    let inner = app.editor.last_inner;
    let diff = app.editor.diff.as_ref().unwrap();
    let geo0 = crate::widgets::editor::diff_geometry(diff, inner);
    assert_eq!(diff.split_left, None, "a fresh diff splits in half");
    let seam_x = geo0.seam_x;
    let seam_row = geo0.body_top; // Equal row 0, no hunk seam button
    assert_eq!(app.ui_tooltip_at(seam_x, seam_row), Some("Drag to resize"));
    let (btn, _) = app.editor.diff_overwrite_left_buttons[0];
    assert_eq!(
        app.ui_tooltip_at(btn.x, btn.y),
        Some("Right over left (Alt+Left)"),
        "a hunk button keeps precedence over the seam tooltip"
    );
    assert_eq!(
        app.ui_tooltip_at(seam_x, inner.y),
        Some("Swap left and right"),
        "标题栏中间与 seam 对齐的格子现在是 ↔ 交换按钮"
    );
    assert_eq!(
        app.ui_tooltip_at(seam_x, inner.y + inner.height - 1),
        None,
        "footer"
    );
    assert_eq!(
        app.ui_tooltip_at(seam_x - 1, seam_row),
        Some("Drag to resize"),
        "the padding cell beside the seam shares the grab zone"
    );
    assert_eq!(app.ui_tooltip_at(seam_x - 1, inner.y), None, "header");
    assert_eq!(app.ui_tooltip_at(seam_x + 1, seam_row), None);

    // Press on the grab zone's left padding cell starts a resize gesture.
    let press_col = seam_x - 1;
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        press_col,
        seam_row,
    ));
    assert_eq!(
        app.gesture,
        Some(Gesture::Splitter(SplitterDrag::DiffSeam {
            press_col,
            moved: false,
        })),
        "a press on the diff seam grab zone starts the splitter gesture"
    );
    // A terminal's echo Drag at the press cell is a no-op: it must not pin
    // the default half split or shift the seam.
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        press_col,
        seam_row,
    ));
    assert_eq!(
        app.editor.diff.as_ref().unwrap().split_left,
        None,
        "same-cell drag echo leaves the default split"
    );
    assert_eq!(
        app.gesture,
        Some(Gesture::Splitter(SplitterDrag::DiffSeam {
            press_col,
            moved: false,
        })),
        "the echo Drag does not count as movement"
    );
    // Dragging left moves the seam to the pointer column: left column = 30.
    let target_col = inner.x + 30;
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        target_col,
        seam_row,
    ));
    assert_eq!(
        app.gesture,
        Some(Gesture::Splitter(SplitterDrag::DiffSeam {
            press_col,
            moved: true,
        })),
        "leaving the press cell marks the drag as moved"
    );
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.last_inner, inner);
    let diff = app.editor.diff.as_ref().unwrap();
    assert_eq!(diff.split_left, Some(30));
    let geo1 = crate::widgets::editor::diff_geometry(diff, inner);
    assert_eq!(geo1.half, 30);
    assert_eq!(geo1.seam_x, target_col);
    assert!(geo1.left_text_w >= 1 && geo1.right_text_w >= 1);
    assert!(app.editor.diff_seam_at(target_col, seam_row));
    assert!(app.editor.diff_seam_at(target_col - 1, seam_row));
    assert!(!app.editor.diff_seam_at(seam_x, seam_row));
    assert_eq!(
        app.ui_tooltip_at(target_col, seam_row),
        Some("Drag to resize")
    );
    assert_eq!(
        app.editor.diff_overwrite_left_buttons[0].0.x, target_col,
        "the seam's hunk buttons follow the dragged seam"
    );
    assert_eq!(std::fs::read_to_string(&left).unwrap(), left_before);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), right_before);

    // Dragging beyond the left edge clamps at the minimum and keeps a
    // text cell on both sides.
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        inner.x.saturating_sub(5),
        seam_row,
    ));
    draw(&mut app, 120, 40);
    let diff = app.editor.diff.as_ref().unwrap();
    let min_left = diff.split_half(inner.width);
    assert!(min_left >= 8 && min_left < 30);
    let geo_min = crate::widgets::editor::diff_geometry(diff, inner);
    assert_eq!(geo_min.seam_x, inner.x + min_left);
    assert!(geo_min.left_text_w >= 1 && geo_min.right_text_w >= 1);

    // Dragging past the right edge clamps inside both columns.
    let far_right = inner.x + inner.width + 10;
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        far_right,
        seam_row,
    ));
    draw(&mut app, 120, 40);
    let diff = app.editor.diff.as_ref().unwrap();
    let max_left = diff.split_half(inner.width);
    assert!(max_left > min_left && max_left < inner.width - 8);
    let geo_max = crate::widgets::editor::diff_geometry(diff, inner);
    assert_eq!(geo_max.seam_x, inner.x + max_left);
    assert!(geo_max.left_text_w >= 1 && geo_max.right_text_w >= 1);

    // Once the drag has moved, returning over the original press cell must
    // still apply (the echo guard suppresses only an unmoved press cell).
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        press_col,
        seam_row,
    ));
    draw(&mut app, 120, 40);
    let expected_back = press_col - inner.x;
    assert_eq!(
        app.editor.diff.as_ref().unwrap().split_left,
        Some(expected_back),
        "dragging back over the press cell resizes after movement"
    );

    // Release ends the gesture; a later drag with no press does not resize.
    app.handle_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        press_col,
        seam_row,
    ));
    assert!(app.gesture.is_none());
    app.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        inner.x + 25,
        seam_row,
    ));
    assert_eq!(
        app.editor.diff.as_ref().unwrap().split_left,
        Some(expected_back),
        "no splitter gesture remains after release"
    );
    assert_eq!(std::fs::read_to_string(&left).unwrap(), left_before);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), right_before);

    // The same drag works on a Source Control HEAD-vs-working diff: resizing
    // is not limited to a writable-left two-file view.
    let (mut scm, _tmp2, _left2, _right2) = diff_vim_app();
    {
        let d = scm.editor.diff.as_mut().unwrap();
        d.left_is_git_head = true;
        d.left_is_real_file = false;
    }
    draw(&mut scm, 120, 40);
    let scm_inner = scm.editor.last_inner;
    let scm_geo =
        crate::widgets::editor::diff_geometry(scm.editor.diff.as_ref().unwrap(), scm_inner);
    let scm_row = scm_geo.body_top;
    assert_eq!(
        scm.ui_tooltip_at(scm_geo.seam_x, scm_row),
        Some("Drag to resize")
    );
    scm.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        scm_geo.seam_x,
        scm_row,
    ));
    assert_eq!(
        scm.gesture,
        Some(Gesture::Splitter(SplitterDrag::DiffSeam {
            press_col: scm_geo.seam_x,
            moved: false,
        }))
    );
    let scm_target = scm_inner.x + 28;
    scm.handle_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        scm_target,
        scm_row,
    ));
    draw(&mut scm, 120, 40);
    let scm_geo2 =
        crate::widgets::editor::diff_geometry(scm.editor.diff.as_ref().unwrap(), scm_inner);
    assert_eq!(scm_geo2.half, 28);
    assert_eq!(scm_geo2.seam_x, scm_target);

    // Defensive splitter-drag arms: a unified diff, a non-diff tab and a
    // pane narrower than 16 cells are all ignored without changing state.
    let (mut unified, _tmp3, _left3, _right3) = diff_vim_app();
    unified.editor.diff.as_mut().unwrap().unified = true;
    unified.handle_splitter_drag(
        &SplitterDrag::DiffSeam {
            press_col: 0,
            moved: true,
        },
        unified.editor.last_inner.x + 20,
        unified.editor.last_inner.y + 2,
    );
    assert_eq!(unified.editor.diff.as_ref().unwrap().split_left, None);

    let (mut non_diff, _tmp4, _left4, _right4) = diff_vim_app();
    non_diff.editor.diff = None;
    non_diff.handle_splitter_drag(
        &SplitterDrag::DiffSeam {
            press_col: 0,
            moved: true,
        },
        10,
        5,
    );
    assert!(non_diff.editor.diff.is_none());

    let (mut narrow_app, _tmp5, _left5, _right5) = diff_vim_app();
    narrow_app.editor.last_inner = Rect::new(0, 0, 15, 8);
    narrow_app.handle_splitter_drag(
        &SplitterDrag::DiffSeam {
            press_col: 0,
            moved: true,
        },
        5,
        2,
    );
    assert_eq!(
        narrow_app.editor.diff.as_ref().unwrap().split_left,
        None,
        "a panel below 16 cells cannot resize"
    );
}

/// Alt+Down / Alt+Up 是 diff 视图独立的 hunk 跳转键：无论 Vim 开关或处于
/// Command / Search / pending / Visual 状态都能跳转，并丢弃这些临时状态；
/// 到文件首尾时保持不动（普通两文件 diff 没有 CHANGES 相邻文件可切换）。
/// 旧的 F7 / Shift+F7 / Ctrl+Alt+方向键 / 仅 Ctrl+方向键不再跳转 hunk。
#[test]
fn diff_alt_arrows_jump_in_every_state_and_retired_chords_do_not() {
    let down = || key(KeyCode::Down, KeyModifiers::ALT);
    let up = || key(KeyCode::Up, KeyModifiers::ALT);

    // Vim 开：hunk 间跳转不回绕，并记录导航锚点。
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.handle_key(down()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0));
    assert_eq!(app.editor.diff.as_ref().unwrap().nav_anchor, Some(3));
    app.handle_key(down()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 5, 0));
    app.handle_key(up()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0));
    app.handle_key(up()).unwrap();
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 3, 0),
        "Up at the first hunk stays put"
    );
    app.handle_key(down()).unwrap();
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 5, 0),
        "Down after staying at the first hunk goes forward"
    );
    app.handle_key(down()).unwrap();
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 5, 0),
        "Down at the last hunk stays put"
    );

    // Vim 关：相同按键仍能跳转，到首尾同样不动。
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.vim.enabled = false;
    app.handle_key(down()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0));
    app.handle_key(down()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 5, 0));
    app.handle_key(up()).unwrap();
    assert_eq!(cursor(&app), (DiffSide::Right, 3, 0));
    app.handle_key(up()).unwrap();
    assert_eq!(
        cursor(&app),
        (DiffSide::Right, 3, 0),
        "Vim off: Up at the first hunk stays put"
    );

    // Command, Search, pending find/operator and Visual mode: the chord is
    // independent of Vim, so it jumps and drops the transient state.
    for (label, setup, start_row, key, want_row) in [
        ("Command", ':', 3, down(), 5),
        ("Search", '/', 3, down(), 5),
        ("pending find", 'f', 5, up(), 3),
        ("Visual", 'V', 3, down(), 5),
    ] {
        let (mut app, _tmp, _left, _right) = diff_vim_app();
        app.editor
            .diff
            .as_mut()
            .unwrap()
            .set_normal_cursor(DiffCursor::new(DiffSide::Right, start_row, 0));
        type_char(&mut app, setup);
        app.handle_key(key).unwrap();
        assert_eq!(
            app.vim.mode(),
            VimMode::Normal,
            "{label}: Alt+arrow leaves Vim in Normal"
        );
        assert!(
            !app.vim.has_pending(),
            "{label}: Alt+arrow drops any pending prefix"
        );
        assert_eq!(cursor(&app).1, want_row, "{label}: Alt+arrow jumps");
        assert!(
            app.editor.diff.as_ref().unwrap().selection.is_none(),
            "{label}: Alt+arrow leaves no stale selection"
        );
    }

    // pending count 也会被丢弃：Alt+Down 只跳一个 hunk 而非两个
    // （从 hunk 0 的 row 3 起，count 2 会走 3 -> 5）。
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    type_char(&mut app, '2');
    assert!(app.vim.has_pending());
    app.handle_key(down()).unwrap();
    assert_eq!(cursor(&app).1, 5);
    assert!(!app.vim.has_pending());

    // The retired chords plus extra modifiers never jump.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    for k in [
        key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT),
        key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT),
        key(KeyCode::Down, KeyModifiers::CONTROL),
        key(KeyCode::Up, KeyModifiers::CONTROL),
        key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::SHIFT),
        key(KeyCode::F(7), KeyModifiers::NONE),
        key(KeyCode::F(7), KeyModifiers::SHIFT),
        key(KeyCode::F(14), KeyModifiers::NONE),
        key(KeyCode::Up, KeyModifiers::ALT | KeyModifiers::SHIFT),
        key(KeyCode::Down, KeyModifiers::ALT | KeyModifiers::SHIFT),
        key(KeyCode::Down, KeyModifiers::ALT | KeyModifiers::CONTROL),
        key(KeyCode::Up, KeyModifiers::ALT | KeyModifiers::SUPER),
    ] {
        app.handle_key(k).unwrap();
        assert!(
            app.editor.diff.as_ref().unwrap().nav_anchor.is_none(),
            "{k:?} must not jump a diff hunk"
        );
    }

    // Vim off: the retired chords do not jump either.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.vim.enabled = false;
    for k in [
        key(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT),
        key(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT),
        key(KeyCode::Down, KeyModifiers::CONTROL),
        key(KeyCode::Up, KeyModifiers::CONTROL),
        key(KeyCode::F(7), KeyModifiers::NONE),
        key(KeyCode::F(7), KeyModifiers::SHIFT),
    ] {
        app.handle_key(k).unwrap();
        assert!(
            app.editor.diff.as_ref().unwrap().nav_anchor.is_none(),
            "{k:?} must not jump a diff hunk with Vim off"
        );
    }
}

/// Alt+Right (left covers right) and Alt+Left (right covers left) are the
/// diff view's overwrite chords and work with Vim on or off, including the
/// command/search/pending/Visual states (which they clear). The retired
/// Ctrl+Alt chords and extra modifiers do nothing. On a two-file diff each
/// rewrites the target file's hunk; an SCM working-tree diff reverts on
/// Right and refuses Left.
#[test]
fn diff_alt_left_right_overwrite_hunks_in_every_vim_state() {
    let alt = |code| key(code, KeyModifiers::ALT);

    // Left covers right in a two-file diff with Vim on: the Replaced hunk
    // rewrites the right file, then the remaining Added hunk makes the
    // files equal.
    let (mut app, _tmp, left, right) = diff_vim_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    draw(&mut app, 120, 40);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert!(
        app.status
            .contains("Overwrote right.txt with the left hunk"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n"
    );
    let remaining = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .hunk_starts()
        .first()
        .copied()
        .expect("the Added hunk remains");
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, remaining, 0));
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        std::fs::read_to_string(&left).unwrap(),
        "left covers right makes the two files equal"
    );
    assert!(app.editor.diff.as_ref().unwrap().hunk_starts().is_empty());

    // Right covers left in a two-file diff with Vim on.
    let (mut app, _tmp, left, right) = diff_vim_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    draw(&mut app, 120, 40);
    app.handle_key(alt(KeyCode::Left)).unwrap();
    assert!(
        app.status
            .contains("Overwrote left.txt with the right hunk"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\n"
    );
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\nlet extra = 4;\n"
    );
    let remaining = app
        .editor
        .diff
        .as_ref()
        .unwrap()
        .hunk_starts()
        .first()
        .copied()
        .expect("the Added hunk remains");
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, remaining, 0));
    app.handle_key(alt(KeyCode::Left)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        std::fs::read_to_string(&right).unwrap(),
        "right covers left copies the Added hunk too"
    );
    assert!(app.editor.diff.as_ref().unwrap().hunk_starts().is_empty());
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert!(
        app.status.contains("No change hunk at the cursor"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&left).unwrap(),
        std::fs::read_to_string(&right).unwrap()
    );

    // Vim off: the same Alt chords overwrite in both directions.
    for code in [KeyCode::Right, KeyCode::Left] {
        let (mut app, _tmp, left, right) = diff_vim_app();
        app.vim.enabled = false;
        app.editor
            .diff
            .as_mut()
            .unwrap()
            .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
        draw(&mut app, 120, 40);
        let target = if code == KeyCode::Right { &right } else { &left };
        let before = std::fs::read_to_string(target).unwrap();
        app.handle_key(alt(code)).unwrap();
        assert!(
            app.status
                .contains(if code == KeyCode::Right {
                    "Overwrote right.txt with the left hunk"
                } else {
                    "Overwrote left.txt with the right hunk"
                }),
            "Vim off {code:?}: {}",
            app.status
        );
        assert_ne!(
            std::fs::read_to_string(target).unwrap(),
            before,
            "Vim off {code:?} overwrites the target"
        );
    }

    // Vim's command line, search line, pending prefix and Visual modes do
    // not hold the chord back; it runs and leaves Vim clean.
    for (label, setup, code, target_is_right) in [
        ("Command", ':', KeyCode::Right, true),
        ("Search", '/', KeyCode::Left, false),
        ("pending find", 'f', KeyCode::Right, true),
        ("Visual", 'V', KeyCode::Left, false),
    ] {
        let (mut app, _tmp, left, right) = diff_vim_app();
        app.editor
            .diff
            .as_mut()
            .unwrap()
            .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
        draw(&mut app, 120, 40);
        let target = if target_is_right { &right } else { &left };
        let before = std::fs::read_to_string(target).unwrap();
        type_char(&mut app, setup);
        app.handle_key(alt(code)).unwrap();
        assert_eq!(app.vim.mode(), VimMode::Normal, "{label}: back to Normal");
        assert!(!app.vim.has_pending(), "{label}: pending dropped");
        assert_eq!(app.editor.diff.as_ref().unwrap().selection, None);
        assert_ne!(
            std::fs::read_to_string(target).unwrap(),
            before,
            "{label}: Alt+{code:?} overwrites the target"
        );
    }

    // The retired Ctrl+Alt chords and extra modifiers leave both files alone.
    let (mut app, _tmp, left, right) = diff_vim_app();
    let (l0, r0) = (
        std::fs::read_to_string(&left).unwrap(),
        std::fs::read_to_string(&right).unwrap(),
    );
    for (code, mods) in [
        (KeyCode::Right, KeyModifiers::CONTROL | KeyModifiers::ALT),
        (KeyCode::Left, KeyModifiers::CONTROL | KeyModifiers::ALT),
        (KeyCode::Right, KeyModifiers::ALT | KeyModifiers::SHIFT),
        (KeyCode::Left, KeyModifiers::ALT | KeyModifiers::SHIFT),
        (
            KeyCode::Right,
            KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT,
        ),
        (KeyCode::Left, KeyModifiers::ALT | KeyModifiers::SUPER),
    ] {
        app.handle_key(key(code, mods)).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l0);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r0);
    assert!(!app.status.contains("Overwrote"), "{}", app.status);

    // SCM working-tree diff: Right reverts the hunk (left covers right),
    // Left refuses because the left side is a HEAD snapshot, not a file;
    // both work with Vim on and off.
    for vim_on in [true, false] {
        let tmp = make_committed_repo();
        let root = tmp.path();
        let f = root.join("v.txt");
        std::fs::write(&f, "one\ntwo\nthree\n").unwrap();
        git_ok(root, &["add", "v.txt"]);
        git_ok(root, &["commit", "-q", "-m", "v"]);
        std::fs::write(&f, "one\nTWO\nthree\n").unwrap();
        let mut app = App::new(root.to_path_buf()).unwrap();
        app.focus = Pane::Editor;
        app.vim.enabled = vim_on;
        app.applied_settings.vim.use_system_clipboard = false;
        app.editor
            .open_head_diff_with_text(
                std::path::PathBuf::from("v.txt (HEAD)"),
                "one\ntwo\nthree\n",
                &f,
                true,
            )
            .unwrap();
        app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
            root: root.to_path_buf(),
            rel: String::from("v.txt"),
        });
        draw(&mut app, 120, 40);
        app.handle_key(alt(KeyCode::Left)).unwrap();
        assert!(
            app.status
                .contains("Right-to-left overwrite needs a two-file diff"),
            "vim_on={vim_on}: {}",
            app.status
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\nTWO\nthree\n");
        app.handle_key(alt(KeyCode::Right)).unwrap();
        assert!(
            app.status.contains("Reverted hunk"),
            "vim_on={vim_on}: {}",
            app.status
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\ntwo\nthree\n");
    }

    // A plain editor tab has no diff view: the chords must not rewrite any
    // file, and the direct entry points are a harmless no-op.
    let tmp = tempfile::tempdir().unwrap();
    let txt = tmp.path().join("plain.txt");
    std::fs::write(&txt, "alpha\nbeta\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&txt).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 40);
    let before = std::fs::read_to_string(&txt).unwrap();
    app.handle_key(alt(KeyCode::Right)).unwrap();
    app.handle_key(alt(KeyCode::Left)).unwrap();
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), before);
    assert!(!app.status.contains("Overwrote"), "{}", app.status);
    assert!(app.editor.diff.is_none());
    app.overwrite_hunk_left_to_right();
    app.overwrite_hunk_right_to_left();
    assert_eq!(std::fs::read_to_string(&txt).unwrap(), before);
    assert!(!app.status.contains("Overwrote"), "{}", app.status);
}

/// Undo/redo of diff hunk edits: `u` / `U` restore the bytes before the
/// recorded overwrite/revert, `Ctrl+U` reapplies it, a new edit drops the
/// redo stack, and an externally changed file blocks undo/redo without
/// clobbering it.
#[test]
fn diff_hunk_edit_undo_redo_round_trip_redo_clear_and_disk_guards() {
    let alt = |code| key(code, KeyModifiers::ALT);
    let (mut app, _tmp, left, right) = diff_vim_app();
    let l_before = std::fs::read_to_string(&left).unwrap();
    let r_before = std::fs::read_to_string(&right).unwrap();
    let r_after = "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n";
    let l_after = "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\n";
    assert_eq!(
        r_before,
        "fn alpha()\n\nlet beta = 1;\nlet GAMMA = 22;\nlet delta = 3;\nlet extra = 4;\n"
    );
    assert_eq!(
        l_before,
        "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\n"
    );
    let ctrl_u = |app: &mut App| {
        app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
            .unwrap();
    };

    // Empty history answers both chords without touching the files.
    assert_eq!(app.diff_history_status(), (false, false));
    type_char(&mut app, 'u');
    assert_eq!(app.status, "Nothing to undo");
    ctrl_u(&mut app);
    assert_eq!(app.status, "Nothing to redo");
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);

    // Alt+Right writes right.txt and records one edit; u restores it,
    // Ctrl+U redoes it, and U (Shift) is the same undo chord.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));
    ctrl_u(&mut app);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(
        app.status,
        "Redid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(app.diff_history_status(), (false, true));
    ctrl_u(&mut app);
    // Shift+U (`u`/`U` with SHIFT, as kitty CSI-u and xterm send it) is the
    // same undo chord.
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));
    ctrl_u(&mut app);
    app.handle_key(key(KeyCode::Char('U'), KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));

    // A fresh edit (Alt+Left rewrites left.txt) clears the redo stack.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Left)).unwrap();
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l_after);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(app.diff_history_status(), (true, false));
    ctrl_u(&mut app);
    assert_eq!(app.status, "Nothing to redo");
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l_after);

    // A file changed on disk since the edit blocks undo, keeps the stack and
    // leaves the external bytes alone; restoring the recorded bytes lets it
    // run again.
    std::fs::write(&left, "external edit\n").unwrap();
    type_char(&mut app, 'u');
    assert_eq!(
        app.status,
        "Undo blocked: left.txt changed on disk since that hunk edit"
    );
    assert_eq!(std::fs::read_to_string(&left).unwrap(), "external edit\n");
    assert_eq!(app.diff_history_status(), (true, false));
    type_char(&mut app, 'u');
    assert_eq!(
        app.status,
        "Undo blocked: left.txt changed on disk since that hunk edit"
    );
    std::fs::write(&left, l_after).unwrap();
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in left.txt from the right side"
    );
    assert_eq!(app.diff_history_status(), (false, true));

    // Redo has the same guard: an external change is refused and kept, then
    // restored bytes let Ctrl+U reapply the edit.
    std::fs::write(&left, "external again\n").unwrap();
    ctrl_u(&mut app);
    assert_eq!(
        app.status,
        "Redo blocked: left.txt changed on disk since that hunk edit"
    );
    assert_eq!(std::fs::read_to_string(&left).unwrap(), "external again\n");
    assert_eq!(app.diff_history_status(), (false, true));
    std::fs::write(&left, &l_before).unwrap();
    ctrl_u(&mut app);
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l_after);
    assert_eq!(
        app.status,
        "Redid: overwrite hunk in left.txt from the right side"
    );
    assert_eq!(app.diff_history_status(), (true, false));

    // A missing target file makes undo fail without consuming the stack;
    // restoring the file lets the same undo run.
    std::fs::remove_file(&left).unwrap();
    type_char(&mut app, 'u');
    assert!(app.status.starts_with("Undo failed:"), "{}", app.status);
    assert_eq!(app.diff_history_status(), (true, false));
    std::fs::write(&left, l_after).unwrap();
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in left.txt from the right side"
    );
}

/// Diff hunk-edit undo/redo yields to other input owners (another pane, the
/// inline find bar, a completion popup, a modal confirmation, and a `Ctrl+w`
/// window prefix) and is a no-op without a diff or for identical bytes. The
/// undo stack keeps at most 32 edits, dropping the oldest.
#[test]
fn diff_hunk_edit_undo_redo_yields_and_history_caps_at_32() {
    let alt = |code| key(code, KeyModifiers::ALT);
    let esc = key(KeyCode::Esc, KeyModifiers::NONE);
    let ctrl_u = |app: &mut App| {
        app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
            .unwrap();
    };
    let close_find = |app: &mut App| {
        for _ in 0..3 {
            if app.editor_find.is_none() {
                break;
            }
            app.handle_key(esc).unwrap();
        }
        assert!(app.editor_find.is_none(), "Esc closes the inline find bar");
    };

    // No diff view open (plain text tab): push_diff_edit records nothing.
    let tmp = tempfile::tempdir().unwrap();
    let plain_file = tmp.path().join("plain.txt");
    std::fs::write(&plain_file, "alpha\n").unwrap();
    let mut plain = App::new(tmp.path().to_path_buf()).unwrap();
    plain.editor.open_pinned(&plain_file).unwrap();
    plain.focus = Pane::Editor;
    plain.push_diff_edit(
        plain_file.clone(),
        b"alpha\n".to_vec(),
        b"beta\n".to_vec(),
        String::from("no diff"),
    );
    assert_eq!(plain.diff_history_status(), (false, false));

    // Identical before/after bytes are not recorded in an open diff.
    let (mut app, tmp, left, right) = diff_vim_app();
    let r_before = std::fs::read_to_string(&right).unwrap();
    let r_after = "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n";
    app.push_diff_edit(
        left.clone(),
        b"same\n".to_vec(),
        b"same\n".to_vec(),
        String::from("noop"),
    );
    assert_eq!(app.diff_history_status(), (false, false));

    // A key outside the editor pane never reaches the diff undo chord.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    app.focus = Pane::Tree;
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));
    app.focus = Pane::Editor;

    // The inline find bar owns u / Ctrl+U as find input, not diff undo/redo.
    app.open_editor_find();
    type_char(&mut app, 'u');
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "u in the find bar must not undo"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    ctrl_u(&mut app);
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "Ctrl+U in the find bar must not redo"
    );
    close_find(&mut app);
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );

    // Redo yields to the find bar too.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(app.diff_history_status(), (false, true));
    app.open_editor_find();
    ctrl_u(&mut app);
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_before,
        "Ctrl+U in the find bar must not redo"
    );
    assert_eq!(app.diff_history_status(), (false, true));
    close_find(&mut app);
    ctrl_u(&mut app);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(
        app.status,
        "Redid: overwrite hunk in right.txt from the left side"
    );

    // An open completion popup gets the key first; with Vim off too.
    app.vim.enabled = false;
    app.completion.popup = Some(crate::widgets::completion_popup::CompletionPopup::new(
        vec![crate::lsp::CompletionItem {
            label: String::from("undo"),
            ..Default::default()
        }],
        String::new(),
        (0, 0),
        right.clone(),
        1,
    ));
    type_char(&mut app, 'u');
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "the completion popup must keep u from undoing"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    app.handle_key(esc).unwrap();
    assert!(app.completion.popup.is_none());
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    app.vim.enabled = true;

    // A modal confirmation swallows u; Esc cancels it and the next u works.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    app.pending_discard = Some(PendingDiscard {
        root: tmp.path().to_path_buf(),
        rel_path: String::from("right.txt"),
        untracked: false,
        staged: false,
    });
    type_char(&mut app, 'u');
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "the discard confirmation modal must swallow u"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    assert!(app.pending_discard.is_some());
    app.handle_key(esc).unwrap();
    assert!(app.pending_discard.is_none());
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);

    // `Ctrl+w` arms the window prefix: the next u is consumed by it (not
    // diff undo), and the following bare u still undoes.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::CONTROL))
        .unwrap();
    assert!(
        app.vim_pane_window || app.vim.is_pending_window(),
        "Ctrl+w must arm a pending window prefix"
    );
    type_char(&mut app, 'u');
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "u after Ctrl+w must not undo the diff"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    assert!(!app.vim_pane_window && !app.vim.is_pending_window());
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);

    // 33 recorded edits keep the newest 32: undoing 32 times lands on the
    // state before edit #2 (state 1) and the 33rd u reports an empty stack.
    let (mut capped, _tmp, left, _right) = diff_vim_app();
    let state = |n: usize| format!("state {n}\n").into_bytes();
    for i in 0..33 {
        capped.push_diff_edit(left.clone(), state(i), state(i + 1), format!("edit {i}"));
    }
    std::fs::write(&left, state(33)).unwrap();
    assert_eq!(capped.diff_history_status(), (true, false));
    for i in (1..=32).rev() {
        type_char(&mut capped, 'u');
        assert_eq!(capped.status, format!("Undid: edit {i}"));
        assert_eq!(std::fs::read(&left).unwrap(), state(i));
    }
    assert_eq!(capped.diff_history_status(), (false, true));
    type_char(&mut capped, 'u');
    assert_eq!(capped.status, "Nothing to undo");
    assert_eq!(std::fs::read(&left).unwrap(), state(1));
}

/// Each diff view's undo/redo stack is bound to that view: asking another
/// diff with no edits of its own to undo/redo reports the empty stack without
/// discarding the first view's history, and recording an edit in the other
/// view binds the stack there instead.
#[test]
fn diff_hunk_edit_history_is_per_diff_view() {
    let alt = |code| key(code, KeyModifiers::ALT);
    let ctrl_u = |app: &mut App| {
        app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
            .unwrap();
    };
    let (mut app, _tmp, _left, right) = diff_vim_app();
    let r_before = std::fs::read_to_string(&right).unwrap();
    let r_after = "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n";
    // Record one edit in the first diff view.
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));
    let first_tab = app.editor.active_index();

    // Open a second two-file diff: its own history is empty, and u / Ctrl+U
    // there must not clear or consume the first diff's pending undo entry.
    let tmp2 = tempfile::tempdir().unwrap();
    let a = tmp2.path().join("a.txt");
    let b = tmp2.path().join("b.txt");
    std::fs::write(&a, "alpha\nsame\n").unwrap();
    std::fs::write(&b, "ALPHA\nsame\n").unwrap();
    app.editor.open_diff(&a, &b).unwrap();
    app.focus = Pane::Editor;
    draw(&mut app, 120, 40);
    let second_tab = app.editor.active_index();
    assert_ne!(second_tab, first_tab, "the second diff opens in its own tab");
    assert_eq!(app.diff_history_status(), (false, false));
    type_char(&mut app, 'u');
    assert_eq!(app.status, "Nothing to undo");
    assert_eq!(app.diff_history_status(), (false, false));
    ctrl_u(&mut app);
    assert_eq!(app.status, "Nothing to redo");
    assert_eq!(app.diff_history_status(), (false, false));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "alpha\nsame\n");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "ALPHA\nsame\n");
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        r_after,
        "u / Ctrl+U in the second diff must not touch the first diff's file"
    );

    // Returning to the first diff still finds its history intact.
    app.editor.select(first_tab);
    draw(&mut app, 120, 40);
    assert_eq!(app.diff_history_status(), (true, false));
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));

    // Recording an edit in the second diff binds the stack there; the first
    // diff then has no stack of its own.
    app.editor.select(second_tab);
    draw(&mut app, 120, 40);
    park_diff_row(&mut app, 0);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "alpha\nsame\n");
    assert_eq!(app.diff_history_status(), (true, false));
    app.editor.select(first_tab);
    draw(&mut app, 120, 40);
    assert_eq!(app.diff_history_status(), (false, false));
    type_char(&mut app, 'u');
    assert_eq!(app.status, "Nothing to undo");
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    app.editor.select(second_tab);
    draw(&mut app, 120, 40);
    assert_eq!(app.diff_history_status(), (true, false));
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "ALPHA\nsame\n");
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in b.txt from the left side"
    );
}

/// Undo/redo refuses to write while the target file has a dirty text buffer
/// in any editor group, and refuses a path replaced by a non-regular file
/// (a symlink) without touching the link target; a refused step keeps the
/// history stack intact.
#[test]
fn diff_hunk_edit_undo_redo_blocks_dirty_buffer_and_non_regular_target() {
    let alt = |code| key(code, KeyModifiers::ALT);
    let esc = key(KeyCode::Esc, KeyModifiers::NONE);
    let ctrl_u = |app: &mut App| {
        app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
            .unwrap();
    };
    let (mut app, tmp, _left, right) = diff_vim_app();
    let r_before = std::fs::read_to_string(&right).unwrap();
    let r_after = "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n";
    let diff_tab = app.editor.active_index();

    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));

    // A dirty text tab for right.txt blocks undo; the file and stack stay.
    app.editor.open_pinned(&right).unwrap();
    let text_tab = app.editor.active_index();
    app.focus = Pane::Editor;
    draw(&mut app, 120, 40);
    type_char(&mut app, 'i');
    type_char(&mut app, 'Z');
    app.handle_key(esc).unwrap();
    assert!(
        app.unsaved_text_in_any_group(&right).is_some(),
        "fixture: right.txt has an unsaved text buffer"
    );
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'u');
    assert_eq!(app.status, "Undo blocked: right.txt has unsaved changes");
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));

    // Discarding the dirty buffer lets the same undo run.
    app.editor.select(text_tab);
    app.editor.dirty = false;
    app.editor.lines = r_after.lines().map(str::to_string).collect();
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));

    // The same guard applies to redo (dirty right.txt blocks Ctrl+U).
    app.editor.select(text_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'i');
    type_char(&mut app, 'Z');
    app.handle_key(esc).unwrap();
    assert!(app.unsaved_text_in_any_group(&right).is_some());
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    ctrl_u(&mut app);
    assert_eq!(app.status, "Redo blocked: right.txt has unsaved changes");
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(app.diff_history_status(), (false, true));

    // Discard again and redo succeeds.
    app.editor.select(text_tab);
    app.editor.dirty = false;
    app.editor.lines = r_before.lines().map(str::to_string).collect();
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    ctrl_u(&mut app);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(
        app.status,
        "Redid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (true, false));

    // A symlink swapped in for right.txt is refused as a non-regular target
    // even when the link target has the exact bytes undo expects; the link
    // target is never written through.
    #[cfg(unix)]
    {
        let target = tmp.path().join("right_target.txt");
        std::fs::write(&target, r_after).unwrap();
        std::fs::remove_file(&right).unwrap();
        std::os::unix::fs::symlink(&target, &right).unwrap();
        type_char(&mut app, 'u');
        assert_eq!(
            app.status,
            "Undo blocked: right.txt is no longer a regular file"
        );
        assert!(
            std::fs::symlink_metadata(&right)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), r_after);
        assert_eq!(app.diff_history_status(), (true, false));

        // Restoring a regular file with the recorded bytes lets undo run.
        std::fs::remove_file(&right).unwrap();
        std::fs::write(&right, r_after).unwrap();
        type_char(&mut app, 'u');
        assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
        assert_eq!(
            app.status,
            "Undid: overwrite hunk in right.txt from the left side"
        );
        assert_eq!(app.diff_history_status(), (false, true));
    }
}

/// Source Control HEAD-vs-working diffs record and undo/redo their revert
/// hunks through the lightweight `HeadVsWorking` history key.
#[test]
fn diff_hunk_edit_history_works_for_head_vs_working_diff() {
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
    app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
        root: root.to_path_buf(),
        rel: String::from("v.txt"),
    });
    draw(&mut app, 120, 40);
    let alt_right = key(KeyCode::Right, KeyModifiers::ALT);
    app.handle_key(alt_right).unwrap();
    assert!(app.status.contains("Reverted hunk"), "{}", app.status);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\ntwo\nthree\n");
    assert_eq!(app.diff_history_status(), (true, false));

    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\nTWO\nthree\n");
    assert_eq!(app.status, "Undid: revert hunk in v.txt");
    assert_eq!(app.diff_history_status(), (false, true));

    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\ntwo\nthree\n");
    assert_eq!(app.status, "Redid: revert hunk in v.txt");
    assert_eq!(app.diff_history_status(), (true, false));
}

/// `diff_history_status` (called every frame) ignores views that can never
/// record hunk edits — including `FixedLeft`, which embeds a whole left
/// snapshot — and asking those views to undo/redo neither reports another
/// view's stack nor discards it.
#[test]
fn diff_history_status_ignores_unrecordable_sources_and_keeps_the_stack() {
    let alt = |code| key(code, KeyModifiers::ALT);
    let (mut app, tmp, left, right) = diff_vim_app();
    let r_before = std::fs::read_to_string(&right).unwrap();
    let r_after = "fn alpha()\n\nlet beta = 1;\nlet gamma = 2;\nlet delta = 3;\nlet extra = 4;\n";
    park_diff_row(&mut app, 3);
    app.handle_key(alt(KeyCode::Right)).unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(app.diff_history_status(), (true, false));
    let two_files = app.editor.diff.as_ref().unwrap().source.clone();

    for (label, source) in [
        ("Static", crate::widgets::diff::DiffSource::Static),
        (
            "FixedLeft",
            crate::widgets::diff::DiffSource::FixedLeft {
                left_text: "a very large snapshot line\n".repeat(4096),
            },
        ),
        (
            "GitCommand",
            crate::widgets::diff::DiffSource::GitCommand {
                root: tmp.path().to_path_buf(),
                kind: crate::widgets::diff::GitDiffKind::Staged,
            },
        ),
    ] {
        app.editor.diff.as_mut().unwrap().source = source;
        assert_eq!(app.diff_history_status(), (false, false), "{label}: status");
        type_char(&mut app, 'u');
        assert_eq!(app.status, "Nothing to undo", "{label}: u reports empty");
        assert_eq!(
            app.diff_history_status(),
            (false, false),
            "{label}: status stays hidden"
        );
        assert_eq!(
            std::fs::read_to_string(&right).unwrap(),
            r_after,
            "{label}: file untouched"
        );
        app.editor.diff.as_mut().unwrap().source = two_files.clone();
        assert_eq!(
            app.diff_history_status(),
            (true, false),
            "{label}: stack returned with the TwoFiles source"
        );
    }
    // 真实交换后的非 TwoFiles 关闭方向敏感写回：undo/redo 栈不显示也不执行，
    // 交换回来仍保留原栈。
    app.editor.diff.as_mut().unwrap().source = crate::widgets::diff::DiffSource::HeadVsWorking {
        root: tmp.path().to_path_buf(),
        rel: String::from("right.txt"),
    };
    app.swap_diff_sides();
    assert!(app.editor.diff.as_ref().unwrap().swapped);
    assert_eq!(
        app.diff_history_status(),
        (false, false),
        "交换后的 HeadVsWorking 不显示 undo/redo"
    );
    type_char(&mut app, 'u');
    assert_eq!(app.status, "Nothing to undo");
    app.swap_diff_sides();
    assert!(!app.editor.diff.as_ref().unwrap().swapped);
    {
        let diff = app.editor.diff.as_mut().unwrap();
        diff.source = two_files.clone();
        diff.left_is_real_file = true;
    }
    assert_eq!(
        app.diff_history_status(),
        (true, false),
        "交换回来后原栈仍在"
    );

    // 真实交换 TwoFiles（调用 swap_diff_sides 互换左右路径）：仍可写回，
    // undo/redo 栈继续有效并可以真实撤销/重做，交换方向保持不变；交换回来
    // 后同一栈仍可撤销。
    app.swap_diff_sides();
    {
        let diff = app.editor.diff.as_ref().unwrap();
        assert!(diff.swapped, "TwoFiles 已真实交换");
        assert_eq!(diff.left_path, right, "交换后右侧文件移到左边");
        assert_eq!(diff.right_path, left, "交换后左侧文件移到右边");
    }
    assert_eq!(
        app.diff_history_status(),
        (true, false),
        "TwoFiles 真实交换后仍可 undo"
    );
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));
    assert!(
        app.editor.diff.as_ref().unwrap().swapped,
        "交换态 undo 后保持交换方向"
    );
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_after);
    assert_eq!(
        app.status,
        "Redid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (true, false));
    assert!(
        app.editor.diff.as_ref().unwrap().swapped,
        "交换态 redo 后保持交换方向"
    );
    app.swap_diff_sides();
    assert!(!app.editor.diff.as_ref().unwrap().swapped);
    assert_eq!(
        app.diff_history_status(),
        (true, false),
        "交换回来后同一栈仍有效"
    );
    type_char(&mut app, 'u');
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r_before);
    assert_eq!(
        app.status,
        "Undid: overwrite hunk in right.txt from the left side"
    );
    assert_eq!(app.diff_history_status(), (false, true));
}

/// Rejections and non-two-file fallbacks of the overwrite chords (Alt+Left /
/// Alt+Right, Vim on or off): a non-UTF-8 diff, unsaved text, a file changed
/// on disk, a vanished file, and a read-only snapshot diff that is neither
/// two-file nor SCM worktree.
#[test]
fn diff_overwrite_hunk_rejections_and_non_two_file_diffs() {
    let chord = |code| key(code, KeyModifiers::ALT);

    // Non-UTF-8 diff text is refused before touching disk.
    let (mut app, _tmp, _left, right) = diff_vim_app();
    let r0 = std::fs::read_to_string(&right).unwrap();
    app.editor.diff.as_mut().unwrap().text_encoding = encoding_rs::UTF_16LE;
    app.handle_key(chord(KeyCode::Right)).unwrap();
    assert!(
        app.status
            .contains("Hunk actions work on UTF-8 files only"),
        "{}",
        app.status
    );
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r0);

    // An unsaved buffer for a side blocks both directions.
    let (mut app, _tmp, left, right) = diff_vim_app();
    let diff_tab = app.editor.active_index();
    app.editor.open_pinned(&right).unwrap();
    let text_tab = app.editor.active_index();
    assert_ne!(text_tab, diff_tab);
    draw(&mut app, 120, 40);
    type_char(&mut app, 'i');
    type_char(&mut app, 'Z');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.dirty, "fixture: right.txt has unsaved edits");
    app.editor.select(diff_tab);
    draw(&mut app, 120, 40);
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    let (l0, r0) = (
        std::fs::read_to_string(&left).unwrap(),
        std::fs::read_to_string(&right).unwrap(),
    );
    app.handle_key(chord(KeyCode::Right)).unwrap();
    assert!(app.status.contains("Save the files first"), "{}", app.status);
    app.handle_key(chord(KeyCode::Left)).unwrap();
    assert!(app.status.contains("Save the files first"), "{}", app.status);
    assert_eq!(std::fs::read_to_string(&left).unwrap(), l0);
    assert_eq!(std::fs::read_to_string(&right).unwrap(), r0);

    // A disk change after the diff was built is refused rather than
    // clobbered by the stale patch.
    let (mut app, _tmp, _left, right) = diff_vim_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    std::fs::write(&right, "changed on disk\n").unwrap();
    app.handle_key(chord(KeyCode::Right)).unwrap();
    assert!(
        app.status
            .contains("The file changed on disk; reopen the diff before overwriting a hunk"),
        "{}",
        app.status
    );
    assert_eq!(
        std::fs::read_to_string(&right).unwrap(),
        "changed on disk\n"
    );

    // Removing either side means there are no longer two files to rewrite.
    let (mut app, _tmp, _left, right) = diff_vim_app();
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    std::fs::remove_file(&right).unwrap();
    app.handle_key(chord(KeyCode::Left)).unwrap();
    assert!(
        app.status
            .contains("Overwriting a hunk needs two files on disk"),
        "{}",
        app.status
    );
    app.handle_key(chord(KeyCode::Right)).unwrap();
    assert!(
        app.status
            .contains("Overwriting a hunk needs two files on disk"),
        "{}",
        app.status
    );

    // A snapshot diff has neither a real left file nor a Source Control
    // working-tree side: Right falls through to the SCM-only revert and
    // Left refuses the synthetic left side.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    {
        let d = app.editor.diff.as_mut().unwrap();
        d.left_is_real_file = false;
        d.left_is_git_head = false;
    }
    app.editor
        .diff
        .as_mut()
        .unwrap()
        .set_normal_cursor(DiffCursor::new(DiffSide::Right, 3, 0));
    app.handle_key(chord(KeyCode::Right)).unwrap();
    assert!(
        app.status
            .contains("Hunk actions need a working-tree diff from Source Control"),
        "{}",
        app.status
    );
    app.handle_key(chord(KeyCode::Left)).unwrap();
    assert!(
        app.status
            .contains("Right-to-left overwrite needs a two-file diff"),
        "{}",
        app.status
    );
}

/// Alt+Down / Alt+Up hunk navigation centres the landed change in the
/// laid-out diff body instead of parking it on the old third row. The first
/// jump with no caret anchors on the middle of the viewport, and every
/// landed hunk keeps its row at the body's vertical middle. Works with Vim
/// on or off; the retired F7 stays dead in the diff.
#[test]
fn diff_hunk_navigation_centres_the_active_hunk() {
    let tmp = tempfile::tempdir().unwrap();
    let left_path = tmp.path().join("left.txt");
    let right_path = tmp.path().join("right.txt");
    let left: Vec<String> = (0..90).map(|i| format!("line {i:02}")).collect();
    let mut right = left.clone();
    right[20] = "CHANGE twenty".into();
    right[45] = "CHANGE fortyfive".into();
    right[70] = "CHANGE seventy".into();
    std::fs::write(&left_path, left.join("\n") + "\n").unwrap();
    std::fs::write(&right_path, right.join("\n") + "\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left_path, &right_path).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 36);
    let body_rows = app.editor.last_inner.height.saturating_sub(2) as usize;
    assert!(body_rows >= 12, "fixture: body_rows={body_rows}");
    let centre = (body_rows - 1) / 2;
    let chord = |code| key(code, KeyModifiers::ALT);

    // With no caret the first jump anchors on the middle of the viewport
    // (row 0..body), so the next hunk (row 20) is the first one below it.
    app.handle_key(chord(KeyCode::Down)).unwrap();
    draw(&mut app, 120, 36);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert_eq!(d.action_row(), 20, "first Alt+Down lands on hunk 1");
        assert_eq!(
            d.scroll + centre,
            20,
            "hunk 1 is centred: scroll={} centre={centre} body_rows={body_rows}",
            d.scroll
        );
        assert_ne!(d.scroll, 20 - 2, "not the old third-row context");
    }
    // The next hunk (row 45) is centred too.
    app.handle_key(chord(KeyCode::Down)).unwrap();
    draw(&mut app, 120, 36);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert_eq!(d.action_row(), 45);
        assert_eq!(
            d.scroll + centre,
            45,
            "hunk 2 is centred: scroll={} centre={centre}",
            d.scroll
        );
    }
    // Up returns to row 20, still centred.
    app.handle_key(chord(KeyCode::Up)).unwrap();
    draw(&mut app, 120, 36);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert_eq!(d.action_row(), 20);
        assert_eq!(d.scroll + centre, 20);
    }
    // Alt+Down in a non-Vim diff takes the same centred path; retired F7
    // no longer navigates a diff at all.
    app.vim.enabled = false;
    draw(&mut app, 120, 36);
    app.handle_key(key(KeyCode::F(7), KeyModifiers::NONE)).unwrap();
    draw(&mut app, 120, 36);
    assert_eq!(
        app.editor.diff.as_ref().unwrap().action_row(),
        20,
        "F7 is retired in a diff"
    );
    app.handle_key(chord(KeyCode::Down)).unwrap();
    draw(&mut app, 120, 36);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert_eq!(d.action_row(), 45);
        assert_eq!(
            d.scroll + centre,
            45,
            "Alt+Down centres the next hunk too"
        );
    }
}

/// 多行 hunk 内部时 Alt+Down / Alt+Up 的语义一致：向下前进到下一个 hunk，
/// 向上跳过光标所在的整个 hunk，而不是停在它的首行。普通两文件 diff 到
/// 文件首尾时保持不动，不再回绕。已退役的 F7 / Shift+F7 / Ctrl+Alt 组合
/// 不再跳转；Alt 在 Visual 下也能用，并先清除 Visual 再落到目标 hunk。
#[test]
fn diff_hunk_navigation_from_inside_a_multi_line_hunk_skips_it() {
    let tmp = tempfile::tempdir().unwrap();
    let left_path = tmp.path().join("left.txt");
    let right_path = tmp.path().join("right.txt");
    let left: Vec<String> = (0..60).map(|i| format!("line {i:02}")).collect();
    let mut right = left.clone();
    for i in 20..23 {
        right[i] = format!("CHANGE {i}");
    }
    for i in 40..42 {
        right[i] = format!("CHANGE {i}");
    }
    std::fs::write(&left_path, left.join("\n") + "\n").unwrap();
    std::fs::write(&right_path, right.join("\n") + "\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left_path, &right_path).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 36);
    let at = |app: &mut App, row: usize| {
        app.editor
            .diff
            .as_mut()
            .unwrap()
            .set_normal_cursor(DiffCursor::new(DiffSide::Right, row, 0));
    };
    let chord = |code| key(code, KeyModifiers::ALT);
    let retired_ctrl_alt = |code| key(code, KeyModifiers::CONTROL | KeyModifiers::ALT);

    // Hunk 0 spans rows 20..=22; hunk 1 spans 40..=41.
    at(&mut app, 20);
    type_keys(&mut app, "j");
    assert_eq!(cursor(&app).1, 21, "j lands inside hunk 0");

    // The retired diff chords no longer jump.
    for (label, k) in [
        ("F7", key(KeyCode::F(7), KeyModifiers::NONE)),
        ("Shift+F7", key(KeyCode::F(7), KeyModifiers::SHIFT)),
        ("Ctrl+Alt+Up", retired_ctrl_alt(KeyCode::Up)),
        ("Ctrl+Alt+Down", retired_ctrl_alt(KeyCode::Down)),
        ("Ctrl+Up", key(KeyCode::Up, KeyModifiers::CONTROL)),
        ("Ctrl+Down", key(KeyCode::Down, KeyModifiers::CONTROL)),
    ] {
        at(&mut app, 21);
        app.editor.diff.as_mut().unwrap().nav_anchor = None;
        app.handle_key(k).unwrap();
        assert!(
            app.editor.diff.as_ref().unwrap().nav_anchor.is_none(),
            "{label} must not jump a diff hunk"
        );
    }

    at(&mut app, 21);
    app.handle_key(chord(KeyCode::Up)).unwrap();
    assert_eq!(
        cursor(&app).1,
        21,
        "Alt+Up at the first hunk stays put instead of wrapping"
    );
    at(&mut app, 41);
    app.handle_key(chord(KeyCode::Up)).unwrap();
    assert_eq!(
        cursor(&app).1,
        20,
        "Alt+Up from inside hunk 1 reaches hunk 0"
    );
    at(&mut app, 21);
    app.handle_key(chord(KeyCode::Down)).unwrap();
    assert_eq!(
        cursor(&app).1,
        40,
        "Alt+Down from inside hunk 0 reaches hunk 1"
    );
    at(&mut app, 41);
    app.handle_key(chord(KeyCode::Down)).unwrap();
    assert_eq!(
        cursor(&app).1,
        41,
        "Alt+Down at the last hunk stays put instead of wrapping"
    );

    // Vim Visual-LINE: the diff chord is independent of Vim, so it clears
    // the Visual state and lands the caret on the target hunk.
    at(&mut app, 41);
    type_keys(&mut app, "V");
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    app.handle_key(chord(KeyCode::Up)).unwrap();
    assert_eq!(cursor(&app).1, 20);
    assert_eq!(
        app.vim.mode(),
        VimMode::Normal,
        "Alt+Up leaves Visual cleanly"
    );
    assert!(
        app.editor.diff.as_ref().unwrap().selection.is_none(),
        "Alt+Up must not leave a stale Visual highlight"
    );
}

/// Clicking a change hunk's tick in a side-by-side diff's right-hand
/// overview ruler jumps to and centres that hunk (like Alt+Down),
/// hovering the tick names `Jump to hunk`, and clicking a blank cell of the
/// ruler lane leaves the caret/scroll alone instead of clearing the diff
/// caret. Works with Vim off, so the ruler is not Vim-only.
#[test]
fn diff_ruler_marker_click_jumps_to_hunk() {
    use crossterm::event::{MouseButton, MouseEventKind};

    let tmp = tempfile::tempdir().unwrap();
    let left_path = tmp.path().join("left.txt");
    let right_path = tmp.path().join("right.txt");
    let left: Vec<String> = (0..90).map(|i| format!("line {i:02}")).collect();
    let mut right = left.clone();
    right[20] = "CHANGE twenty".into();
    right[45] = "CHANGE fortyfive".into();
    right[70] = "CHANGE seventy".into();
    std::fs::write(&left_path, left.join("\n") + "\n").unwrap();
    std::fs::write(&right_path, right.join("\n") + "\n").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_diff(&left_path, &right_path).unwrap();
    app.focus = Pane::Editor;
    app.vim.enabled = false;
    app.applied_settings.vim.use_system_clipboard = false;
    draw(&mut app, 120, 36);
    let body_rows = app.editor.last_inner.height.saturating_sub(2) as usize;
    assert!(body_rows >= 12, "fixture: body_rows={body_rows}");
    let centre = (body_rows - 1) / 2;

    let marks = app.editor.diff_ruler_marks.clone();
    assert_eq!(marks.len(), 3, "one tick per hunk: {marks:?}");
    assert_eq!(
        marks.iter().map(|&(_, row)| row).collect::<Vec<_>>(),
        vec![20, 45, 70]
    );
    for &(rect, _) in &marks {
        assert_eq!(app.ui_tooltip_at(rect.x, rect.y), Some("Jump to hunk"));
    }
    let lane = app.editor.diff_ruler_area;
    assert_eq!(lane.width, 1, "the ruler lane is one column wide");
    let blank_y = (lane.y..lane.bottom())
        .find(|&y| !marks.iter().any(|(rect, _)| rect.y == y))
        .expect("a blank ruler row");
    assert_eq!(app.ui_tooltip_at(lane.x, blank_y), None);

    // Click the third hunk's tick: it lands on row 70 and centres there.
    let (target, _) = marks
        .iter()
        .copied()
        .find(|&(_, row)| row == 70)
        .expect("third hunk tick");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        target.x,
        target.y,
    ));
    draw(&mut app, 120, 36);
    {
        let d = app.editor.diff.as_ref().unwrap();
        assert_eq!(d.action_row(), 70, "click jumps to the chosen hunk");
        assert_eq!(d.caret_row(), Some(70));
        assert_eq!(
            d.scroll + centre,
            70,
            "marker click centres the hunk: scroll={} centre={centre}",
            d.scroll
        );
        assert_eq!(d.hunk_position_at(d.action_row()), (3, 3));
    }
    let scr = draw_screen(&mut app, 120, 36);
    assert!(
        scr.lines().any(|l| l.trim_end().ends_with(": 3/3")),
        "the footer follows the clicked hunk:\n{scr}"
    );
    let scroll_before = app.editor.diff.as_ref().unwrap().scroll;
    let lane = app.editor.diff_ruler_area;
    let blank_y = (lane.y..lane.bottom())
        .find(|&y| {
            !app.editor
                .diff_ruler_marks
                .iter()
                .any(|(rect, _)| rect.y == y)
        })
        .expect("a blank ruler row");
    app.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        lane.x,
        blank_y,
    ));
    draw(&mut app, 120, 36);
    let d = app.editor.diff.as_ref().unwrap();
    assert_eq!(d.action_row(), 70, "a blank ruler click leaves the caret");
    assert_eq!(d.caret_row(), Some(70));
    assert_eq!(d.scroll, scroll_before, "a blank ruler click leaves scroll");
}

/// The footer's advertised overwrite directions are computed per frame and
/// do not depend on Vim mode: both for a two-file diff, left→right only for
/// a Source Control working-tree diff (and neither when its right side is
/// unsaved or not UTF-8), nothing for other diff kinds, and inactive split
/// groups are cleared.
#[test]
fn diff_hunk_hints_follow_supported_diff_directions() {
    // Two-file diff: both overwrite directions are advertised.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, true));

    // Vim off: the Alt overwrite chords still work, so the hints stay.
    app.vim.enabled = false;
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, true));

    // Splitting makes the diff group inactive: the frame clears its hints.
    app.vim.enabled = true;
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, true));
    app.split_editor();
    draw(&mut app, 120, 40);
    let inactive = app
        .editor_layout
        .inactive_groups()
        .next()
        .expect("split leaves the diff in an inactive group");
    assert_eq!(
        inactive.editors[inactive.active_index()].diff_hunk_hints,
        (false, false)
    );
    assert_eq!(app.editor.diff_hunk_hints, (false, false));

    // A Source Control working-tree diff only advertises left→right (the
    // revert); unsaved right text or a non-UTF-8 diff advertises neither.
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
    app.tag_open_diff(crate::widgets::diff::DiffSource::HeadVsWorking {
        root: root.to_path_buf(),
        rel: String::from("v.txt"),
    });
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, false));
    app.editor.diff.as_mut().unwrap().right_is_unsaved = true;
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (false, false));
    app.editor.diff.as_mut().unwrap().right_is_unsaved = false;
    app.editor.diff.as_mut().unwrap().text_encoding = encoding_rs::UTF_16LE;
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (false, false));
    // 交换后的非两文件对比不再提示方向性写回，交换回来恢复原提示。
    app.editor.diff.as_mut().unwrap().text_encoding = encoding_rs::UTF_8;
    app.swap_diff_sides();
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (false, false));
    app.swap_diff_sides();
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, false));

    // 两文件对比交换后两侧仍是真实文件，仍提示双向写回。
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    app.swap_diff_sides();
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (true, true));

    // Another read-only diff (no real left file and no HEAD side) advertises
    // neither direction.
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    {
        let d = app.editor.diff.as_mut().unwrap();
        d.left_is_real_file = false;
        d.left_is_git_head = false;
    }
    draw(&mut app, 120, 40);
    assert_eq!(app.editor.diff_hunk_hints, (false, false));
}

/// 非 Vim 模式下处于右栏内联编辑态时，Alt+Up/Down/Left/Right 仍须退出编辑
/// 选区并执行 hunk 跳转/覆写，同时普通 `u` 继续输入正文不被抢作 hunk undo。
#[test]
fn non_vim_diff_right_edit_allows_alt_hunk_chords_and_keeps_typing_u() {
    use crate::widgets::diff::{DiffSelection, DiffSide};
    let (mut app, _tmp, left, right) = diff_vim_app();
    app.vim.enabled = false;
    let enter_right_edit = |app: &mut App, row: usize| {
        let d = app.editor.diff.as_mut().unwrap();
        d.selection = Some(DiffSelection {
            side: DiffSide::Right,
            anchor_row: row,
            anchor_col: 0,
            head_row: row,
            head_col: 0,
        });
    };
    enter_right_edit(&mut app, 0);
    assert!(app.editor.diff.as_ref().unwrap().is_editing_right());

    // Alt+Down 退出右栏编辑态并跳到下一个 hunk
    app.handle_key(key(KeyCode::Down, KeyModifiers::ALT))
        .unwrap();
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());
    let down_row = app.editor.diff.as_ref().unwrap().cursor.unwrap().row;

    // 再次进入右栏编辑态，Alt+Up 应退出编辑态并跳回上一个 hunk
    enter_right_edit(&mut app, down_row);
    app.handle_key(key(KeyCode::Up, KeyModifiers::ALT)).unwrap();
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());

    // 重新进入右栏编辑态，Alt+Right 应执行左覆写右而非被编辑态吞掉
    park_diff_row(&mut app, 3);
    enter_right_edit(&mut app, 3);
    let before_right = std::fs::read_to_string(&right).unwrap();
    app.handle_key(key(KeyCode::Right, KeyModifiers::ALT))
        .unwrap();
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());
    assert_ne!(std::fs::read_to_string(&right).unwrap(), before_right);

    // 重新建两文件 diff 测右栏编辑态下 Alt+Left（右覆写左 else 分支）
    let (mut app2, _tmp2, left2, _right2) = diff_vim_app();
    app2.vim.enabled = false;
    park_diff_row(&mut app2, 3);
    enter_right_edit(&mut app2, 3);
    let before_left = std::fs::read_to_string(&left2).unwrap();
    app2.handle_key(key(KeyCode::Left, KeyModifiers::ALT))
        .unwrap();
    assert!(!app2.editor.diff.as_ref().unwrap().is_editing_right());
    assert_ne!(std::fs::read_to_string(&left2).unwrap(), before_left);
    let _ = left;

    // 右栏内联编辑态下输入普通字符 `u` 仍应插入正文，而不是触发 hunk undo
    enter_right_edit(&mut app, 0);
    app.handle_key(key(KeyCode::Char('u'), KeyModifiers::NONE))
        .unwrap();
    assert!(
        app.editor.diff.as_ref().unwrap().right_lines[0].starts_with("ufn alpha()"),
        "右栏编辑态下按 u 应写入正文: {:?}",
        app.editor.diff.as_ref().unwrap().right_lines[0]
    );
}

/// 在可编辑 Diff 视图下双向切换 Vim 模式（ON→OFF 与 OFF→ON）及执行
/// `vim_enter_normal_mode_command` 时，均必须同步清理 `diff.selection`。
#[test]
fn toggling_vim_mode_in_diff_clears_diff_selection() {
    use crate::widgets::diff::{DiffSelection, DiffSide};
    let (mut app, _tmp, _left, _right) = diff_vim_app();
    let right_before = app.editor.diff.as_ref().unwrap().right_lines.clone();
    type_keys(&mut app, "vll");
    assert!(app.editor.diff.as_ref().unwrap().selection.is_some());

    // 1. ON -> OFF
    app.toggle_vim_mode();
    assert!(!app.vim.enabled);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());
    assert!(!app.editor.diff.as_ref().unwrap().is_editing_right());

    // 关闭 Vim 后按普通字母不会意外改写右侧内容
    app.handle_key(key(KeyCode::Char('q'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.diff.as_ref().unwrap().right_lines, right_before);

    // 2. OFF -> ON：非 Vim 右栏选区存在时开启 Vim，必须清理残留选区
    app.editor.diff.as_mut().unwrap().selection = Some(DiffSelection {
        side: DiffSide::Right,
        anchor_row: 0,
        anchor_col: 0,
        head_row: 0,
        head_col: 2,
    });
    assert!(app.editor.diff.as_ref().unwrap().is_editing_right());
    app.toggle_vim_mode();
    assert!(app.vim.enabled);
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());

    // 3. vim_enter_normal_mode_command 同样清理 diff.selection
    type_keys(&mut app, "vll");
    assert!(app.editor.diff.as_ref().unwrap().selection.is_some());
    app.vim_enter_normal_mode_command();
    assert!(app.editor.diff.as_ref().unwrap().selection.is_none());
}
