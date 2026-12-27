//! The Source Control panel's own tests, moved out of source_control.rs (#2062).

use super::*;

fn buffer_to_string(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.y..buf.area.y + buf.area.height {
        for x in buf.area.x..buf.area.x + buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn dummy_status_with_branch(name: &str) -> GitStatus {
    GitStatus {
        in_repo: true,
        branch: Some(name.to_string()),
        detached_hash: None,
        ahead: 0,
        behind: 0,
        head_oid: None,
        ignored: std::sync::Arc::default(),
        decorations: std::sync::Arc::default(),
        dirty: false,
        repo_root: None,
        changed_count: 0,
        prepared_message: None,
        operation: None,
        rebasing_branch: None,
        upstream: None,
    }
}

fn merging(message: Option<&str>) -> GitStatus {
    GitStatus {
        prepared_message: message.map(String::from),
        ..dummy_status_with_branch("main")
    }
}

fn change(path: &str, kind: ChangeKind) -> ChangeEntry {
    ChangeEntry {
        path: path.into(),
        kind,
        ..Default::default()
    }
}

fn render_panel(p: &mut SourceControlPanel, cx: &ViewCx, width: u16, height: u16) -> Buffer {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    p.draw(cx, area, &mut buf);
    buf
}

fn render_rows(p: &mut SourceControlPanel, cx: &ViewCx) -> Vec<String> {
    render_rows_in(p, cx, 30)
}

fn render_rows_in(p: &mut SourceControlPanel, cx: &ViewCx, height: u16) -> Vec<String> {
    let buf = render_panel(p, cx, 40, height);
    (0..height)
        .map(|y| (0..40).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

fn find_row_y(buf: &Buffer, pred: impl Fn(&str) -> bool) -> u16 {
    (buf.area.y..buf.area.bottom())
        .find(|&y| {
            let row: String = (buf.area.x..buf.area.right())
                .map(|x| buf[(x, y)].symbol())
                .collect();
            pred(&row)
        })
        .expect("matching row must render")
}

fn long_message_panel(lines: usize) -> SourceControlPanel {
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let text: Vec<String> = (1..=lines).map(|n| format!("line{n}")).collect();
    p.insert_str(&text.join("\n"));
    p
}

/// A change row too long for the panel ends in `…` and reports its full path
/// for the hover popup; a row that fits does neither.
#[test]
fn a_clipped_change_row_ends_in_an_ellipsis_and_reports_its_path() {
    let mut p = SourceControlPanel::new();
    let long = "docs/architecture/a_really_long_file_name_that_cannot_fit.md";
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change(long, ChangeKind::Modified),
            change("b.py", ChangeKind::Modified),
        ],
    );
    let buf = render_panel(&mut p, &ViewCx::default(), 40, 30);
    let y_long = find_row_y(&buf, |r| r.contains('\u{2026}'));
    let y_short = find_row_y(&buf, |r| r.contains("b.py"));
    assert_eq!(p.clipped_path_at_y(y_long).as_deref(), Some(long));
    assert_eq!(p.clipped_path_at_y(y_short), None);
}

/// #1241: commit-message editing appends chars, handles backspace (including
/// no-op at start) and forward delete, and normalizes pasted CRLF/CR to LF.
#[test]
fn commit_message_insert_delete_and_paste_normalization() {
    let mut p = SourceControlPanel::new();
    p.backspace();
    assert_eq!((p.message.as_str(), p.message_cursor), ("", 0));

    p.insert_char('h');
    p.insert_char('i');
    assert_eq!((p.message.as_str(), p.message_cursor), ("hi", 2));

    let mut p = SourceControlPanel::new();
    p.insert_str("abc");
    p.backspace();
    assert_eq!((p.message.as_str(), p.message_cursor), ("ab", 2));

    let mut p = SourceControlPanel::new();
    p.insert_str("abc");
    p.home();
    p.delete_char();
    assert_eq!((p.message.as_str(), p.message_cursor), ("bc", 0));

    let mut p = SourceControlPanel::new();
    p.insert_str("a\r\n\r\nb\rc\nd");
    assert_eq!(p.message, "a\n\nb\nc\nd");
    assert_eq!(p.message_cursor, p.message.chars().count());
}

/// Vim mode's `Ctrl+w` in the commit box deletes the word before the caret,
/// whitespace included, like the other single-line prompt fields.
#[test]
fn commit_message_backspace_word_deletes_a_word() {
    let mut p = SourceControlPanel::new();
    p.insert_str("fix: alpha beta");
    p.backspace_word();
    assert_eq!((p.message.as_str(), p.message_cursor), ("fix: alpha ", 11));
    p.backspace_word();
    assert_eq!((p.message.as_str(), p.message_cursor), ("fix: ", 5));
    p.backspace_word();
    assert_eq!((p.message.as_str(), p.message_cursor), ("", 0));

    let mut p = SourceControlPanel::new();
    p.insert_str("修复 alpha 世界");
    p.backspace_word();
    assert_eq!(p.message, "修复 alpha ");
    assert_eq!(p.message_cursor, "修复 alpha ".chars().count());
}

/// #1334: Home/End move within the caret's line (including on an empty line
/// and on single-line messages), whole-message moves jump to ends, and
/// Up/Down navigate across lines clamping the column and stopping at bounds.
#[test]
fn commit_message_cursor_navigation_single_and_multiline() {
    let mut p = SourceControlPanel::new();
    p.insert_str("one line");
    p.home();
    assert_eq!(p.message_cursor, 0);
    p.end();
    assert_eq!(p.message_cursor, 8);

    let mut p = SourceControlPanel::new();
    p.insert_str("Add rounding\n\nRounds to cents.\nFixes 42");
    assert!(p.move_cursor_up());
    p.home();
    p.insert_char('[');
    p.end();
    p.insert_char(']');
    assert_eq!(p.message, "Add rounding\n\n[Rounds to cents.]\nFixes 42");

    // Empty line between subject and body: Home and End both stay on it.
    let mut p = SourceControlPanel::new();
    p.insert_str("a\n\nbody");
    assert!(p.move_cursor_up());
    p.end();
    assert_eq!(p.message_cursor, 2);
    p.home();
    assert_eq!(p.message_cursor, 2);

    // Whole-message start/end still reach index 0 and the end from any line.
    let mut p = SourceControlPanel::new();
    p.insert_str("subject\n\nbody\nlast");
    assert!(p.move_cursor_up());
    p.message_start();
    assert_eq!(p.message_cursor, 0);
    assert!(p.move_cursor_down());
    p.message_end();
    assert_eq!(p.message_cursor, p.message.chars().count());

    // Up/Down clamp column to shorter lines and report false at first/last line.
    let mut p = SourceControlPanel::new();
    p.insert_str("abcdef\nxy\nlonger");
    assert!(p.move_cursor_up(), "from the last line up");
    assert_eq!(
        p.message_cursor,
        7 + 2,
        "column 6 clamps to the end of 'xy'"
    );
    assert!(p.move_cursor_up());
    assert_eq!(p.message_cursor, 2);
    assert!(!p.move_cursor_up(), "the first line has nothing above");
    assert!(p.move_cursor_down());
    assert!(p.move_cursor_down());
    assert_eq!(p.message_cursor, 10 + 2);
    assert!(!p.move_cursor_down(), "the last line has nothing below");
}

/// #1282, #1336: prepared merge/revert messages seed an empty box whole
/// (caret at end), stay idempotent across refreshes, clear when the
/// operation ends, and never overwrite user-typed text or edited seeds.
#[test]
fn prepared_message_seeds_empty_box_and_preserves_user_edits() {
    let mut p = SourceControlPanel::new();
    p.set_status(merging(None), Vec::new());
    assert_eq!(p.message, "");

    p.set_status(merging(Some("Merge branch 'other'")), Vec::new());
    assert_eq!(p.message, "Merge branch 'other'");
    assert_eq!(p.message_cursor, p.message.chars().count());
    p.set_status(merging(None), Vec::new());
    assert_eq!(p.message, "", "the merge was committed or aborted");

    let prepared = "Revert \"x\"\n\nThis reverts commit abc.";
    p.set_status(merging(Some(prepared)), Vec::new());
    assert_eq!(p.message, prepared);
    assert_eq!(p.message_cursor, p.message.chars().count());
    p.set_status(merging(Some(prepared)), Vec::new());
    assert_eq!(p.message, prepared, "a refresh doesn't seed it twice");
    p.set_status(merging(None), Vec::new());
    assert_eq!(p.message, "", "the revert was committed or aborted");

    // Pre-existing user text survives during and after a merge.
    let mut p = SourceControlPanel::new();
    p.insert_str("my own words");
    p.set_status(merging(Some("Merge branch 'other'")), Vec::new());
    assert_eq!(p.message, "my own words");
    p.set_status(merging(None), Vec::new());
    assert_eq!(p.message, "my own words");

    // An edited single-line or multi-line seed becomes the user's text.
    let mut p = SourceControlPanel::new();
    p.set_status(merging(Some("Merge branch 'other'")), Vec::new());
    p.insert_str(" into main");
    p.set_status(merging(None), Vec::new());
    assert_eq!(p.message, "Merge branch 'other' into main");

    let mut p = SourceControlPanel::new();
    p.set_status(merging(Some(prepared)), Vec::new());
    p.insert_str(" It broke checkout.");
    p.set_status(merging(None), Vec::new());
    assert_eq!(
        p.message,
        "Revert \"x\"\n\nThis reverts commit abc. It broke checkout."
    );
}

/// #1620: commit templates re-seed after a commit, track repository/template
/// switches while untouched, never clobber user-typed or edited text, and
/// stay cleared when the user explicitly clears the box.
#[test]
fn commit_template_seeding_across_commits_repo_switches_and_clears() {
    let mut p = SourceControlPanel::new();
    p.set_status(merging(Some("PROJ-:\n\nWhy:")), Vec::new());
    assert_eq!(p.message, "PROJ-:\n\nWhy:");
    p.insert_str(" because");
    p.clear_after_commit();
    assert_eq!(p.message, "");
    p.set_status(merging(Some("PROJ-:\n\nWhy:")), Vec::new());
    assert_eq!(p.message, "PROJ-:\n\nWhy:", "seeded for the next commit");

    // Untouched seed follows repo switch; edited seed is kept.
    let mut p = SourceControlPanel::new();
    p.set_status(merging(Some("A-:")), Vec::new());
    p.set_status(merging(Some("B-:")), Vec::new());
    assert_eq!(p.message, "B-:");
    p.insert_str(" edited");
    p.set_status(merging(Some("A-:")), Vec::new());
    assert_eq!(p.message, "B-: edited");

    // Typed text survives template changes.
    let mut p = SourceControlPanel::new();
    p.insert_str("fix: my words");
    p.set_status(merging(Some("PROJ-:")), Vec::new());
    p.set_status(merging(Some("TEAM-:")), Vec::new());
    assert_eq!(p.message, "fix: my words");

    // Manually cleared seeds (template or merge) are not refilled on refresh.
    for seed in ["PROJ-:", "Merge branch 'other'"] {
        let mut p = SourceControlPanel::new();
        p.set_status(merging(Some(seed)), Vec::new());
        p.clear_message();
        p.set_status(merging(Some(seed)), Vec::new());
        assert_eq!(p.message, "", "cleared seed {seed:?} must stay empty");
    }
}

/// `wrap_feedback` splits long words, caps rows with an ellipsis, and handles
/// zero width/rows; `paragraph_line_count` counts exact-fit words once.
#[test]
fn feedback_and_paragraph_line_wrapping_edges() {
    assert_eq!(
        wrap_feedback("abcdefghij kl", 4, 4),
        ["abcd", "efgh", "ij", "kl"]
    );
    let rows = wrap_feedback(&"word ".repeat(40), 10, 2);
    assert_eq!(rows.len(), 2);
    assert!(
        rows[1].ends_with('…') && rows[1].chars().count() <= 10,
        "{rows:?}"
    );
    assert!(wrap_feedback("anything", 0, 3).is_empty());
    assert!(wrap_feedback("one two three four", 5, 0).is_empty());

    assert_eq!(empty_state::paragraph_line_count("abcdefghij", 5), 2);
    assert_eq!(empty_state::paragraph_line_count("ab abcdefghij", 5), 3);
    assert_eq!(empty_state::paragraph_line_count("abcdefghij x", 5), 3);
    assert_eq!(empty_state::paragraph_line_count("abcdefghijk", 5), 3);
}

/// #858: commit feedback never spills past the panel edge — success shows its
/// first line on one row without shifting the list, short errors render whole,
/// and long errors wrap cleanly inside the panel.
#[test]
fn commit_feedback_wraps_errors_clips_success_and_stays_inside_panel() {
    let draw_wide = |width: u16, feedback: &str, is_error: bool| -> (Buffer, Rect) {
        let mut p = SourceControlPanel::new();
        p.set_status(dummy_status_with_branch("main"), Vec::new());
        p.commit_feedback = Some(feedback.to_string());
        p.commit_feedback_is_error = is_error;
        let panel_area = Rect::new(0, 0, width, 30);
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 30));
        p.draw(&ViewCx::default(), panel_area, &mut buf);
        (buf, panel_area)
    };
    let assert_no_spill = |buf: &Buffer, area: Rect| {
        for y in area.top()..area.bottom() {
            for x in area.right()..80 {
                let sym = buf[(x, y)].symbol();
                assert!(
                    sym == " " || sym.is_empty(),
                    "cell ({x}, {y}) past the panel carries {sym:?}"
                );
            }
        }
    };
    let panel_text = |buf: &Buffer, area: Rect| -> String {
        (area.top()..area.bottom())
            .map(|y| {
                (area.left()..area.right())
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // Multi-line success feedback shows only its first line and stays clipped.
    let (buf, area) = draw_wide(
        28,
        "[main 5a6cd5c] Add per-category report with a subject longer than the panel\n \
         3 files changed, 38 insertions(+)\n create mode 100644 report.py",
        false,
    );
    assert_no_spill(&buf, area);
    let text = panel_text(&buf, area);
    assert!(text.contains("[main 5a6cd5c] Add"), "{text:?}");
    assert!(
        !text.contains("changed") && !text.contains("create mode"),
        "only git's first line belongs in the panel: {text:?}"
    );

    // Short one-line success feedback keeps the change list at the same y.
    let list_top = |feedback: &str| {
        let mut p = SourceControlPanel::new();
        p.status.in_repo = true;
        p.commit_feedback = Some(feedback.to_string());
        render_panel(&mut p, &ViewCx::default(), 40, 24);
        p.last_list_area.y
    };
    assert_eq!(list_top("[main 548c72d] Merge"), list_top("x"));

    // Short error is drawn whole; long errors wrap without spilling past the panel.
    let (buf, area) = draw_wide(28, "Empty commit message", true);
    assert!(panel_text(&buf, area).contains("Empty commit message"));

    let (buf, area) = draw_wide(
        28,
        "error: pathspec 'a-very-long-file-name-that-runs-on.rs' did not match",
        true,
    );
    assert_no_spill(&buf, area);
    assert!(panel_text(&buf, area).contains("error: pathspec"));

    let msg = "Resolve 1 merge conflict (README.md) and stage it before committing";
    let (buf, area) = draw_wide(32, msg, true);
    assert_no_spill(&buf, area);
    let words: Vec<String> = (0..area.height)
        .flat_map(|y| {
            let row: String = (1..31).map(|x| buf[(x, y)].symbol()).collect();
            row.split_whitespace().map(String::from).collect::<Vec<_>>()
        })
        .collect();
    let joined = words.join(" ");
    assert!(
        joined.contains(msg),
        "the whole error is on screen: {joined}"
    );
}

/// Neither the commit placeholder nor a long typed message overflows past the
/// input box's right border, and long messages scroll horizontally to keep
/// the caret and tail visible.
#[test]
fn input_box_clips_placeholder_and_long_text_and_scrolls_horizontally() {
    let assert_row_clean = |buf: &Buffer, panel: Rect, row: u16, label: &str| {
        for x in panel.right()..buf.area.right() {
            let sym = buf[(x, row)].symbol();
            assert!(
                sym == " " || sym.is_empty(),
                "{label}: column {x} past right edge {} carries {sym:?}",
                panel.right()
            );
        }
    };

    let panel_area = Rect::new(0, 0, 28, 30);
    let buf_area = Rect::new(0, 0, 80, 30);

    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let mut buf = Buffer::empty(buf_area);
    p.draw(&ViewCx::default(), panel_area, &mut buf);
    assert_row_clean(&buf, panel_area, p.last_input_area.y + 1, "placeholder");

    p.message = "this is a very long commit message that should not overflow the input box at all"
        .to_string();
    let mut buf = Buffer::empty(buf_area);
    p.draw(&ViewCx::default(), panel_area, &mut buf);
    assert_row_clean(&buf, panel_area, p.last_input_area.y + 1, "typed message");

    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    p.insert_str("/var/folders/8r/rz52gwd56wz0yw3sqc7xprgm0000gn/T/croft");
    let cx = ViewCx {
        focused: true,
        ..ViewCx::default()
    };
    let buf = render_panel(&mut p, &cx, 28, 30);
    assert!(
        p.cursor_screen_pos(cx.focused).is_some(),
        "the caret must stay visible when the message exceeds the box width"
    );
    let row = p.last_input_area.y + 1;
    let rendered: String = (p.last_input_area.x..p.last_input_area.right())
        .map(|x| buf[(x, row)].symbol())
        .collect();
    assert!(
        rendered.contains("croft"),
        "the box must scroll horizontally to reveal the tail; got {rendered:?}"
    );
}

/// `cursor_screen_pos` hides before first render, when unfocused, and outside
/// a repo; when focused in a repo it lands at the first inner text cell and
/// advances one column per inserted character.
#[test]
fn cursor_screen_pos_visibility_and_position() {
    let focused = ViewCx {
        focused: true,
        ..ViewCx::default()
    };

    let mut p = SourceControlPanel::new();
    p.status = dummy_status_with_branch("main");
    assert_eq!(
        p.cursor_screen_pos(true),
        None,
        "hidden before first render"
    );

    render_panel(&mut p, &ViewCx::default(), 40, 16);
    assert_eq!(p.cursor_screen_pos(false), None, "hidden when unfocused");

    let mut no_repo = SourceControlPanel::new();
    render_panel(&mut no_repo, &focused, 40, 30);
    assert_eq!(
        no_repo.cursor_screen_pos(true),
        None,
        "hidden in no-repo empty state"
    );

    render_panel(&mut p, &focused, 40, 16);
    let r = p.last_input_area;
    assert!(r.width >= 3 && r.height == 5, "input must be laid out");
    assert_eq!(
        p.cursor_screen_pos(true),
        Some((r.x + 2, r.y + 1)),
        "empty message caret sits at first inner text cell"
    );
    p.insert_str("fix");
    assert_eq!(
        p.cursor_screen_pos(true),
        Some((r.x + 2 + 3, r.y + 1)),
        "caret advances one cell per char"
    );
}

/// A fresh message box defaults to three text rows (not one squeezed line);
/// longer messages grow per line, scroll past `MESSAGE_MAX_ROWS`, and shrink
/// in short panels to preserve room for the Commit button and list.
#[test]
fn multiline_message_box_grows_scrolls_and_preserves_button_and_list_room() {
    let focused = ViewCx {
        focused: true,
        ..ViewCx::default()
    };

    // Compact 16-row panel still paints the default 5-row input and Commit button.
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    render_panel(&mut p, &focused, 40, 16);
    assert_eq!(p.last_input_area.height, 5);
    assert!(p.last_input_area.width >= 20);
    assert!(p.last_button_area.height > 0);

    // One-line typed message keeps the default 5-row box.
    p.insert_str("just a subject");
    render_rows(&mut p, &ViewCx::default());
    assert_eq!(p.last_input_area.height, 5);

    // Three-line message grows to 5 rows and places caret on line 3.
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    p.insert_str("subject\n\nbody");
    let rows = render_rows(&mut p, &focused);
    let input = p.last_input_area;
    assert_eq!(input.height, 5, "three lines plus the border");
    assert!(
        rows[(input.y + 1) as usize].contains("subject"),
        "{rows:#?}"
    );
    assert!(
        !rows[(input.y + 2) as usize].contains("body")
            && !rows[(input.y + 2) as usize].contains("subject")
    );
    assert!(rows[(input.y + 3) as usize].contains("body"), "{rows:#?}");
    assert_eq!(
        p.cursor_screen_pos(true),
        Some((input.x + 2 + 4, input.y + 3))
    );

    // Past MESSAGE_MAX_ROWS the box caps and scrolls to keep the caret visible.
    let mut p = long_message_panel(12);
    let rows = render_rows(&mut p, &focused);
    let input = p.last_input_area;
    assert_eq!(input.height, 2 + MESSAGE_MAX_ROWS as u16);
    let last = &rows[(input.y + input.height - 2) as usize];
    assert!(last.contains("line12"), "{rows:#?}");
    assert!(!rows.iter().any(|r| r.contains("line1 ")), "{rows:#?}");
    assert_eq!(
        p.cursor_screen_pos(true).unwrap().1,
        input.y + input.height - 2
    );

    // Short panel shrinks the input so Commit button stays visible below it.
    let mut p = long_message_panel(5);
    let rows = render_rows_in(&mut p, &focused, 16);
    let button = p.last_button_area;
    assert_eq!(
        button.height, 1,
        "the soft Commit row is one row tall: {rows:#?}"
    );
    assert!(button.y + button.height <= 16, "{button:?}");
    assert!(rows[button.y as usize].contains("Commit"), "{rows:#?}");
    assert!(p.last_input_area.y + p.last_input_area.height <= button.y);
    assert_eq!(
        button.y,
        p.last_input_area.y + p.last_input_area.height,
        "the Commit row sits flush under the message box: {rows:#?}"
    );
    let (_, caret_y) = p.cursor_screen_pos(true).unwrap();
    assert!(rows[caret_y as usize].contains("line5"), "{rows:#?}");

    // Medium panel still leaves rows for the change list.
    let mut p = long_message_panel(6);
    let rows = render_rows_in(&mut p, &focused, 20);
    assert!(
        p.last_list_area.height >= 2,
        "{:?} {rows:#?}",
        p.last_list_area
    );
    assert!(p.last_list_area.y + p.last_list_area.height <= 20);
}

/// The message box sizes itself to its message (at least three text rows by
/// default) until the user drags the divider under the Commit button, which
/// pins it within one to `MESSAGE_MAX_ROWS` rows, with the change list right
/// below the divider.
#[test]
fn message_rows_resize_and_splitter_sits_between_button_and_list() {
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    assert_eq!(p.message_rows, None, "sizes to the message until dragged");
    let _ = render_rows(&mut p, &ViewCx::default());
    assert_eq!(p.last_input_area.height, MESSAGE_DEFAULT_ROWS + 2);

    p.message_rows = Some(MESSAGE_MIN_ROWS);
    let _ = render_rows(&mut p, &ViewCx::default());
    assert_eq!(p.last_input_area.height, MESSAGE_MIN_ROWS + 2);
    assert_eq!(
        p.last_message_splitter.y,
        p.last_button_area.y + p.last_button_area.height
    );
    assert_eq!(p.last_list_area.y, p.last_message_splitter.y + 1);

    p.message_rows = Some(99);
    let _ = render_rows(&mut p, &ViewCx::default());
    assert!(
        p.max_message_rows > MESSAGE_MAX_ROWS as u16,
        "拖拽上限应大于自动增长上限：{}",
        p.max_message_rows
    );
    assert_eq!(p.last_input_area.height, p.max_message_rows + 2);

    // A longer message grows past the default while unpinned; a pinned
    // height holds even when the message needs more rows and scrolls.
    let mut long = SourceControlPanel::new();
    long.set_status(dummy_status_with_branch("main"), Vec::new());
    long.insert_str("one\ntwo\nthree\nfour");
    let _ = render_rows(&mut long, &ViewCx::default());
    assert_eq!(long.last_input_area.height, 4 + 2);
    long.message_rows = Some(2);
    let _ = render_rows(&mut long, &ViewCx::default());
    assert_eq!(long.last_input_area.height, 2 + 2);

    // Hovering the divider lifts it to the accent so the grip reads.
    let mut cx = ViewCx::default();
    let s = p.last_message_splitter;
    let plain = {
        let buf = render_panel(&mut p, &cx, 40, 30);
        buf[(s.x + 2, s.y)].fg
    };
    cx.pointer = Some((s.x + 2, s.y));
    let buf = render_panel(&mut p, &cx, 40, 30);
    assert_ne!(buf[(s.x + 2, s.y)].fg, plain, "the splitter lifts on hover");

    // 测试用自然高度也按拖拽后的行数计算，不把超过自动增长上限的高度压回 6 行。
    p.message_rows = Some(MESSAGE_MAX_ROWS as u16);
    let six_rows = p.natural_height(40, true);
    p.message_rows = Some(MESSAGE_MAX_ROWS as u16 + 3);
    assert_eq!(
        p.natural_height(40, true),
        six_rows + 3,
        "natural_height 应随拖拽高度超过 MESSAGE_MAX_ROWS"
    );
}

/// Header paints `SOURCE CONTROL` on the first inner row (not the outer
/// border), shows the cyan `U+EA68` branch codicon on boxed themes, renders
/// and hit-tests the refresh pill only inside a repo, and keeps pills clear
/// of long translated titles.
#[test]
fn header_row_title_branch_glyph_and_refresh_pill() {
    let cx = ViewCx {
        theme: crate::theme::Theme::BLACK,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let buf = render_panel(&mut p, &cx, 60, 20);
    let dump = buffer_to_string(&buf);
    assert!(
        dump.lines().nth(1).unwrap().contains("SOURCE CONTROL"),
        "first inner row must carry SOURCE CONTROL"
    );
    assert!(
        !dump.lines().next().unwrap().contains("SOURCE CONTROL"),
        "outer border must not carry the title chip"
    );

    // Branch row carries cod-source-control (U+EA68) in cyan, never U+EB14/U+EA84.
    let inner = p.last_inner;
    let branch_y = inner.y + 1;
    let glyph_x = (inner.x..inner.right())
        .find(|&x| buf[(x, branch_y)].symbol() == "\u{ea68}")
        .expect("branch row must carry U+EA68");
    assert_eq!(
        buf[(glyph_x, branch_y)].style().fg,
        Some(cx.theme.ui(Color::Rgb(0x88, 0xc0, 0xd0)))
    );
    for x in inner.x..inner.right() {
        let s = buf[(x, branch_y)].symbol();
        assert_ne!(s, "\u{eb14}", "must not carry cod-link-external");
        assert_ne!(s, "\u{ea84}", "must not carry cod-github");
    }

    // Refresh pill renders and hit-tests inside a repo, absent outside a repo.
    let btn = p.header_refresh_btn;
    assert!(btn.width > 0, "refresh pill must render inside a repo");
    let header_row: String = (0..60)
        .map(|x| buf[(x, btn.y)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert!(header_row.contains(crate::widgets::header_pill::REFRESH_GLYPH));
    assert!(p.click_header_refresh(btn.x, btn.y));
    assert!(!p.click_header_refresh(btn.x.saturating_sub(2), btn.y));

    let mut no_repo = SourceControlPanel::new();
    render_panel(&mut no_repo, &ViewCx::default(), 40, 24);
    assert_eq!(no_repo.header_refresh_btn.width, 0);

    // Translated title is never overlapped by header pills across widths.
    let title = "QUELLCODEVERWALTUNG";
    for width in 21..40u16 {
        let mut p = SourceControlPanel::new();
        p.status.in_repo = true;
        let area = Rect::new(0, 0, width, 24);
        let mut buf = Buffer::empty(area);
        crate::i18n::with_test_catalog(&format!(r#"{{"SOURCE CONTROL": "{title}"}}"#), || {
            p.draw(&ViewCx::default(), area, &mut buf);
        });
        let inner = p.last_inner;
        let header: String = (inner.x..inner.right())
            .map(|x| buf[(x, inner.y)].symbol())
            .collect();
        assert!(
            header.contains(title),
            "width {width}: header pills painted over the title: {header:?}"
        );
        for pill in [p.header_refresh_btn, p.header_more_btn] {
            assert!(
                pill.width == 0 || pill.x > inner.x + title.len() as u16,
                "width {width}: pill {pill:?} overlaps the title"
            );
        }
    }
}

/// On boxed themes the Commit button is a 3-row rounded-corner block paired
/// with a separate split-caret target 1 cell to its right with distinct
/// click hit-testing.
#[test]
fn commit_button_layout_rounded_corners_and_split_caret() {
    let cx = ViewCx {
        theme: crate::theme::Theme::BLACK,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let buf = render_panel(&mut p, &cx, 60, 20);
    let b = p.last_button_area;
    assert_eq!(b.height, 3, "Commit button must be 3 rows tall");
    assert!(b.width >= 20, "Commit button must be near-full-width");

    assert_eq!(buf[(b.x, b.y)].symbol(), "╭");
    assert_eq!(buf[(b.right() - 1, b.y)].symbol(), "╮");
    assert_eq!(buf[(b.x, b.bottom() - 1)].symbol(), "╰");
    assert_eq!(buf[(b.right() - 1, b.bottom() - 1)].symbol(), "╯");

    let c = p.last_commit_caret_area;
    assert!(c.width > 0, "split caret must paint alongside Commit");
    assert_eq!(c.x, b.x + b.width + 1, "1-cell gap before split caret");
    let caret_mid = (c.x + c.width / 2, c.y + 1);
    assert!(!p.click_button(caret_mid.0, caret_mid.1));
    assert!(p.click_commit_caret(caret_mid.0, caret_mid.1));
}

/// `CommitMenuItem` labels inline the default branch where needed and every
/// item maps to its verified Nerd Fonts codicon glyph.
#[test]
fn commit_menu_items_labels_and_codicons() {
    for (item, branch, label, icon) in [
        (
            CommitMenuItem::CommitAndPush,
            "anything",
            "Commit & Push",
            '\u{eac3}',
        ),
        (CommitMenuItem::Push, "anything", "Push", '\u{eaa1}'),
        (
            CommitMenuItem::ViewStagedDiff,
            "anything",
            "View Staged Changes",
            '\u{eae1}',
        ),
        (
            CommitMenuItem::ViewPreviousCommitDiff,
            "anything",
            "View Changes vs previous",
            '\u{eafd}',
        ),
        (
            CommitMenuItem::ViewDefaultBranchDiff,
            "trunk",
            "View Changes vs trunk",
            '\u{eafd}',
        ),
    ] {
        assert_eq!(item.label(branch), label);
        assert_eq!(item.icon(), icon);
    }
}

/// Croft Loch renders the commit box as a raised hairline well (rim at rest,
/// accent when focused, no line-box glyphs) and fits "Message" plus the
/// longest whole key hint across every sidebar width.
#[test]
fn croft_loch_commit_field_and_placeholder_tiers() {
    let t = crate::theme::tones(crate::theme::Theme::LOCH).unwrap();
    let mut cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let buf = render_panel(&mut p, &cx, 40, 30);
    let r = p.last_input_area;
    assert_eq!(r.height, 5);
    assert_eq!(buf[(r.x + 3, r.y)].symbol(), "\u{2581}", "top edge");
    assert_eq!(buf[(r.x + 3, r.y)].fg, t.rim(), "the rim at rest");
    assert_eq!(buf[(r.x, r.y + 1)].symbol(), "\u{2595}", "left edge");
    assert_eq!(buf[(r.right() - 1, r.y + 1)].symbol(), "\u{258f}");
    assert_eq!(buf[(r.x + 3, r.bottom() - 1)].symbol(), "\u{2594}");
    assert_eq!(buf[(r.x + 3, r.y + 1)].bg, t.raised(), "a raised well");
    let row: String = (r.x..r.right())
        .map(|x| buf[(x, r.y + 1)].symbol())
        .collect();
    assert!(
        row.contains("Message") && row.contains("\u{23ce} newline"),
        "{row:?}"
    );
    assert_eq!(buf[(r.x + 2, r.y + 1)].fg, t.muted());
    let hint_x = r.x + row.chars().position(|c| c == '\u{23ce}').unwrap() as u16;
    assert_eq!(buf[(hint_x, r.y + 1)].fg, t.faint(), "the hint is faint");
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            assert!(
                !"\u{256d}\u{256e}\u{2570}\u{256f}\u{2500}\u{2502}".contains(buf[(x, y)].symbol()),
                "a line-box glyph at ({x},{y})"
            );
        }
    }
    cx.focused = true;
    let buf = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(buf[(r.x + 3, r.y)].fg, t.accent(), "the accent with focus");
    assert_eq!(p.cursor_screen_pos(true), Some((r.x + 2, r.y + 1)));

    // Width sweep: every placeholder tier renders whole with a 3-cell gap.
    // Enter 不再提交消息（只换行），提示也去掉旧的 Enter commit 文案。
    let hints = ["\u{23ce} newline", "\u{23ce} line"];
    let mut seen = [false; 3];
    let unfocused = ViewCx {
        theme: crate::theme::Theme::LOCH,
        ..ViewCx::default()
    };
    for width in 16u16..=64 {
        let mut p = SourceControlPanel::new();
        p.set_status(dummy_status_with_branch("main"), Vec::new());
        let buf = render_panel(&mut p, &unfocused, width, 30);
        let r = p.last_input_area;
        let text: String = (r.x + 2..r.right() - 2)
            .map(|x| buf[(x, r.y + 1)].symbol())
            .collect();
        let rest = text
            .strip_prefix("Message")
            .unwrap_or_else(|| panic!("\"Message\" whole at width {width}: {text:?}"));
        let hint = rest.trim_start();
        match hints.iter().position(|h| *h == hint) {
            Some(i) => {
                seen[i] = true;
                assert!(
                    rest.len() - hint.len() >= 3,
                    "hint stands clear at width {width}: {text:?}"
                );
            }
            None => {
                assert!(hint.is_empty(), "a cut hint at width {width}: {text:?}");
                seen[2] = true;
            }
        }
        if width == 30 {
            assert!(
                text.contains("\u{23ce} newline"),
                "30-col sidebar: {text:?}"
            );
        }
    }
    assert!(seen.iter().all(|s| *s), "every tier is exercised: {seen:?}");
}

/// Croft Loch draws both the split Commit button (on chrome) and the empty-state
/// Initialize Repository button (on the raised card) as one-row half-block-capped
/// teal pills whose face lifts on hover. The Commit row is flush under the
/// message box and above the divider (one row, no blank rows around it), while
/// the Initialize button keeps its 3-row click target on the card.
#[test]
fn croft_loch_split_commit_and_initialize_pills() {
    let t = crate::theme::tones(crate::theme::Theme::LOCH).unwrap();
    let teal = crate::gradient::rgb_color(crate::gradient::PRIMARY_BTN_BG);

    let mut cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let buf = render_panel(&mut p, &cx, 40, 30);
    let (m, c) = (p.last_button_area, p.last_commit_caret_area);
    assert_eq!((m.height, c.x), (1, m.x + m.width + 1));
    let face_y = m.y;
    assert_eq!(
        m.y,
        p.last_input_area.y + p.last_input_area.height,
        "the Commit row sits flush under the message box"
    );
    assert_eq!(
        p.last_message_splitter.y,
        m.y + 1,
        "the divider sits flush under the Commit row"
    );
    assert_eq!(
        (
            buf[(m.x, face_y)].symbol(),
            buf[(m.x, face_y)].fg,
            buf[(m.x, face_y)].bg
        ),
        ("\u{2590}", teal, t.chrome())
    );
    assert_eq!(
        (
            buf[(c.right() - 1, face_y)].symbol(),
            buf[(c.right() - 1, face_y)].fg,
            buf[(c.right() - 1, face_y)].bg
        ),
        ("\u{258c}", teal, t.chrome())
    );
    for x in m.x + 1..c.right() - 1 {
        assert_eq!(buf[(x, face_y)].bg, teal, "face at {x}");
    }
    assert_eq!(buf[(m.right(), face_y)].symbol(), "\u{258f}");
    assert_ne!(buf[(m.right(), face_y)].fg, teal, "darker seam");
    let label: String = (m.x..m.right())
        .map(|x| buf[(x, face_y)].symbol())
        .collect();
    assert!(label.contains("Commit"), "{label:?}");
    assert_eq!(
        buf[(c.x, face_y)].symbol(),
        crate::widgets::surface::CHEVRON_UNFOLDED.to_string()
    );

    cx.pointer = Some((m.x + 1, m.y));
    let buf = render_panel(&mut p, &cx, 40, 30);
    assert_ne!(buf[(m.x + 1, face_y)].bg, teal, "hovered half lifts");
    assert_eq!(buf[(c.x + 1, face_y)].bg, teal, "other half stays");
    assert_eq!(
        buf[(m.x + 1, m.y - 1)].bg,
        t.chrome(),
        "only face lifts, not the input box edge above it"
    );

    cx.pointer = Some((c.x + 1, c.bottom() - 1));
    let buf = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(buf[(m.x + 1, face_y)].bg, teal);
    assert_ne!(buf[(c.x, face_y)].bg, teal, "caret half lifts");
    assert_eq!(buf[(m.right(), face_y)].bg, buf[(c.x, face_y)].bg);

    // Empty-state Initialize Repository pill on the raised card.
    cx.pointer = None;
    let mut init = SourceControlPanel::new();
    let buf = render_panel(&mut init, &cx, 40, 40);
    let b = init.last_init_repo_button_area;
    assert_eq!(b.height, 3);
    let face_y = b.y + 1;
    assert_eq!(buf[(b.x, face_y)].symbol(), "\u{2590}");
    assert_eq!(buf[(b.x, face_y)].bg, t.raised());
    assert_eq!(buf[(b.right() - 1, face_y)].symbol(), "\u{258c}");
    assert_eq!(buf[(b.x + 1, face_y)].bg, teal);
    let label: String = (b.x..b.right())
        .map(|x| buf[(x, face_y)].symbol())
        .collect();
    assert!(label.contains("Initialize"), "{label:?}");
    for y in [b.y, b.bottom() - 1] {
        for x in b.x..b.right() {
            assert_eq!(buf[(x, y)].symbol(), " ");
            assert_eq!(buf[(x, y)].bg, t.raised());
        }
    }
    assert!(init.click_init_repo_button(b.x, b.y));
    cx.pointer = Some((b.x + 2, b.bottom() - 1));
    let buf = render_panel(&mut init, &cx, 40, 40);
    assert_ne!(buf[(b.x + 1, face_y)].bg, teal, "face lifts on hover");
    assert_eq!(buf[(b.x + 1, b.y)].bg, t.raised(), "only the face lifts");
}

/// Croft Loch renders change rows filename-first with muted parent folder,
/// accent bar and band on selection, a hairline above the list, muted branch
/// glyph, and repository rows staying on the sidebar chrome.
#[test]
fn croft_loch_change_list_and_repository_rows() {
    use crate::widgets::surface::ROW_BAR;

    let t = crate::theme::tones(crate::theme::Theme::LOCH).unwrap();
    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        focused: true,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("src/deep/a.py", ChangeKind::Modified),
            change("b.py", ChangeKind::Modified),
        ],
    );
    assert!(p.focus_list());
    let buf = render_panel(&mut p, &cx, 40, 30);
    let rows: Vec<String> = (0..30)
        .map(|y| (0..40).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    let y = rows
        .iter()
        .position(|r| r.contains("a.py src/deep"))
        .expect("the name, then its folder") as u16;
    let byte_x = rows[y as usize].find("a.py").unwrap();
    let x = rows[y as usize][..byte_x].chars().count() as u16;
    assert_eq!(buf[(x, y)].fg, t.text());
    assert_eq!(buf[(x + 5, y)].fg, t.muted(), "the folder is muted");

    let selected = p.selected_change.expect("a row is selected");
    let sel_y = rows
        .iter()
        .position(|r| r.contains(if selected == 0 { "a.py" } else { "b.py" }))
        .unwrap() as u16;
    assert_eq!(buf[(0, sel_y)].symbol(), ROW_BAR);
    assert_eq!(buf[(3, sel_y)].bg, t.band_on(t.chrome));

    let list = p.last_list_area;
    assert_eq!(buf[(list.x + 2, list.y - 1)].symbol(), "\u{2581}");
    assert_eq!(buf[(list.x + 2, list.y - 1)].fg, t.hairline());

    let branch_y = p.last_inner.y + 1;
    let glyph = (0..40)
        .find(|&x| buf[(x, branch_y)].symbol() == "\u{ea68}")
        .unwrap();
    assert_eq!(buf[(glyph, branch_y)].fg, t.muted(), "a muted branch glyph");

    // REPOSITORIES rows stay on the chrome background.
    let mut repos = SourceControlPanel::new();
    repos.status = dummy_status_with_branch("trunk");
    repos.repositories = ["gitb", "gitc"]
        .iter()
        .enumerate()
        .map(|(i, label)| RepoRow {
            label: String::from(*label),
            branch: Some(String::from("trunk")),
            changes: 0,
            active: i == 0,
            workspace_root: std::path::PathBuf::from(format!("/w/{label}")),
        })
        .collect();
    let area = Rect::new(0, 0, 34, 20);
    let mut buf = Buffer::empty(area);
    buf.set_style(area, Style::default().bg(t.chrome()));
    repos.draw(
        &ViewCx {
            theme: crate::theme::Theme::LOCH,
            ..ViewCx::default()
        },
        area,
        &mut buf,
    );
    let rect = repos.repo_row_areas[1].0;
    for x in rect.left()..rect.right() {
        assert_eq!(buf[(x, rect.y)].bg, t.chrome(), "({x},{})", rect.y);
    }
    let active = repos.repo_row_areas[0].0;
    assert_eq!(buf[(active.x + 2, active.y)].fg, t.text());
}

/// Outside a git repo the panel hides input/button/list, renders the
/// empty-state card with `●` illustration (never `U+EAA1`), word-wraps its
/// description and keeps a visible Initialize label at narrow widths, and
/// hit-tests clicks strictly inside the Initialize button rect.
#[test]
fn empty_state_card_layout_wrapping_illustration_and_init_hit_test() {
    let mut p = SourceControlPanel::new();
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 30);
    assert_eq!(p.last_input_area, Rect::default());
    assert_eq!(p.last_button_area, Rect::default());
    assert_eq!(p.last_list_area, Rect::default());

    let dump = buffer_to_string(&buf);
    for expected in [
        "No repository detected",
        "Initialize Repository",
        "Open a folder under Git",
        "tracking changes",
    ] {
        assert!(dump.contains(expected), "missing {expected:?}:\n{dump}");
    }
    assert!(!dump.contains("Open Folder") && !dump.contains("Learn more about Git"));
    assert!(
        !dump.contains('\u{eaa1}'),
        "must not carry U+EAA1 (cod-arrow-up)"
    );
    assert!(
        dump.contains('\u{25cf}'),
        "rich illustration paints ● nodes"
    );

    let btn = p.last_init_repo_button_area;
    assert!(btn.width > 0 && btn.height > 0);
    assert!(p.click_init_repo_button(btn.x + btn.width / 2, btn.y + 1));
    assert!(!p.click_init_repo_button(btn.right(), btn.y + 1));
    assert!(!p.click_init_repo_button(btn.x + 1, btn.bottom()));

    // Narrow 30x40 panel: button keeps an alphabetic label and description wraps whole words.
    let mut narrow = SourceControlPanel::new();
    let buf = render_panel(&mut narrow, &ViewCx::default(), 30, 40);
    let btn = narrow.last_init_repo_button_area;
    assert!(btn.width > 0 && btn.height > 0);
    let label_y = btn.y + btn.height / 2;
    let row: String = (btn.x..btn.right())
        .map(|x| buf[(x, label_y)].symbol())
        .collect();
    assert!(
        row.trim().chars().any(|c| c.is_alphabetic()),
        "narrow init button must carry a visible label, got {row:?}"
    );
    let dump = buffer_to_string(&buf);
    assert!(
        !dump.contains("Open a folder under G\n") && !dump.contains("repository to start t\n"),
        "description must not hard-truncate mid-word:\n{dump}"
    );
}

/// #1227: when subfolder repos exist above a non-repo workspace, the empty
/// state lists one Open button per repo instead of Initialize, clears stale
/// buttons once `nested_repos` empties, and never shows them inside a repo.
#[test]
fn empty_state_subfolder_repos_offer_open_buttons_instead_of_initialize() {
    let mut p = SourceControlPanel::new();
    p.nested_repos = vec![(String::from("sub/"), std::path::PathBuf::from("/w/sub"))];
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 30);
    let dump = buffer_to_string(&buf);
    assert!(dump.contains("Repositories found in subfolders"), "{dump}");
    assert!(dump.contains("Open sub/"), "{dump}");
    assert!(!dump.contains("Initialize") && !dump.contains("No repository detected"));
    assert_eq!(p.last_init_repo_button_area, Rect::default());
    assert_eq!(p.nested_repo_button_areas.len(), 1);
    let (btn, _) = p.nested_repo_button_areas[0].clone();
    assert_eq!(
        p.click_nested_repo(btn.x + 1, btn.y + 1),
        Some(std::path::PathBuf::from("/w/sub"))
    );
    assert_eq!(p.click_nested_repo(btn.x + 1, btn.y + btn.height), None);

    // Multiple subfolder repos each get their own Open button.
    p.nested_repos = vec![
        (String::from("api/"), std::path::PathBuf::from("/w/api")),
        (String::from("web/"), std::path::PathBuf::from("/w/web")),
    ];
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 40);
    let dump = buffer_to_string(&buf);
    assert!(dump.contains("Open api/") && dump.contains("Open web/"));
    let paths: Vec<_> = p
        .nested_repo_button_areas
        .iter()
        .map(|(_, path)| path.clone())
        .collect();
    assert_eq!(
        paths,
        [
            std::path::PathBuf::from("/w/api"),
            std::path::PathBuf::from("/w/web")
        ]
    );

    // Clearing nested_repos restores Initialize and clears stale hit rects.
    p.nested_repos.clear();
    render_panel(&mut p, &ViewCx::default(), 60, 30);
    assert!(p.last_init_repo_button_area.width > 0);
    assert!(p.nested_repo_button_areas.is_empty());
    assert_eq!(p.click_nested_repo(btn.x + 1, btn.y + 1), None);

    // Inside a repo, subfolder open buttons never render.
    let mut in_repo = SourceControlPanel::new();
    in_repo.status = GitStatus {
        in_repo: true,
        ..GitStatus::default()
    };
    in_repo.nested_repos = vec![(String::from("sub/"), std::path::PathBuf::from("/w/sub"))];
    let buf = render_panel(&mut in_repo, &ViewCx::default(), 60, 30);
    assert!(in_repo.nested_repo_button_areas.is_empty());
    assert!(!buffer_to_string(&buf).contains("Open sub/"));
}

/// `changes_count` tracks total entries, `list_layout` orders Conflicts →
/// Staged → Changes → Untracked, and section headers render count pill,
/// chevron, and green `+N` / red `-M` diffstat totals.
#[test]
fn change_list_section_ordering_headers_and_diffstats() {
    let mut p = SourceControlPanel::new();
    assert_eq!(p.changes_count(), 0);
    p.entries = vec![
        change("u.txt", ChangeKind::Untracked),
        change("m.txt", ChangeKind::Modified),
        change("s.txt", ChangeKind::StagedAdded),
        change("c.txt", ChangeKind::Conflicted),
    ];
    assert_eq!(p.changes_count(), 4);
    let lines = p.list_layout();
    assert!(matches!(
        lines[0],
        ListLine::Header(ChangeSection::Conflicts)
    ));
    assert!(matches!(lines[2], ListLine::Header(ChangeSection::Staged)));
    assert!(matches!(lines[4], ListLine::Header(ChangeSection::Changes)));
    assert!(matches!(
        lines[6],
        ListLine::Header(ChangeSection::Untracked)
    ));

    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            ChangeEntry {
                path: "a.py".into(),
                old_path: None,
                kind: ChangeKind::Modified,
                additions: 12,
                deletions: 3,
            },
            ChangeEntry {
                path: "b.py".into(),
                old_path: None,
                kind: ChangeKind::Modified,
                additions: 5,
                deletions: 7,
            },
            change("c.py", ChangeKind::Modified),
        ],
    );
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 40);
    let dump = buffer_to_string(&buf);
    assert!(dump.contains("CHANGES"), "section header missing:\n{dump}");
    assert!(dump.contains('3'), "count badge 3 missing:\n{dump}");
    assert!(
        dump.contains('▾')
            || dump.contains('▿')
            || dump.contains(crate::widgets::surface::CHEVRON_UNFOLDED),
        "down chevron missing:\n{dump}"
    );
    assert!(dump.contains("+17") && dump.contains("-10"), "{dump}");

    let (mut plus_green, mut minus_red) = (false, false);
    for y in 0..40 {
        for x in 0..60 {
            let cell = &buf[(x, y)];
            let Some(Color::Rgb(r, g, b)) = cell.style().fg else {
                continue;
            };
            if cell.symbol() == "+" && g > r && g > b {
                plus_green = true;
            }
            if cell.symbol() == "-" && r > g && r > b {
                minus_red = true;
            }
        }
    }
    assert!(plus_green, "'+' glyph must be green");
    assert!(minus_red, "'-' glyph must be red");
}

/// Unselected change rows avoid the darker-than-panel tint, lift under the
/// pointer on Croft Dark, and gain a visible background highlight when clicked.
#[test]
fn change_row_tints_hover_lift_and_click_selection_highlight() {
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("a.py", ChangeKind::Modified),
            change("b.py", ChangeKind::Modified),
        ],
    );
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 30);
    let bad = Color::Rgb(0x16, 0x1b, 0x25);
    for y in 0..30 {
        for x in 0..60 {
            assert_ne!(
                buf[(x, y)].style().bg,
                Some(bad),
                "no cell may carry darker-than-panel bg at ({x},{y})"
            );
        }
    }

    // Hovering an unselected row on DARK_BLUE lifts it.
    let mut cx = ViewCx {
        theme: crate::theme::Theme::DARK_BLUE,
        ..ViewCx::default()
    };
    render_panel(&mut p, &cx, 40, 24);
    let hover_y = p.last_list_area.y + 2;
    cx.pointer = Some((p.last_list_area.x, hover_y));
    let buf = render_panel(&mut p, &cx, 40, 24);
    assert_eq!(
        buf[(p.last_list_area.x, hover_y)].bg,
        Color::Rgb(0x2b, 0x31, 0x42),
        "hovered unselected row wears Croft Dark hover lift"
    );

    // Clicking a row selects it with a visible non-Reset bg highlight.
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 30);
    let target_y = find_row_y(&buf, |r| r.contains("b.py"));
    p.select_change_at(target_y);
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 30);
    let has_bg =
        (0..60).any(|x| matches!(buf[(x, target_y)].style().bg, Some(bg) if bg != Color::Reset));
    assert!(
        has_bg,
        "clicked entry row must carry a visible bg highlight"
    );
}

/// Rendering the panel across every small width and height (`1..40` × `1..30`)
/// never panics.
#[test]
fn rendering_at_narrow_widths_does_not_panic() {
    for width in 1u16..40 {
        for height in 1u16..30 {
            let mut p = SourceControlPanel::new();
            p.set_status(
                dummy_status_with_branch("main"),
                vec![
                    change("a.py", ChangeKind::Modified),
                    change(".idea/", ChangeKind::Untracked),
                ],
            );
            render_panel(&mut p, &ViewCx::default(), width, height);
        }
    }
}

/// Action icons stay hidden on unselected rows and at narrow widths, paint
/// discard + stage on a selected unstaged row, and paint only unstage on a
/// selected staged row.
#[test]
fn row_action_icons_render_by_selection_state_and_hide_when_narrow() {
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("ch.py", ChangeKind::Modified),
            change("s.py", ChangeKind::StagedModified),
        ],
    );
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 24);
    assert!(
        p.last_row_actions.is_none(),
        "no selection ⇒ no action icons"
    );
    assert!(!buffer_to_string(&buf).contains(DISCARD_GLYPH));

    // Select unstaged row: discard and stage icons render before badge.
    let unstaged_y = find_row_y(&buf, |r| r.contains("ch.py"));
    p.select_change_at(unstaged_y);
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 24);
    let actions = p
        .last_row_actions
        .expect("selected unstaged row records action hit rects");
    assert_eq!(actions.entry_idx, 0);
    assert_eq!(
        buf[(actions.discard.x, actions.discard.y)].symbol(),
        DISCARD_GLYPH.to_string()
    );
    assert_eq!(
        buf[(actions.stage.x, actions.stage.y)].symbol(),
        STAGE_GLYPH.to_string()
    );
    assert!(actions.discard.x < actions.stage.x);

    // Select staged row: only unstage action renders.
    let staged_y = find_row_y(&buf, |r| r.contains("s.py"));
    p.select_change_at(staged_y);
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 24);
    let actions = p
        .last_row_actions
        .expect("selected staged row exposes unstage action");
    assert!(actions.unstage.width > 0);
    assert_eq!(actions.stage, Rect::default());
    assert_eq!(actions.discard, Rect::default());
    assert_eq!(
        buf[(actions.unstage.x, actions.unstage.y)].symbol(),
        UNSTAGE_GLYPH.to_string()
    );

    // Narrow panel suppresses action icons rather than clobbering the path.
    let mut narrow = SourceControlPanel::new();
    narrow.set_status(
        dummy_status_with_branch("main"),
        vec![change("a.py", ChangeKind::Modified)],
    );
    narrow.selected_change = Some(0);
    render_panel(&mut narrow, &ViewCx::default(), 10, 60);
    assert!(
        narrow.last_row_actions.is_none(),
        "narrow rows must skip action icons rather than overlap the path"
    );
}

/// Discard, stage, and unstage click hit-tests return the entry index only
/// for coordinates inside their own recorded cell.
#[test]
fn row_action_click_hit_testing() {
    let mut p = SourceControlPanel::new();
    p.last_row_actions = Some(RowActionAreas {
        entry_idx: 7,
        discard: Rect::new(10, 5, 1, 1),
        stage: Rect::new(12, 5, 1, 1),
        unstage: Rect::default(),
    });
    assert_eq!(p.click_discard_action(10, 5), Some(7));
    assert_eq!(p.click_discard_action(12, 5), None);
    assert_eq!(p.click_discard_action(11, 5), None);
    assert_eq!(p.click_discard_action(10, 6), None);

    assert_eq!(p.click_stage_action(12, 5), Some(7));
    assert_eq!(p.click_stage_action(10, 5), None);
    assert_eq!(p.click_stage_action(13, 5), None);

    p.last_row_actions = Some(RowActionAreas {
        entry_idx: 4,
        discard: Rect::default(),
        stage: Rect::default(),
        unstage: Rect::new(12, 5, 1, 1),
    });
    assert_eq!(p.click_unstage_action(12, 5), Some(4));
    assert_eq!(p.click_unstage_action(11, 5), None);
    assert_eq!(p.click_unstage_action(12, 6), None);
}

/// `select_all_changes` selects every row, secondary multi-selected rows
/// render a visible background highlight, and a plain click resets
/// multi-selection to that single row.
#[test]
fn multi_selection_select_all_highlight_and_single_click_reset() {
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("a.rs", ChangeKind::Modified),
            change("b.rs", ChangeKind::Modified),
            change("c.rs", ChangeKind::Untracked),
        ],
    );
    assert_eq!(p.select_all_changes(), 3);
    assert_eq!(p.multi_selection, [0, 1, 2].into_iter().collect());

    p.selected_change = Some(0);
    let buf = render_panel(&mut p, &ViewCx::default(), 60, 24);
    let row_b_y = find_row_y(&buf, |r| r.contains("b.rs"));
    let secondary_has_bg =
        (0..60).any(|x| matches!(buf[(x, row_b_y)].style().bg, Some(bg) if bg != Color::Reset));
    assert!(
        secondary_has_bg,
        "secondary multi-selected rows must paint a visible row bg"
    );

    p.select_change_at(row_b_y);
    assert_eq!(
        p.multi_selection.len(),
        1,
        "single click narrows to one row"
    );
}

/// #871: Up/Down walk the rows as drawn (Staged, Changes, Untracked,
/// not `entries` order) and keep the selection in view; Up from the
/// first row reports the end so the App hands back the message box.
#[test]
fn arrows_walk_the_change_list_in_drawn_order_and_keep_it_in_view() {
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("new.txt", ChangeKind::Untracked),
            change("edit.txt", ChangeKind::Modified),
            change("added.txt", ChangeKind::StagedAdded),
        ],
    );
    p.last_input_area = Rect::new(0, 0, 20, 3);
    p.last_list_area = Rect::new(0, 10, 20, 2);
    assert!(p.cursor_screen_pos(true).is_some());
    assert!(p.focus_list());
    assert!(
        p.cursor_screen_pos(true).is_none(),
        "the list hides the caret"
    );
    assert_eq!(p.selected_change, Some(2), "the staged row is drawn first");
    let mut walked = Vec::new();
    for _ in 0..3 {
        assert!(p.move_selection(false));
        walked.push((p.selected_change, p.scroll));
    }
    // Six lines (a header above each row) in a two-row viewport.
    assert_eq!(walked, [(Some(1), 2), (Some(0), 4), (Some(0), 4)]);
    assert!(p.move_selection(true) && p.move_selection(true));
    assert_eq!((p.selected_change, p.scroll), (Some(2), 0));
    assert!(!p.move_selection(true), "Up from the first row leaves");
}

/// #871: refreshing the change list tracks both `selected_change` (preserving
/// section on partially staged files) and `multi_selection` across re-orders,
/// dropping vanished files and returning keys to `Message` when empty.
#[test]
fn refresh_preserves_selection_and_multi_selection_across_reorders() {
    let mut p = SourceControlPanel::new();
    let main = || dummy_status_with_branch("main");
    p.set_status(
        main(),
        vec![
            change("seed.txt", ChangeKind::Modified),
            change("scratch.txt", ChangeKind::Untracked),
            change("gone.txt", ChangeKind::Untracked),
        ],
    );
    p.selected_change = Some(1);
    p.multi_selection = [1, 2].into_iter().collect();
    p.keys = KeyStop::List;
    p.set_status(
        main(),
        vec![
            change("scratch.txt", ChangeKind::StagedAdded),
            change("seed.txt", ChangeKind::Modified),
        ],
    );
    assert_eq!(p.selected_change, Some(0));
    assert_eq!(p.multi_selection, [0].into_iter().collect());

    // A partly staged file stays on the row in the same section.
    let rows = vec![
        change("seed.txt", ChangeKind::StagedModified),
        change("seed.txt", ChangeKind::Modified),
    ];
    p.set_status(main(), rows.clone());
    p.selected_change = Some(1);
    let mut shifted = vec![change("a", ChangeKind::Untracked)];
    shifted.extend(rows);
    p.set_status(main(), shifted);
    assert_eq!(p.selected_change, Some(2));

    p.set_status(main(), Vec::new());
    assert_eq!(
        p.keys,
        KeyStop::Message,
        "an empty list gives the keyboard back"
    );
}

/// #871: the REPOSITORIES overview renders rows, maps clicks to workspace
/// roots, and clamps keyboard navigation to the rows actually drawn in a
/// short panel.
#[test]
fn repositories_overview_renders_clicks_and_bounds_keyboard_navigation() {
    let mut p = SourceControlPanel::new();
    p.status = dummy_status_with_branch("trunk");
    p.repositories = vec![
        RepoRow {
            label: String::from("gitb"),
            branch: Some(String::from("trunk")),
            changes: 1,
            active: true,
            workspace_root: std::path::PathBuf::from("/w/gitb"),
        },
        RepoRow {
            label: String::from("gitc"),
            branch: Some(String::from("dev")),
            changes: 1,
            active: false,
            workspace_root: std::path::PathBuf::from("/w/gitc"),
        },
    ];
    let buf = render_panel(&mut p, &ViewCx::default(), 34, 20);
    let dump = buffer_to_string(&buf);
    assert!(dump.contains("REPOSITORIES"), "{dump}");
    assert!(dump.contains("gitb") && dump.contains("gitc"), "{dump}");
    let (rect, root) = p.repo_row_areas[1].clone();
    assert_eq!(root, std::path::PathBuf::from("/w/gitc"));
    assert_eq!(
        p.click_repository(rect.x + 2, rect.y),
        Some(std::path::PathBuf::from("/w/gitc"))
    );
    assert_eq!(p.click_repository(rect.x + 2, rect.y + 10), None);

    // Short panel draws fewer than 4 rows: keyboard clamps to drawn rows.
    let mut short = SourceControlPanel::new();
    short.status = dummy_status_with_branch("trunk");
    short.status_known = true;
    short.repositories = ["a", "b", "c", "d"]
        .iter()
        .enumerate()
        .map(|(i, label)| RepoRow {
            label: String::from(*label),
            branch: Some(String::from("trunk")),
            changes: 0,
            active: i == 3,
            workspace_root: std::path::PathBuf::from(format!("/w/{label}")),
        })
        .collect();
    render_panel(&mut short, &ViewCx::default(), 34, 6);
    let drawn = short.repo_row_areas.len();
    assert!(drawn > 0 && drawn < 4, "{drawn} of 4 rows drawn");
    short.focus_repositories();
    assert_eq!(short.repo_cursor, drawn - 1, "the shown row is not drawn");
    short.move_repo_cursor(isize::MAX);
    assert_eq!(short.repo_cursor, drawn - 1);
    assert_eq!(
        short.repo_under_cursor().map(|r| r.label.as_str()),
        Some(["a", "b", "c"][drawn - 1])
    );
}

/// Folding a change-list section keeps its header (count and diffstat with
/// the folded chevron) while its rows leave the layout; every section can
/// fold at once without losing the list's keys, and unfolding restores the
/// drawn order. A refresh preserves the folds.
#[test]
fn change_sections_fold_by_header_and_restore_order() {
    use crate::widgets::surface::chevron;

    let t = crate::theme::tones(crate::theme::Theme::LOCH).unwrap();
    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    let mut edit = change("edit.txt", ChangeKind::Modified);
    edit.additions = 5;
    edit.deletions = 2;
    let entries = || {
        vec![
            change("new.txt", ChangeKind::Untracked),
            edit.clone(),
            change("added.txt", ChangeKind::StagedAdded),
            change("both.txt", ChangeKind::Deleted),
        ]
    };
    p.set_status(dummy_status_with_branch("main"), entries());
    let buf = render_panel(&mut p, &cx, 40, 30);
    let staged_y = find_row_y(&buf, |r| r.contains("STAGED CHANGES"));
    let changes_y = find_row_y(&buf, |r| r.contains("CHANGES") && !r.contains("STAGED"));
    let untracked_y = find_row_y(&buf, |r| r.contains("UNTRACKED"));
    assert_eq!(p.section_header_at_y(staged_y), Some(ChangeSection::Staged));
    assert_eq!(
        p.section_header_at_y(changes_y),
        Some(ChangeSection::Changes)
    );
    assert_eq!(
        p.section_header_at_y(untracked_y),
        Some(ChangeSection::Untracked)
    );
    assert_eq!(
        p.section_header_at_y(changes_y + 1),
        None,
        "an entry row is not a header"
    );
    assert_eq!(p.section_header_at_y(0), None, "outside the list area");
    assert!(p.entry_at_y(changes_y + 1).is_some());
    assert_eq!(p.entry_at_y(changes_y), None);
    let open_height = p.natural_height(40, true);
    assert_eq!(p.list_layout().len(), 7, "3 headers and 4 entries");

    // Fold CHANGES: its two rows disappear, the header keeps count and diffstat
    // and draws the folded chevron.
    p.toggle_section(ChangeSection::Changes);
    assert!(p.section_collapsed(ChangeSection::Changes));
    assert!(!p.entry_visible(1));
    assert!(!p.entry_visible(3));
    assert_eq!(p.list_layout().len(), 5);
    assert_eq!(p.natural_height(40, true), open_height - 2);
    let buf = render_panel(&mut p, &cx, 40, 30);
    let list = p.last_list_area;
    assert_eq!(
        p.section_header_at_y(list.y + list.height - 1),
        Some(ChangeSection::Changes),
        "the folded CHANGES header pins to the bottom of the list"
    );
    assert_eq!(
        p.section_header_at_y(list.y),
        Some(ChangeSection::Staged),
        "the open STAGED section keeps the list top"
    );
    assert_eq!(
        p.entry_at_y(list.y + list.height - 1),
        None,
        "a pinned folded header is not an entry row"
    );
    assert!(p.entry_at_y(list.y + 1).is_some());
    let text = buffer_to_string(&buf);
    assert!(!text.contains("edit.txt"), "{text}");
    assert!(!text.contains("both.txt"), "{text}");
    let changes_y = find_row_y(&buf, |r| r.contains("CHANGES") && !r.contains("STAGED"));
    let row: String = (buf.area.x..buf.area.right())
        .map(|x| buf[(x, changes_y)].symbol())
        .collect();
    assert!(
        row.contains(&chevron(cx.theme, false).to_string()),
        "{row:?}"
    );
    assert!(row.contains("CHANGES"), "{row:?}");
    assert!(row.contains('2'), "count stays: {row:?}");
    assert!(
        row.contains("+5") && row.contains("-2"),
        "diffstat stays: {row:?}"
    );

    // Hovering the header lifts it (the surfaces theme's row hover).
    let hover_x = p.last_list_area.x + 2;
    let plain_bg = buf[(hover_x, changes_y)].bg;
    let plain_fg = buf[(hover_x, changes_y)].fg;
    let mut hover = cx;
    hover.pointer = Some((hover_x, changes_y));
    let hbuf = render_panel(&mut p, &hover, 40, 30);
    assert_ne!(hbuf[(hover_x, changes_y)].bg, plain_bg);
    assert_ne!(hbuf[(hover_x, changes_y)].fg, plain_fg);
    assert_eq!(hbuf[(hover_x, changes_y)].bg, t.hover_on(t.chrome));

    // A refresh to the same change set keeps the fold.
    p.set_status(dummy_status_with_branch("main"), entries());
    assert!(p.section_collapsed(ChangeSection::Changes));

    // Fold everything: headers remain hittable, the list still takes the keys
    // (nothing clickable row-wise is drawn) and scrolling stays clamped.
    p.collapse_section(ChangeSection::Staged);
    p.collapse_section(ChangeSection::Untracked);
    assert!(p.entry_order().is_empty());
    assert!(p.focus_list());
    assert_eq!(p.keys, KeyStop::List);
    p.scroll_down(10);
    assert_eq!(p.scroll, 0, "three headers fit the view");
    p.selected_change = Some(1);
    p.reveal_selected();
    assert_eq!(p.scroll, 0);
    assert!(
        p.move_selection(false),
        "an all-folded list stays in the list stop"
    );
    let buf = render_panel(&mut p, &cx, 40, 30);
    let text = buffer_to_string(&buf);
    for label in ["STAGED CHANGES", "CHANGES", "UNTRACKED"] {
        assert!(text.contains(label), "{label} header stays: {text}");
    }
    assert!(!text.contains("added.txt") && !text.contains("new.txt"));
    let untracked_y = find_row_y(&buf, |r| r.contains("UNTRACKED"));
    assert_eq!(
        p.section_header_at_y(untracked_y),
        Some(ChangeSection::Untracked)
    );

    // Unfold one: its rows return in drawn order; toggle flips a folded one open.
    p.expand_section(ChangeSection::Changes);
    assert_eq!(p.entry_order(), vec![1, 3]);
    assert!(p.entry_visible(1));
    assert!(!p.entry_visible(2));
    p.toggle_section(ChangeSection::Untracked);
    assert!(!p.section_collapsed(ChangeSection::Untracked));
    assert_eq!(p.entry_order(), vec![1, 3, 0]);
    p.expand_section(ChangeSection::Staged);
    assert_eq!(p.entry_order(), vec![2, 1, 3, 0]);
    assert_eq!(p.natural_height(40, true), open_height);
}

/// Folded section headers pinned to the bottom take their rows out of the
/// scrolling viewport: the scrollbar spans only the open region above them,
/// scrolling reaches the last open row, and a list too short for every
/// pinned header shows the bottom-most ones without panicking.
#[test]
fn pinned_folded_headers_keep_the_scrollbar_above_and_clamp_at_the_bottom() {
    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        focused: true,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    let mut entries: Vec<ChangeEntry> = (0..20)
        .map(|i| change(&format!("edit{i:02}.txt"), ChangeKind::Modified))
        .collect();
    entries.push(change("new.txt", ChangeKind::Untracked));
    p.set_status(dummy_status_with_branch("main"), entries);
    p.collapse_section(ChangeSection::Untracked);

    let _buf = render_panel(&mut p, &cx, 40, 16);
    let list = p.last_list_area;
    let (open, folded, open_h) = p.visible_list_layout();
    assert_eq!(folded.len(), 1);
    assert_eq!(open.len(), 21, "CHANGES header + 20 entries");
    assert_eq!(open_h, list.height as usize - 1);
    assert_eq!(
        p.section_header_at_y(list.y + list.height - 1),
        Some(ChangeSection::Untracked),
        "the folded UNTRACKED header pins to the list bottom"
    );
    assert_eq!(p.section_header_at_y(list.y), Some(ChangeSection::Changes));
    assert_eq!(p.entry_at_y(list.y + list.height - 1), None);
    assert!(p.entry_at_y(list.y + 1).is_some());
    let bar = p.last_scrollbar;
    assert_eq!(bar.y, list.y);
    assert_eq!(
        bar.height, open_h as u16,
        "the scrollbar track skips the pinned folded header"
    );
    p.scroll_down(1000);
    assert_eq!(
        p.scroll,
        open.len() - open_h,
        "scrolling clamps to the open region above the pinned header"
    );
    let buf = render_panel(&mut p, &cx, 40, 16);
    let text = buffer_to_string(&buf);
    assert!(
        text.contains("UNTRACKED"),
        "the pinned header stays on screen: {text}"
    );
    assert!(
        text.contains("edit19.txt"),
        "the last open row is reachable: {text}"
    );

    // Too short for every pinned header: the bottom-most ones still render
    // and stay hittable.
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("a.txt", ChangeKind::StagedAdded),
            change("b.txt", ChangeKind::Modified),
            change("c.txt", ChangeKind::Untracked),
        ],
    );
    p.collapse_section(ChangeSection::Staged);
    p.collapse_section(ChangeSection::Changes);
    p.collapse_section(ChangeSection::Untracked);
    p.toggle_commit_collapsed();
    let _ = render_panel(&mut p, &cx, 40, 7);
    let list = p.last_list_area;
    assert!(
        (1..3).contains(&list.height),
        "a two-row list area under the folded composer: {list:?}"
    );
    assert_eq!(
        p.section_header_at_y(list.y + list.height - 1),
        Some(ChangeSection::Untracked),
        "the bottom-most pinned header is visible"
    );
    assert_eq!(
        p.section_header_at_y(list.y),
        Some(ChangeSection::Changes),
        "the overflowed STAGED header is hidden first"
    );
}

/// Clicking the commit composer's COMMIT header folds the message box and
/// Commit row away; the change list then follows the header directly, the
/// Message Tab stop leaves the cycle, and unfolding brings both back. The
/// header hit rect is empty in the no-repository card.
#[test]
fn commit_header_folds_composer_and_drops_message_stop() {
    use crate::widgets::surface::chevron;

    let t = crate::theme::tones(crate::theme::Theme::LOCH).unwrap();
    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        focused: true,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("edit.txt", ChangeKind::Modified)],
    );
    let open = p.natural_height(40, true);
    let _ = render_panel(&mut p, &cx, 40, 30);
    let header = p.commit_header_area;
    assert!(header.height == 1 && header.width > 10);
    assert_eq!(header.y, p.last_branch_area.y + 1);
    assert_eq!(p.last_input_area.y, header.y + 1);
    assert!(p.click_commit_header(header.x + 2, header.y));
    assert!(!p.click_commit_header(header.x + 2, header.y + 1));
    assert_eq!(p.keys, KeyStop::Message);

    // Hovering the header lifts it (the surfaces theme's row hover).
    let row_text = |buf: &Buffer, y: u16| -> String {
        (buf.area.x..buf.area.right())
            .map(|x| buf[(x, y)].symbol())
            .collect()
    };
    let plain = render_panel(&mut p, &cx, 40, 30);
    let plain_fg = plain[(header.x + 2, header.y)].fg;
    let mut hover = cx;
    hover.pointer = Some((header.x + 2, header.y));
    let lit = render_panel(&mut p, &hover, 40, 30);
    assert_ne!(lit[(header.x + 2, header.y)].fg, plain_fg);
    assert_eq!(
        lit[(header.x + 2, header.y)].bg,
        t.hover_on(t.chrome),
        "the header row lifts under the pointer"
    );

    // Fold: the composer leaves, the list moves up to the header, and the
    // Message stop leaves the Tab cycle (settle sends the keys to the list).
    p.toggle_commit_collapsed();
    assert!(p.commit_collapsed);
    p.settle_keys();
    assert_eq!(p.keys, KeyStop::List);
    assert_eq!(p.next_stop(true), KeyStop::Commits);
    assert_eq!(p.next_stop(false), KeyStop::Commits);
    assert_eq!(p.natural_height(40, true), open - 7);
    let buf = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(p.last_input_area, Rect::default());
    assert_eq!(p.last_button_area, Rect::default());
    assert_eq!(p.last_message_splitter, Rect::default());
    assert_eq!(p.commit_header_area, header);
    assert_eq!(p.last_list_area.y, header.y + 1);
    assert!(
        p.cursor_screen_pos(true).is_none(),
        "no message caret while folded"
    );
    let row = row_text(&buf, header.y);
    assert!(row.contains("COMMIT"), "{row:?}");
    assert!(row.contains(chevron(cx.theme, false)), "{row:?}");
    assert!(!row.contains(&chevron(cx.theme, true).to_string()));

    // Without any rows, folding leaves the Message stop for COMMITS.
    let mut empty = SourceControlPanel::new();
    empty.set_status(dummy_status_with_branch("main"), Vec::new());
    empty.toggle_commit_collapsed();
    empty.settle_keys();
    assert_eq!(empty.keys, KeyStop::Commits);
    assert_eq!(empty.next_stop(true), KeyStop::Commits);

    // Unfold: the box, the Commit row and its divider return.
    p.toggle_commit_collapsed();
    assert!(!p.commit_collapsed);
    p.keys = KeyStop::Message;
    let open_buf = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(p.last_input_area.y, header.y + 1);
    assert_eq!(p.last_button_area.height, 1);
    assert_eq!(p.last_message_splitter.y, p.last_button_area.y + 1);
    assert_eq!(p.last_list_area.y, p.last_message_splitter.y + 1);
    assert_eq!(p.natural_height(40, true), open);
    let row = row_text(&open_buf, header.y);
    assert!(row.contains(chevron(cx.theme, true)), "{row:?}");

    // No repository: the card draws no COMMIT header, so nothing records or hits.
    let mut card = SourceControlPanel::new();
    let _ = render_panel(&mut card, &cx, 40, 40);
    assert_eq!(card.commit_header_area, Rect::default());
    assert!(!card.click_commit_header(2, 2));
}

/// The panel's natural height counts exactly the rows it draws: header,
/// branch, commit composer (message box, one-row or three-row Commit button,
/// feedback and divider), the change list as laid out with folds, and the
/// border. It is what the App uses to give unused rows to COMMITS.
#[test]
fn natural_height_matches_drawn_rows_with_folds_feedback_and_overview() {
    let soft = ViewCx {
        theme: crate::theme::Theme::LOCH,
        ..ViewCx::default()
    };
    let boxed = ViewCx {
        theme: crate::theme::Theme::BLACK,
        ..ViewCx::default()
    };
    let entries = || {
        vec![
            change("staged.txt", ChangeKind::StagedAdded),
            change("edit.txt", ChangeKind::Modified),
            change("new.txt", ChangeKind::Untracked),
        ]
    };
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), entries());
    // 1 header + 1 branch + 1 COMMIT header + 5 box + 1 Commit + 1 divider
    // + 6 change-list rows (3 headers + 3 entries) + 2 borders.
    assert_eq!(p.natural_height(40, true), 18);
    assert_eq!(
        p.unfolded_natural_height(40, true),
        18,
        "nothing is folded yet"
    );
    assert_eq!(
        p.natural_height(40, false),
        20,
        "boxed Commit button is 3 rows"
    );

    // Drawn at exactly its natural height, the last list row ends at the
    // border and every part stayed on screen.
    let _ = render_panel(&mut p, &soft, 40, 18);
    assert_eq!(p.last_list_area.y, 11);
    assert_eq!(p.last_list_area.height, 6);
    assert_eq!(p.last_list_area.y + p.last_list_area.height, 17);
    assert_eq!(p.last_button_area.height, 1);

    let buf = render_panel(&mut p, &boxed, 40, 20);
    assert_eq!(p.last_button_area.height, 3);
    assert_eq!(p.last_list_area.height, 6);
    assert_eq!(p.last_list_area.y + p.last_list_area.height, 19);
    let text = buffer_to_string(&buf);
    for needle in ["new.txt", "edit.txt", "staged.txt"] {
        assert!(text.contains(needle), "{needle} drawn: {text}");
    }

    // Folding a section releases exactly its hidden rows.
    p.toggle_section(ChangeSection::Changes);
    assert_eq!(p.natural_height(40, true), 17);
    assert_eq!(
        p.unfolded_natural_height(40, true),
        18,
        "the open baseline stays"
    );
    p.collapse_section(ChangeSection::Staged);
    p.collapse_section(ChangeSection::Untracked);
    assert_eq!(p.natural_height(40, true), 15, "three headers only");

    // Folding the composer releases its box, Commit row and divider.
    p.toggle_commit_collapsed();
    assert_eq!(p.natural_height(40, true), 8);
    assert_eq!(
        p.unfolded_natural_height(40, true),
        18,
        "the open baseline counts the composer and every row"
    );
    assert_eq!(
        p.natural_height(40, false),
        8,
        "no button either way when folded"
    );
    let _ = render_panel(&mut p, &soft, 40, 8);
    assert_eq!(p.last_list_area.y + p.last_list_area.height, 7);

    // Fresh panel, empty change list: one "No changes" row.
    let mut msg = SourceControlPanel::new();
    msg.set_status(dummy_status_with_branch("main"), Vec::new());
    assert_eq!(msg.natural_height(40, true), 13);
    assert_eq!(msg.unfolded_natural_height(40, true), 13);
    let text = buffer_to_string(&render_panel(&mut msg, &soft, 40, 13));
    assert!(text.contains("No changes"), "{text}");
    msg.insert_str("one\ntwo\nthree\nfour");
    assert_eq!(msg.natural_height(40, true), 14);
    assert_eq!(msg.unfolded_natural_height(40, true), 14);
    msg.message_rows = Some(6);
    assert_eq!(msg.natural_height(40, true), 16);
    msg.toggle_commit_collapsed();
    assert_eq!(msg.natural_height(40, true), 6);
    assert_eq!(
        msg.unfolded_natural_height(40, true),
        16,
        "unfolding the composer keeps the six-row message"
    );
    msg.toggle_commit_collapsed();

    // Feedback adds its wrapped rows plus the quiet row under them.
    msg.message.clear();
    msg.message_cursor = 0;
    msg.message_rows = None;
    let base = msg.natural_height(40, true);
    msg.commit_feedback = Some(String::from("[main] done"));
    assert_eq!(msg.natural_height(40, true), base + 2);
    let text = buffer_to_string(&render_panel(&mut msg, &soft, 40, base + 2));
    assert!(text.contains("[main] done"), "{text}");
    assert!(
        text.contains("No changes"),
        "the empty list keeps its row: {text}"
    );
    msg.commit_feedback = Some(String::from(
        "error: pathspec 'a-very-long-file-name-that-runs-on.rs' did not match",
    ));
    let wrapped = msg.natural_height(40, true);
    assert!(wrapped > base + 2, "the error wraps past one row");
    let text = buffer_to_string(&render_panel(&mut msg, &soft, 40, wrapped));
    assert!(text.contains("error: pathspec"), "{text}");

    // The repositories overview adds its label, one row per repository and
    // the spacer below when two or more folders are shown.
    let repo = |label: &str, active: bool| RepoRow {
        label: label.into(),
        branch: Some("main".into()),
        changes: 1,
        active,
        workspace_root: std::path::PathBuf::from(format!("/w/{label}")),
    };
    msg.repositories = vec![repo("one", true), repo("two", false)];
    assert_eq!(msg.natural_height(40, true), wrapped + 4);
}

/// 构造历史详情测试数据；messages 传入每条 message 的（短 hash，正文）。
fn detail_fixture(messages: Vec<(&str, &str)>, files: &[(&str, ChangeKind)]) -> CommitDetail {
    let mode = if messages.len() == 1 {
        CommitDetailMode::Single {
            hash: "1111111111111111111111111111111111111111".into(),
            short: messages[0].0.into(),
        }
    } else {
        CommitDetailMode::Compare {
            left: "1111111111111111111111111111111111111111".into(),
            left_short: messages[0].0.into(),
            right: "2222222222222222222222222222222222222222".into(),
            right_short: messages[1].0.into(),
        }
    };
    CommitDetail {
        root: std::path::PathBuf::from("/repo"),
        mode,
        messages: messages
            .iter()
            .map(|(short, text)| CommitDetailMessage {
                short: (*short).into(),
                text: (*text).into(),
            })
            .collect(),
        meta: None,
        entries: files
            .iter()
            .map(|(path, kind)| ChangeEntry {
                path: (*path).into(),
                kind: *kind,
                additions: 2,
                deletions: 1,
                ..Default::default()
            })
            .collect(),
    }
}

/// 历史详情 COMMIT 标题区域显示提交人与详细北京时间（UTC+8）：宽侧栏同排，
/// 窄侧栏作者留在标题行、完整时间换到下一行；长作者截断且不影响时间；
/// 折叠隐藏元信息并保持 CHANGES 紧接标题；Compare 没有单一作者/时间不显示。
#[test]
fn commit_detail_header_shows_author_and_beijing_time() {
    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        focused: true,
        ..ViewCx::default()
    };
    let when = "2025-08-23 14:30:00 (+08:00)";
    let stamp = 1_755_930_600; // 北京时间 2025-08-23 14:30:00
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("work.txt", ChangeKind::Modified)],
    );
    let mut detail = detail_fixture(
        vec![("abc1234", "subject line\nbody line")],
        &[("notes.txt", ChangeKind::CommittedModified)],
    );
    detail.meta = Some(CommitDetailMeta {
        author: "Alice".into(),
        timestamp: stamp,
    });
    p.set_detail(detail);

    let row_text = |buf: &Buffer, y: u16| -> String {
        (buf.area.x..buf.area.right())
            .map(|x| buf[(x, y)].symbol())
            .collect()
    };

    // 窄侧栏（30 列）：标题行放作者、短 hash 与关闭按钮，完整时间在下一行。
    let buf = render_panel(&mut p, &cx, 32, 34);
    let header = p.commit_header_area;
    let title = row_text(&buf, header.y);
    assert!(
        title.contains("COMMIT")
            && title.contains("Alice")
            && title.contains("abc1234")
            && title.contains('\u{2715}'),
        "窄标题行应包含 COMMIT、作者、短 hash 与关闭按钮：{title:?}"
    );
    assert!(
        title.find("Alice").unwrap() < title.find("abc1234").unwrap(),
        "作者应位于短 hash 左侧：{title:?}"
    );
    assert!(
        !title.contains(when),
        "窄标题行不应截断放入完整时间：{title:?}"
    );
    let meta_line = row_text(&buf, header.y + 1);
    assert!(
        meta_line.contains(when),
        "详情标题下一行应完整显示北京时间 {when:?}：{meta_line:?}"
    );
    assert_eq!(
        p.last_input_area.y,
        header.y + 2,
        "时间行占据标题下一行，消息框下移一行"
    );

    // 折叠 COMMIT：隐藏作者与详细时间，CHANGES 紧接标题。
    p.toggle_commit_collapsed();
    let buf = render_panel(&mut p, &cx, 32, 34);
    let text = buffer_to_string(&buf);
    let header = p.commit_header_area;
    let title = row_text(&buf, header.y);
    assert!(
        !text.contains(when),
        "折叠 COMMIT 后应隐藏详细北京时间：\n{text}"
    );
    assert!(
        !title.contains("Alice"),
        "折叠时标题沿用原布局，不显示元信息：{title:?}"
    );
    assert_eq!(
        p.last_list_area.y,
        header.y + 1,
        "折叠后 CHANGES 紧接 COMMIT 标题"
    );
    p.toggle_commit_collapsed();

    // 宽侧栏（70 列）：COMMIT < 作者 < 详细时间 < 短 hash < 关闭按钮同排。
    let buf = render_panel(&mut p, &cx, 70, 34);
    let header = p.commit_header_area;
    let title = row_text(&buf, header.y);
    for needle in ["COMMIT", "Alice", when, "abc1234", "\u{2715}"] {
        assert!(
            title.contains(needle),
            "宽标题行应包含 {needle:?}：{title:?}"
        );
    }
    let positions: Vec<usize> = ["COMMIT", "Alice", when, "abc1234", "\u{2715}"]
        .iter()
        .map(|needle| title.find(needle).unwrap())
        .collect();
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "宽标题行顺序应为 COMMIT < 作者 < 时间 < 短 hash < 关闭：{title:?}"
    );
    assert_eq!(
        p.last_input_area.y,
        header.y + 1,
        "宽侧栏元信息同排，不额外占行"
    );

    // 过长作者截断并加省略号，完整时间仍在下一行。
    let mut long = p.detail.clone().unwrap();
    long.meta.as_mut().unwrap().author = "Christopher Alexander Montgomery".into();
    p.set_detail(long.clone());
    let buf = render_panel(&mut p, &cx, 32, 34);
    let header = p.commit_header_area;
    let title = row_text(&buf, header.y);
    assert!(
        title.contains('…'),
        "过长的提交人应截断并加省略号：{title:?}"
    );
    assert!(
        !title.contains("Christopher Alexander Montgomery"),
        "标题行不应溢出完整长作者：{title:?}"
    );
    let meta_line = row_text(&buf, header.y + 1);
    assert!(
        meta_line.contains(when),
        "作者截断不影响完整时间行：{meta_line:?}"
    );

    // 无作者名时仍完整显示详细时间（走下一行），不留下空标题段。
    long.meta.as_mut().unwrap().author.clear();
    p.set_detail(long);
    let buf = render_panel(&mut p, &cx, 70, 34);
    let header = p.commit_header_area;
    let meta_line = row_text(&buf, header.y + 1);
    assert!(
        meta_line.contains(when),
        "无提交人时仍应显示完整时间：{meta_line:?}"
    );
    assert_eq!(
        p.last_input_area.y,
        header.y + 2,
        "无提交人时时间占标题下一行"
    );

    // 极窄面板不崩溃：时间按可用宽度截断。
    for width in [8u16, 10, 12, 14] {
        let _ = render_panel(&mut p, &cx, width, 34);
    }

    // Compare 模式没有单一提交人与时间：标题区域不显示元信息、不占额外行。
    p.set_detail(detail_fixture(
        vec![("abc1234", "one"), ("def5678", "two")],
        &[("notes.txt", ChangeKind::CommittedModified)],
    ));
    let buf = render_panel(&mut p, &cx, 70, 34);
    let header = p.commit_header_area;
    let text = buffer_to_string(&buf);
    assert!(
        !text.contains("(+08:00)"),
        "Compare 模式不应显示单一提交时间：\n{text}"
    );
    assert_eq!(
        p.last_input_area.y,
        header.y + 1,
        "Compare 模式不额外占用时间行"
    );
}

/// 历史详情渲染与折叠/调高：只读 message 框、拖拽分隔条、COMMIT 与 CHANGES
/// 折叠行为和工作区一致（标题贴底、Tab stop 跳过折叠的 Message、拖拽高度
/// 独立保存），详情切换保留折叠/高度、退出详情恢复工作区视图与默认值。
#[test]
fn commit_detail_renders_messages_files_and_folds_like_workspace() {
    use crate::widgets::surface::chevron;

    let cx = ViewCx {
        theme: crate::theme::Theme::LOCH,
        focused: true,
        ..ViewCx::default()
    };
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("work.txt", ChangeKind::Modified)],
    );
    p.insert_str("unsaved draft");
    p.message_rows = Some(3);
    p.set_detail(detail_fixture(
        vec![("abc1234", "subject line\nbody line\ntail line")],
        &[
            ("gone.txt", ChangeKind::CommittedDeleted),
            ("new.txt", ChangeKind::CommittedAdded),
            ("notes.txt", ChangeKind::CommittedModified),
            ("old.txt", ChangeKind::CommittedRenamed),
        ],
    ));
    assert_eq!(
        p.message.as_str(),
        "unsaved draft",
        "详情不改工作区提交草稿"
    );
    assert_eq!(p.entries.len(), 1, "详情不覆盖工作区 entries");
    assert_eq!(p.keys, KeyStop::Message, "详情默认聚焦只读消息区");

    let buf = render_panel(&mut p, &cx, 40, 34);
    let text = buffer_to_string(&buf);
    let header = p.commit_header_area;
    let input = p.last_input_area;
    let splitter = p.last_message_splitter;
    let list = p.last_list_area;
    assert_eq!(header.y, p.last_branch_area.y + 1);
    assert_eq!(input.y, header.y + 1);
    assert_eq!(input.height, 3 + 2, "三行 message 加圆角边框");
    assert_eq!(splitter.y, input.y + input.height);
    assert_eq!(list.y, splitter.y + 1);
    assert!(
        text.contains("subject line") && text.contains("body line") && text.contains("tail line"),
        "只读消息框显示完整 message：{text}"
    );
    assert!(text.contains("abc1234"), "标题右侧显示短 hash：{text}");
    assert!(text.contains("CHANGES"), "{text}");
    assert!(
        text.contains("notes.txt") && text.contains("gone.txt"),
        "{text}"
    );
    assert!(!text.contains("work.txt"), "详情态不显示工作区文件：{text}");
    assert!(!text.contains("Commit"), "只读详情不画 Commit 按钮：{text}");
    assert!(
        p.cursor_screen_pos(true).is_none(),
        "只读消息区没有文本光标"
    );
    assert!(
        p.click_detail_close(p.detail_close_area.x, p.detail_close_area.y),
        "关闭按钮可命中"
    );
    assert!(!p.click_detail_close(header.x + 2, header.y));
    assert_eq!(p.section_header_at_y(list.y), Some(ChangeSection::Changes));
    assert_eq!(p.entry_at_y(list.y), None, "标题行不是文件行");
    assert_eq!(p.entry_at_y(list.y + 1), Some(0));
    assert_eq!(p.entry_at_y(list.y + 4), Some(3));
    assert!(p.entry_visible(0) && !p.entry_visible(4));

    // 折叠 COMMIT：只读消息框与分隔条消失，CHANGES 紧接标题；Message
    // Tab stop 离开循环，settle 把焦点交给列表，折叠 chevron 翻向。
    p.toggle_commit_collapsed();
    p.settle_keys();
    let buf = render_panel(&mut p, &cx, 40, 34);
    let text = buffer_to_string(&buf);
    assert_eq!(p.last_input_area, Rect::default());
    assert_eq!(p.last_message_splitter, Rect::default());
    assert_eq!(p.last_list_area.y, header.y + 1);
    assert!(!text.contains("body line"), "折叠隐藏只读消息框：{text}");
    assert_eq!(p.keys, KeyStop::List, "折叠后 Message stop 离开 Tab 循环");
    assert_eq!(p.next_stop(true), KeyStop::Commits);
    let row: String = (buf.area.x..buf.area.right())
        .map(|x| buf[(x, header.y)].symbol())
        .collect();
    assert!(
        row.contains("COMMIT") && row.contains(chevron(cx.theme, false)),
        "{row:?}"
    );
    assert!(
        row.contains("abc1234") && row.contains("\u{2715}"),
        "{row:?}"
    );
    p.toggle_commit_collapsed();
    p.keys = KeyStop::Message;
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert_eq!(p.last_input_area.height, 3 + 2);
    assert_eq!(
        p.last_message_splitter.y,
        p.last_input_area.y + p.last_input_area.height
    );
    assert!(!p.commit_collapsed);

    // 拖动分隔条后的高度由 detail_message_rows 固定并 clamp，与工作区
    // message_rows 互不影响。
    p.detail_message_rows = Some(2);
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert_eq!(p.last_input_area.height, 2 + 2, "拖到 2 行内容加边框");
    assert_eq!(p.message_rows, Some(3), "详情拖拽不改工作区提交框高度");
    p.detail_message_rows = Some(99);
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert!(
        p.max_message_rows > MESSAGE_MAX_ROWS as u16,
        "详情拖拽上限应突破 6 行：{}",
        p.max_message_rows
    );
    assert_eq!(p.last_input_area.height, p.max_message_rows + 2);
    p.detail_message_rows = None;
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert_eq!(p.last_input_area.height, 3 + 2, "未拖拽时按消息行数自适应");

    // 折叠 CHANGES：标题贴底、文件行隐藏、只保留数量与增删统计；选择、
    // 滚动和滚动条都不动作，展开后恢复顶部标题与文件命中。
    p.detail_selected = Some(0);
    p.toggle_section(ChangeSection::Changes);
    assert!(p.detail_changes_collapsed);
    assert!(
        !p.section_collapsed(ChangeSection::Changes),
        "详情折叠不改工作区的折叠集合"
    );
    assert!(!p.entry_visible(0));
    let buf = render_panel(&mut p, &cx, 40, 34);
    let list = p.last_list_area;
    let pinned = list.y + list.height - 1;
    assert_eq!(
        p.section_header_at_y(pinned),
        Some(ChangeSection::Changes),
        "折叠的 CHANGES 标题贴底"
    );
    assert_eq!(
        p.section_header_at_y(list.y),
        None,
        "折叠时标题不在列表顶部"
    );
    assert_eq!(p.entry_at_y(list.y + 1), None);
    let text = buffer_to_string(&buf);
    for name in ["gone.txt", "new.txt", "notes.txt", "old.txt"] {
        assert!(!text.contains(name), "折叠隐藏文件 {name}：{text}");
    }
    let row: String = (buf.area.x..buf.area.right())
        .map(|x| buf[(x, pinned)].symbol())
        .collect();
    assert!(row.contains("CHANGES"), "{row:?}");
    assert!(row.contains('4'), "数量保留：{row:?}");
    assert!(
        row.contains("+8") && row.contains("-4"),
        "增删统计保留：{row:?}"
    );
    assert_eq!(p.last_scrollbar, Rect::default(), "折叠后不画滚动条");
    assert!(p.move_selection(false), "折叠列表仍保持 List stop");
    assert_eq!(p.detail_selected, Some(0), "折叠时选择不移动");
    p.scroll_down(3);
    assert_eq!(p.detail_scroll, 0, "折叠时列表不滚动");
    p.last_scrollbar = Rect {
        x: list.x + list.width - 1,
        y: list.y + 1,
        width: 1,
        height: 4,
    };
    assert!(!p.scroll_to_bar_y(pinned), "折叠时滚动条拖动忽略");
    assert_eq!(p.detail_scroll, 0);
    p.toggle_section(ChangeSection::Changes);
    assert!(!p.detail_changes_collapsed);
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert_eq!(
        p.section_header_at_y(p.last_list_area.y),
        Some(ChangeSection::Changes)
    );
    assert_eq!(p.entry_at_y(p.last_list_area.y + 1), Some(0));
    assert!(p.entry_visible(0));

    // 切换详情保留 CHANGES 折叠与拖拽高度，但重置选择与滚动。
    p.detail_changes_collapsed = true;
    p.detail_message_rows = Some(4);
    p.detail_selected = Some(1);
    p.detail_scroll = 1;
    p.detail_message_scroll = 1;
    p.set_detail(detail_fixture(
        vec![("def5678", "another subject")],
        &[("other.txt", ChangeKind::CommittedModified)],
    ));
    assert_eq!(p.detail_selected, None);
    assert_eq!(p.detail_scroll, 0);
    assert_eq!(p.detail_message_scroll, 0);
    assert!(p.detail_changes_collapsed, "切换详情保留 CHANGES 折叠");
    assert_eq!(p.detail_message_rows, Some(4), "切换详情保留拖拽高度");
    let _ = render_panel(&mut p, &cx, 40, 34);
    assert_eq!(p.last_input_area.height, 4 + 2);
    assert!(!p.entry_visible(0), "折叠状态在新详情中继续生效");

    // 退出详情：清掉详情折叠、拖拽高度与只读滚动，恢复工作区列表与按钮，
    // 工作区的提交框高度保持不变。
    p.clear_detail();
    assert!(p.detail.is_none());
    assert!(!p.detail_changes_collapsed, "退出详情恢复展开");
    assert_eq!(p.detail_message_rows, None, "退出详情恢复自适应");
    assert_eq!(p.message_rows, Some(3), "退出详情不改工作区提交框高度");
    let buf = render_panel(&mut p, &cx, 40, 34);
    let text = buffer_to_string(&buf);
    assert!(text.contains("work.txt"), "退出详情恢复工作区文件：{text}");
    assert!(!text.contains("another subject"));
    assert!(text.contains("Commit"), "退出详情恢复 Commit 按钮：{text}");
    assert!(p.cursor_screen_pos(true).is_some(), "恢复工作区文本光标");

    // 空详情的 CHANGES 显示 No changes，List 不进入 Tab 顺序。
    let mut empty = SourceControlPanel::new();
    empty.set_status(dummy_status_with_branch("main"), Vec::new());
    empty.set_detail(detail_fixture(vec![("cafe000", "empty commit")], &[]));
    let text = buffer_to_string(&render_panel(&mut empty, &cx, 40, 30));
    assert!(text.contains("No changes"), "{text}");
    assert_eq!(empty.next_stop(true), KeyStop::Commits);
    assert_eq!(empty.next_stop(false), KeyStop::Commits);
    empty.toggle_section(ChangeSection::Changes);
    assert!(
        empty.section_header_at_y(empty.last_list_area.y).is_none(),
        "空详情没有 CHANGES 标题可命中"
    );
}

/// 比较详情显示两条 message（各自短 hash 标签 + 空行分隔）；默认高度随
/// 全部消息展开（不受 MESSAGE_MAX_ROWS 封顶），短面板空间不足时按可见行数
/// 滚动并 clamp 到首尾，保留分隔条与 CHANGES 标题空间。
#[test]
fn commit_detail_compare_messages_scroll_and_clamp() {
    let cx = ViewCx::default();
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    p.set_detail(detail_fixture(
        vec![
            ("aaaaaaa", "left subject\nleft body\nleft tail"),
            ("bbbbbbb", "right subject\nright body"),
        ],
        &[("f.txt", ChangeKind::CommittedModified)],
    ));
    assert_eq!(
        p.detail.as_ref().unwrap().mode.short_label(),
        "aaaaaaa..bbbbbbb"
    );
    let buf = render_panel(&mut p, &cx, 40, 30);
    let text = buffer_to_string(&buf);
    for needle in [
        "aaaaaaa",
        "bbbbbbb",
        "left subject",
        "left tail",
        "right subject",
        "right body",
    ] {
        assert!(text.contains(needle), "比较详情缺少 {needle}：{text}");
    }
    assert_eq!(
        p.last_input_area.height,
        8 + 2,
        "八行（两条 message + 标签 + 空行）默认全部展开，不再封顶 6 行"
    );
    assert_eq!(p.detail_message_viewport(), 8);
    assert_eq!(p.detail_message_page(), 8);

    // 16 行面板：消息框被压到 8 行（6 行内容），CHANGES 标题和一行文件
    // 仍可见；滚动 2 行后开头不可见、结尾可见。
    let _ = render_panel(&mut p, &cx, 40, 16);
    assert_eq!(p.last_input_area.height, 8);
    assert_eq!(p.detail_message_viewport(), 6);
    assert_eq!(p.max_message_rows, 6);
    assert_eq!(p.last_list_area.height, 2, "保留分隔线、标题与一行文件");
    assert_eq!(p.detail_message_page(), 6);
    p.scroll_detail_message(-1);
    assert_eq!(p.detail_message_scroll, 0, "顶部不越过首行");
    p.scroll_detail_message(p.detail_message_page() as isize);
    assert_eq!(p.detail_message_scroll, 2, "clamp 到最大滚动行数");
    p.scroll_detail_message(100);
    assert_eq!(p.detail_message_scroll, 2);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 16));
    assert!(
        !text.contains("left subject"),
        "滚出顶部的行不再渲染：{text}"
    );
    assert!(text.contains("right body"), "末尾行滚入视口：{text}");

    p.detail_message_home();
    assert_eq!(p.detail_message_scroll, 0);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 16));
    assert!(text.contains("left subject"), "Home 回到顶部：{text}");
    p.detail_message_end();
    assert_eq!(p.detail_message_scroll, 2);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 16));
    assert!(!text.contains("left subject"), "End 滚到底部：{text}");
    assert!(text.contains("right body"), "{text}");

    // 先压到一行内容滚到底，再拉高到六行：滚动位置被 clamp 到新的最大
    // 滚动量，末尾 message 仍可见。
    p.detail_message_rows = Some(1);
    let _ = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(p.detail_message_viewport(), 1);
    p.detail_message_end();
    assert_eq!(p.detail_message_scroll, 7);
    p.detail_message_rows = Some(6);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert_eq!(p.detail_message_scroll, 2, "拉高后滚动位置收回到新的最大量");
    assert!(text.contains("right body"), "{text}");

    // 拖拽可超过旧的 6 行上限；悬浮全文始终是完整消息（不因框高/滚动截断）。
    p.detail_message_rows = Some(MESSAGE_MAX_ROWS as u16 + 3);
    let _ = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(
        p.last_input_area.height,
        MESSAGE_MAX_ROWS as u16 + 3 + 2,
        "详情拖拽高度可突破 6 行"
    );
    assert_eq!(
        p.detail_message_hover_text().as_deref(),
        Some("aaaaaaa\nleft subject\nleft body\nleft tail\n\nbbbbbbb\nright subject\nright body")
    );
}

/// 详情消息框悬浮全文：单个 commit 返回完整 message（所有行），空消息返回
/// 占位文字，非详情态没有消息框 tips。
#[test]
fn detail_message_hover_text_returns_full_messages_without_clipping() {
    let mut p = SourceControlPanel::new();
    assert_eq!(p.detail_message_hover_text(), None);
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let long = (1..=12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    p.set_detail(detail_fixture(vec![("abc1234", long.as_str())], &[]));
    assert_eq!(
        p.detail_message_hover_text().as_deref(),
        Some(long.as_str()),
        "悬浮 tips 应返回全部 12 行消息"
    );
    p.set_detail(detail_fixture(vec![("abc1234", "")], &[]));
    assert_eq!(
        p.detail_message_hover_text().as_deref(),
        Some("(no message)")
    );
}

/// CHANGES 标题行右侧的 ↑/↓ 切换文件按钮：工作区与历史详情都绘制并
/// 记录命中矩形，hover 高亮；空列表/窄面板隐藏；`select_change_reveal`
/// 在工作区与详情态选择并忽略越界索引。
#[test]
fn changes_header_arrows_render_hit_hover_and_select_change_reveal() {
    let cx = ViewCx::default();
    let tones = crate::theme::tones(cx.theme);
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("a.py", ChangeKind::Modified),
            change("b.py", ChangeKind::Modified),
        ],
    );
    let buf = render_panel(&mut p, &cx, 40, 30);
    let prev = p.changes_prev_btn;
    let next = p.changes_next_btn;
    assert_eq!((prev.width, prev.height), (1, 1), "工作区 CHANGES 画 ↑");
    assert_eq!((next.width, next.height), (1, 1), "工作区 CHANGES 画 ↓");
    assert_eq!(prev.y, next.y, "↑ ↓ 在同一标题行");
    assert_eq!(next.x, prev.x + 2, "↑ ↓ 相隔一个空格");
    assert_eq!(buf[(prev.x, prev.y)].symbol(), "\u{2191}");
    assert_eq!(buf[(next.x, next.y)].symbol(), "\u{2193}");
    assert!(p.click_changes_prev(prev.x, prev.y));
    assert!(p.click_changes_next(next.x, next.y));
    assert!(!p.click_changes_prev(next.x, next.y));
    assert!(!p.click_changes_next(prev.x, prev.y));

    // hover 时箭头使用主题 strong 前景色。
    let hovered = ViewCx {
        pointer: Some((prev.x, prev.y)),
        ..ViewCx::default()
    };
    let buf = render_panel(&mut p, &hovered, 40, 30);
    if let Some(t) = tones {
        assert_eq!(
            buf[(p.changes_prev_btn.x, p.changes_prev_btn.y)].fg,
            t.strong()
        );
        assert_ne!(
            buf[(p.changes_next_btn.x, p.changes_next_btn.y)].fg,
            t.strong()
        );
    }

    // select_change_reveal 在工作区选中对应条目，忽略越界索引。
    p.select_change_reveal(1);
    assert_eq!(p.selected_change, Some(1));
    assert!(p.multi_selection.contains(&1));
    p.select_change_reveal(9);
    assert_eq!(p.selected_change, Some(1));

    // 空列表：不画箭头、命中矩形清空。
    let mut empty = SourceControlPanel::new();
    empty.set_status(dummy_status_with_branch("main"), Vec::new());
    let text = buffer_to_string(&render_panel(&mut empty, &cx, 40, 30));
    assert_eq!(empty.changes_prev_btn, Rect::default());
    assert_eq!(empty.changes_next_btn, Rect::default());
    assert!(
        !text.contains('\u{2191}') && !text.contains('\u{2193}'),
        "{text}"
    );

    // 窄面板（标题区域 < 12 列）同样隐藏箭头。
    let mut narrow = SourceControlPanel::new();
    narrow.set_status(
        dummy_status_with_branch("main"),
        vec![change("a.py", ChangeKind::Modified)],
    );
    let _ = render_panel(&mut narrow, &cx, 9, 30);
    assert_eq!(narrow.changes_prev_btn, Rect::default());
    assert_eq!(narrow.changes_next_btn, Rect::default());

    // 历史详情态：CHANGES 标题行也画 ↑ ↓；select_change_reveal 选详情条目。
    let mut detail = SourceControlPanel::new();
    detail.set_status(dummy_status_with_branch("main"), Vec::new());
    detail.set_detail(detail_fixture(
        vec![("aaaaaaa", "message")],
        &[
            ("x.py", ChangeKind::CommittedModified),
            ("y.py", ChangeKind::CommittedModified),
        ],
    ));
    let buf = render_panel(&mut detail, &cx, 40, 30);
    let prev = detail.changes_prev_btn;
    let next = detail.changes_next_btn;
    assert_eq!((prev.width, prev.height), (1, 1), "详情态 CHANGES 画 ↑");
    assert_eq!((next.width, next.height), (1, 1), "详情态 CHANGES 画 ↓");
    assert_eq!(buf[(prev.x, prev.y)].symbol(), "\u{2191}");
    assert_eq!(buf[(next.x, next.y)].symbol(), "\u{2193}");
    detail.select_change_reveal(1);
    assert_eq!(detail.detail_selected, Some(1));
    detail.select_change_reveal(9);
    assert_eq!(detail.detail_selected, Some(1), "越界索引被忽略");
}

/// 工作区 COMMIT 消息框的鼠标滚轮：只滚动消息显示、不移动光标也不改动
/// 文本；首尾 clamp；滚轮后保持位置（不被光标行拉回）；编辑、光标移动与
/// clear_message 都会恢复光标跟随。
#[test]
fn workspace_message_mouse_wheel_scrolls_clamps_and_resumes_caret_follow() {
    let cx = ViewCx::default();
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    let message = (1..=12)
        .map(|n| format!("line{n:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    p.insert_str(&message);
    let cursor_before = p.message_cursor;
    assert_eq!(cursor_before, message.chars().count());

    // 尚未排版（没有消息框高度）时滚轮是 no-op。
    p.scroll_message_by_wheel(3);
    assert_eq!(p.message_line_scroll, 0);
    assert!(!p.message_scroll_detached);

    // 首次渲染：消息框自动长到 6 行并按末尾光标贴底（12 行 -> 最大滚动 6）。
    let _ = render_panel(&mut p, &cx, 40, 30);
    assert_eq!(p.last_input_area.height, MESSAGE_MAX_ROWS as u16 + 2);
    assert_eq!(p.message_line_scroll, 6, "光标在末尾时默认显示底部");
    assert!(!p.message_scroll_detached);

    // 滚动量为 0 时不改变位置，也不进入 detached。
    p.scroll_message_by_wheel(0);
    assert_eq!(p.message_line_scroll, 6);
    assert!(!p.message_scroll_detached);

    // 向上滚轮：只改滚动位置；渲染保持滚到的位置，不把光标行拉回。
    p.scroll_message_by_wheel(-3);
    assert_eq!(p.message_line_scroll, 3);
    assert!(p.message_scroll_detached);
    assert_eq!(p.message_cursor, cursor_before, "滚轮不移动光标");
    assert_eq!(p.message, message, "滚轮不修改消息文本");
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert!(text.contains("line04"), "滚轮后顶部显示第 4 行：{text}");
    assert!(!text.contains("line12"), "末尾行已滚出视口：{text}");
    assert_eq!(p.message_line_scroll, 3, "渲染后仍保持滚轮位置");

    // 首尾 clamp。
    p.scroll_message_by_wheel(-100);
    assert_eq!(p.message_line_scroll, 0);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert!(text.contains("line01"), "滚到顶部显示首行：{text}");
    assert!(!text.contains("line12"), "首行到顶仍不显示末行：{text}");
    p.scroll_message_by_wheel(100);
    assert_eq!(p.message_line_scroll, 6);
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert!(text.contains("line12"), "滚到底部显示末行：{text}");

    // 编辑清除 detached，光标行重新回到视口。
    p.scroll_message_by_wheel(-100);
    p.insert_char('!');
    assert!(!p.message_scroll_detached, "编辑后恢复跟随光标");
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert!(text.contains("line12!"), "编辑后光标所在行重新可见：{text}");
    assert_eq!(p.message_line_scroll, 6);

    // 光标移动同样清除 detached 并让光标行可见。
    p.scroll_message_by_wheel(-4);
    assert!(p.message_scroll_detached);
    assert!(p.move_cursor_up());
    assert!(!p.message_scroll_detached, "移动光标后恢复跟随");
    let text = buffer_to_string(&render_panel(&mut p, &cx, 40, 30));
    assert!(text.contains("line11"), "光标移到上一行后该行可见：{text}");
    assert!(
        !text.contains("line12"),
        "光标离开末行后末行滚出视口：{text}"
    );

    // clear_message 重置滚动位置和 detached。
    p.scroll_message_by_wheel(-100);
    p.scroll_message_by_wheel(2);
    assert_eq!(p.message_line_scroll, 2);
    assert!(p.message_scroll_detached);
    p.clear_message();
    assert_eq!(p.message_line_scroll, 0);
    assert!(!p.message_scroll_detached);

    // 短消息没有可滚动的行：不会进入 detached。
    p.insert_str("one\ntwo");
    let _ = render_panel(&mut p, &cx, 40, 30);
    let cursor = p.message_cursor;
    p.scroll_message_by_wheel(3);
    assert_eq!(p.message_line_scroll, 0);
    assert!(!p.message_scroll_detached);
    assert_eq!(p.message_cursor, cursor);
}

/// 编辑器标签页接管 COMMITS 时 `commits_hidden=true`：COMMITS 离开 Tab 循环，
/// `settle_keys` / `next_stop` 不会把焦点交给隐藏的图；所有区域都收起时仍保留
/// Message 回退停止点，避免空列表取模。
#[test]
fn commits_hidden_skips_commits_stop_and_settles_without_panic() {
    let cx = ViewCx::default();
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("edit.txt", ChangeKind::Modified)],
    );
    assert!(!p.commits_hidden, "默认在侧栏显示 COMMITS");
    p.keys = KeyStop::Commits;
    p.settle_keys();
    assert_eq!(p.keys, KeyStop::Commits, "未隐藏时 Commits 是有效停止点");

    // 隐藏 COMMITS：Tab 只在 Message 与 List 间循环。
    p.commits_hidden = true;
    p.keys = KeyStop::Commits;
    p.settle_keys();
    assert_eq!(p.keys, KeyStop::Message, "隐藏后 Commits 回退到 Message");
    p.keys = p.next_stop(true);
    assert_eq!(p.keys, KeyStop::List);
    p.keys = p.next_stop(true);
    assert_eq!(p.keys, KeyStop::Message, "Tab 循环不包含隐藏的 Commits");
    p.keys = p.next_stop(false);
    assert_eq!(p.keys, KeyStop::List);
    p.keys = p.next_stop(false);
    assert_eq!(p.keys, KeyStop::Message);

    // 收起提交框：Message 离开循环，settle 回退到 List。
    p.toggle_commit_collapsed();
    p.keys = KeyStop::Commits;
    p.settle_keys();
    assert_eq!(p.keys, KeyStop::List, "折叠 Message 后回退到 List");

    // 空列表且提交框折叠：stops 为空时保留 Message 回退，next_stop 不 panic。
    let mut empty = SourceControlPanel::new();
    empty.set_status(dummy_status_with_branch("main"), Vec::new());
    empty.commits_hidden = true;
    empty.toggle_commit_collapsed();
    empty.keys = KeyStop::Commits;
    empty.settle_keys();
    assert_eq!(empty.keys, KeyStop::Message, "空面板回退到 Message");
    assert_eq!(empty.next_stop(true), KeyStop::Message);
    assert_eq!(empty.next_stop(false), KeyStop::Message);
    let _ = render_panel(&mut empty, &cx, 40, 30);
    assert_eq!(empty.keys, KeyStop::Message);

    // 详情态同样跳过隐藏的 Commits：展开消息框回到 Message，折叠后到 List。
    let mut detail = SourceControlPanel::new();
    detail.set_status(
        dummy_status_with_branch("main"),
        vec![change("edit.txt", ChangeKind::Modified)],
    );
    detail.set_detail(detail_fixture(
        vec![("abc1234", "detail message body")],
        &[("notes.txt", ChangeKind::Modified)],
    ));
    detail.commits_hidden = true;
    detail.keys = KeyStop::Commits;
    detail.settle_keys();
    assert_eq!(
        detail.keys,
        KeyStop::Message,
        "详情态隐藏 COMMITS 回退到 Message"
    );
    detail.toggle_commit_collapsed();
    detail.keys = KeyStop::Commits;
    detail.settle_keys();
    assert_eq!(detail.keys, KeyStop::List, "详情态折叠后回退到 List");
    assert_eq!(
        detail.next_stop(true),
        KeyStop::List,
        "只剩 List 时 Tab 停在 List"
    );
    assert_eq!(detail.next_stop(false), KeyStop::List);
}

/// 详情只读消息框不使用工作区滚轮入口（`scroll_message_by_wheel` 是工作区
/// 专用 no-op），详情态的滚轮由 `scroll_detail_message` 处理并按视图高度
/// clamp。
#[test]
fn detail_message_wheel_entry_ignores_workspace_scroll_helper() {
    let cx = ViewCx::default();
    let long = (1..=12)
        .map(|i| format!("detail line {i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut p = SourceControlPanel::new();
    p.set_status(dummy_status_with_branch("main"), Vec::new());
    p.set_detail(detail_fixture(vec![("abc1234", long.as_str())], &[]));
    p.detail_message_rows = Some(2);
    let _ = render_panel(&mut p, &cx, 40, 30);
    let before = p.message_line_scroll;
    p.scroll_message_by_wheel(3);
    assert_eq!(p.message_line_scroll, before, "详情态忽略工作区滚轮入口");
    assert!(!p.message_scroll_detached);

    // 详情滚轮正常滚动并 clamp 到首尾。
    assert_eq!(p.detail_message_scroll, 0);
    p.scroll_detail_message(3);
    assert_eq!(p.detail_message_scroll, 3);
    p.scroll_detail_message(100);
    assert_eq!(
        p.detail_message_scroll, 10,
        "12 行内容、视口 2 行 -> 最大滚动 10"
    );
    p.scroll_detail_message(-100);
    assert_eq!(p.detail_message_scroll, 0);
}

/// 路径辅助函数边界：目录本身、目录内路径、前缀相似但非子目录、
/// 空目录名，以及祖先目录层级。
#[test]
fn change_tree_path_helpers_edge_cases() {
    assert!(path_under_dir("docs/README.md", "docs"));
    assert!(path_under_dir("docs/guide/intro.md", "docs/guide"));
    assert!(path_under_dir("docs/", "docs"));
    assert!(path_under_dir("docs", "docs"));
    assert!(!path_under_dir("docs2/x", "docs"), "前缀相似但不是子目录");
    assert!(!path_under_dir("README.md", "docs"));
    assert!(!path_under_dir("docs", ""), "空目录名不匹配任何路径");

    assert_eq!(
        ancestor_dirs("docs/guide/intro.md"),
        vec![String::from("docs"), String::from("docs/guide")]
    );
    assert!(ancestor_dirs("root.txt").is_empty());
    assert_eq!(
        ancestor_dirs("notes/"),
        Vec::<String>::new(),
        "顶层目录条目没有祖先"
    );
    assert_eq!(ancestor_dirs("a/b/"), vec![String::from("a")]);
    assert_eq!(entry_basename("docs/guide/intro.md"), "intro.md");
    assert_eq!(entry_basename("notes/"), "notes");
    assert_eq!(entry_basename("root.txt"), "root.txt");
}

/// CHANGES tree 布局：目录按名称升序且排在文件前，同目录内文件保持输入
/// 顺序；逻辑顺序（F2/F3）与完整展开的树显示顺序一致，折叠目录只隐藏
/// 布局行而不改变逻辑顺序。
#[test]
fn changes_tree_layout_orders_dirs_and_matches_logical_order() {
    use crate::git::ChangeSection;
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("root.txt", ChangeKind::Modified),
            change("src/app/main.rs", ChangeKind::Modified),
            change("docs/guide/intro.md", ChangeKind::Modified),
            change("docs/README.md", ChangeKind::Modified),
            change("src/lib.rs", ChangeKind::Modified),
            change("z.txt", ChangeKind::StagedModified),
        ],
    );
    // 平铺：section 顺序（Staged 在 Changes 前）+ 原始条目顺序。
    assert_eq!(p.logical_entry_order(), vec![5, 0, 1, 2, 3, 4]);

    p.set_changes_view(ChangesListView::Tree);
    // tree：Staged 只有顶层 z.txt；Changes 内 docs/guide/intro.md →
    // docs/README.md → src/app/main.rs → src/lib.rs → root.txt。
    assert_eq!(p.logical_entry_order(), vec![5, 2, 3, 1, 4, 0]);

    let dir_paths: Vec<(String, usize, bool)> = p
        .list_layout()
        .iter()
        .filter_map(|line| match line {
            ListLine::Dir {
                path, depth, open, ..
            } => Some((path.clone(), *depth, *open)),
            _ => None,
        })
        .collect();
    assert_eq!(
        dir_paths,
        vec![
            (String::from("docs"), 0, true),
            (String::from("docs/guide"), 1, true),
            (String::from("src"), 0, true),
            (String::from("src/app"), 1, true),
        ]
    );
    let tree_entries: Vec<(usize, usize)> = p
        .list_layout()
        .iter()
        .filter_map(|line| match line {
            ListLine::TreeEntry { idx, depth } => Some((*idx, *depth)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tree_entries,
        vec![(5, 0), (2, 2), (3, 1), (1, 2), (4, 1), (0, 0)]
    );

    // 折叠 docs 后子树从布局隐藏，但逻辑顺序不受折叠影响。
    p.collapse_change_dir(ChangeSection::Changes, "docs");
    let visible: Vec<(usize, usize)> = p
        .list_layout()
        .iter()
        .filter_map(|line| match line {
            ListLine::TreeEntry { idx, depth } => Some((*idx, *depth)),
            _ => None,
        })
        .collect();
    assert_eq!(visible, vec![(5, 0), (1, 2), (4, 1), (0, 0)]);
    assert_eq!(p.logical_entry_order(), vec![5, 2, 3, 1, 4, 0]);

    // 折叠 section 后逻辑顺序仍按 section + tree 顺序，不丢条目。
    p.collapse_section(ChangeSection::Staged);
    assert_eq!(p.logical_entry_order(), vec![5, 2, 3, 1, 4, 0]);
}

/// tree 下上下移动经过目录行和文件行；折叠子目录时若选中项在子树内，
/// 选中改落目录行；切回平铺时目录折算为该目录下第一个文件；切到 tree
/// 时展开选中文件的祖先目录。
#[test]
fn changes_tree_selection_move_collapse_and_view_switch_conversion() {
    use crate::git::ChangeSection;
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("root.txt", ChangeKind::Modified),
            change("src/app/main.rs", ChangeKind::Modified),
            change("docs/guide/intro.md", ChangeKind::Modified),
            change("docs/README.md", ChangeKind::Modified),
            change("src/lib.rs", ChangeKind::Modified),
        ],
    );
    p.set_changes_view(ChangesListView::Tree);
    // 选中 docs/guide/intro.md；向上经过 docs/guide 与 docs 目录行到达首行。
    p.select_only(2);
    assert!(p.move_selection(true));
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("docs/guide")))
    );
    assert_eq!(p.selected_change, None);
    assert!(p.move_selection(true));
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("docs")))
    );
    assert!(
        !p.move_selection(true),
        "首行目录再向上到达列表开头，返回 false 交给调用方"
    );
    // 向下依次经过 docs/guide 目录 → intro.md → README.md → src 目录 →
    // src/app 目录 → main.rs → lib.rs → root.txt。
    let steps = [
        (Some("docs/guide"), None),
        (None, Some(2)),
        (None, Some(3)),
        (Some("src"), None),
        (Some("src/app"), None),
        (None, Some(1)),
        (None, Some(4)),
        (None, Some(0)),
    ];
    for (dir, entry) in steps {
        assert!(p.move_selection(false));
        assert_eq!(
            p.selected_dir,
            dir.map(|d| (ChangeSection::Changes, d.to_string()))
        );
        assert_eq!(p.selected_change, entry);
        assert_eq!(p.selected_dir.is_some(), entry.is_none(), "文件/目录选中互斥");
    }
    assert!(p.move_selection(false), "末行向下保持不动但返回 true");
    assert_eq!(p.selected_change, Some(0));

    // 选中 docs 目录折叠后仍在目录行；子目录不可见，向下跳过隐藏子树到 src。
    p.select_change_dir(ChangeSection::Changes, "docs");
    p.toggle_change_dir(ChangeSection::Changes, "docs");
    assert!(p.change_dir_collapsed(ChangeSection::Changes, "docs"));
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("docs")))
    );
    assert!(!p.dir_visible(ChangeSection::Changes, "docs/guide"));
    assert!(p.dir_visible(ChangeSection::Changes, "docs"));
    assert!(p.move_selection(false));
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("src")))
    );

    // 展开 docs 后选中 docs/guide/intro.md 再折叠 docs：选中改为 docs 目录行。
    p.expand_change_dir(ChangeSection::Changes, "docs");
    p.select_only(2);
    p.collapse_change_dir(ChangeSection::Changes, "docs");
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("docs")))
    );
    assert_eq!(p.selected_change, None);
    assert!(!p.dir_visible(ChangeSection::Changes, "docs/guide"));

    // 折叠整个 CHANGES section 后连目录行也不再可见。
    p.collapse_section(ChangeSection::Changes);
    assert!(!p.dir_visible(ChangeSection::Changes, "docs"));
    p.expand_section(ChangeSection::Changes);
    assert!(p.dir_visible(ChangeSection::Changes, "docs"));

    // tree 切回平铺：选中的 docs 目录折算为该目录下第一个文件
    // （entries 原始顺序 idx 2），多选同步到该文件。
    p.expand_change_dir(ChangeSection::Changes, "docs");
    p.select_change_dir(ChangeSection::Changes, "docs");
    p.set_changes_view(ChangesListView::Flat);
    assert_eq!(p.selected_change, Some(2));
    assert_eq!(p.selected_dir, None);
    assert_eq!(p.multi_selection.iter().copied().collect::<Vec<_>>(), vec![2]);

    // 在平铺下折叠 src；选中 src/lib.rs 后切回 tree，应展开其祖先目录
    // src，使选中文件在树中可见。
    p.collapse_change_dir(ChangeSection::Changes, "src");
    assert!(p.change_dir_collapsed(ChangeSection::Changes, "src"));
    p.select_only(4);
    p.set_changes_view(ChangesListView::Tree);
    assert!(!p.change_dir_collapsed(ChangeSection::Changes, "src"));
    assert!(p.dir_visible(ChangeSection::Changes, "src"));
    assert_eq!(p.selected_change, Some(4));
    assert_eq!(p.selected_dir, None);
}

/// 详情 CHANGES 也跟随 tree 显示方式：目录/文件行走查、目录选中与折叠、
/// 折叠整个 CHANGES 后目录不可见；切回平铺时详情目录折算为第一个文件；
/// 切到 tree 时展开选中详情文件的祖先目录。
#[test]
fn detail_tree_layout_selection_collapse_and_view_conversion() {
    use crate::git::ChangeSection;
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("work.txt", ChangeKind::Modified)],
    );
    p.set_detail(detail_fixture(
        vec![("abc1234", "subject")],
        &[
            ("root.txt", ChangeKind::CommittedModified),
            ("src/app/main.rs", ChangeKind::CommittedModified),
            ("docs/guide/intro.md", ChangeKind::CommittedModified),
            ("docs/README.md", ChangeKind::CommittedModified),
            ("src/lib.rs", ChangeKind::CommittedModified),
        ],
    ));
    assert_eq!(
        p.logical_detail_entry_order(),
        vec![0, 1, 2, 3, 4],
        "平铺按 detail.entries 原序"
    );
    p.set_changes_view(ChangesListView::Tree);
    assert_eq!(p.logical_detail_entry_order(), vec![2, 3, 1, 4, 0]);

    // 重新装载同一条目列表（仍保持 tree）后，详情焦点进入列表时无选中，
    // 选中第一行 docs 目录行。
    let saved = p.detail.clone().unwrap();
    p.set_detail(saved);
    assert!(p.focus_list());
    assert_eq!(p.keys, KeyStop::List);
    assert_eq!(p.detail_selected_dir.as_deref(), Some("docs"));
    assert_eq!(p.detail_selected, None);

    // 向下依次经过 docs/guide 目录 → intro.md → README.md → src 目录 →
    // src/app 目录 → main.rs → lib.rs → root.txt。
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected_dir.as_deref(), Some("docs/guide"));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected, Some(2));
    assert_eq!(p.detail_selected_dir, None);
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected, Some(3));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected_dir.as_deref(), Some("src"));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected_dir.as_deref(), Some("src/app"));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected, Some(1));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected, Some(4));
    assert!(p.move_selection(false));
    assert_eq!(p.detail_selected, Some(0));
    assert!(
        p.move_selection(false),
        "详情 tree 末行向下保持不动但返回 true"
    );
    assert_eq!(p.detail_selected, Some(0));

    // 选中 docs/guide/intro.md 后折叠 docs：选中改为 docs 目录行。
    p.detail_selected = Some(2);
    p.detail_selected_dir = None;
    p.collapse_change_dir(ChangeSection::Changes, "docs");
    assert_eq!(p.detail_selected_dir.as_deref(), Some("docs"));
    assert_eq!(p.detail_selected, None);
    assert!(p.change_dir_collapsed(ChangeSection::Changes, "docs"));
    assert!(!p.dir_visible(ChangeSection::Changes, "docs/guide"));
    assert!(p.dir_visible(ChangeSection::Changes, "docs"));
    // 折叠整个 CHANGES 后目录也不可见。
    p.collapse_section(ChangeSection::Changes);
    assert!(!p.dir_visible(ChangeSection::Changes, "docs"));
    p.expand_section(ChangeSection::Changes);
    assert!(p.dir_visible(ChangeSection::Changes, "docs"));

    // tree 切回平铺：选中的 docs 目录折算为详情 entries 中该目录下第一个
    // 文件（idx 2）。
    p.set_changes_view(ChangesListView::Flat);
    assert_eq!(p.detail_selected, Some(2));
    assert_eq!(p.detail_selected_dir, None);

    // 平铺下折叠 src，再选中 src/lib.rs（idx 4）切到 tree：祖先目录 src 展开。
    p.collapse_change_dir(ChangeSection::Changes, "src");
    p.detail_selected = Some(4);
    p.set_changes_view(ChangesListView::Tree);
    assert!(!p.change_dir_collapsed(ChangeSection::Changes, "src"));
    assert!(p.dir_visible(ChangeSection::Changes, "src"));
    assert_eq!(p.detail_selected, Some(4));

    // 切换详情清掉目录选中；退出详情也清掉。
    p.detail_selected_dir = Some(String::from("docs"));
    p.set_detail(detail_fixture(
        vec![("def5678", "next")],
        &[("docs/a.md", ChangeKind::CommittedModified)],
    ));
    assert_eq!(p.detail_selected_dir, None);
    p.detail_selected_dir = Some(String::from("docs"));
    p.clear_detail();
    assert_eq!(p.detail_selected_dir, None);
}

/// 工作区刷新后选中的目录若仍存在则保留，若目录下已没有条目则清除。
#[test]
fn changes_tree_refresh_keeps_or_clears_selected_dir() {
    use crate::git::ChangeSection;
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("docs/README.md", ChangeKind::Modified),
            change("root.txt", ChangeKind::Modified),
        ],
    );
    p.set_changes_view(ChangesListView::Tree);
    p.select_change_dir(ChangeSection::Changes, "docs");
    p.set_status(
        dummy_status_with_branch("main"),
        vec![
            change("docs/guide/intro.md", ChangeKind::Modified),
            change("root.txt", ChangeKind::Modified),
        ],
    );
    assert_eq!(
        p.selected_dir,
        Some((ChangeSection::Changes, String::from("docs"))),
        "目录下仍有新文件时保留选中"
    );
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("root.txt", ChangeKind::Modified)],
    );
    assert_eq!(p.selected_dir, None, "目录消失后清除选中");
}

/// CHANGES 标题行右侧显示方式图标：按钮表示点击后的目标视图——平铺
/// 画 tree 图标 `T`、tree 画平铺图标 `F`，位于 `↑` 左侧；
/// 宽 15 列起三按钮都画，12..15 列只画 `↑ ↓`，更窄都不画（命中区为空）。
#[test]
fn changes_header_toggle_icon_hit_rect_and_width_thresholds() {
    assert_eq!(CHANGES_FLAT_ICON, 'F', "平铺图标为 F");
    assert_eq!(CHANGES_TREE_ICON, 'T', "tree 图标为 T");
    let cx = ViewCx::default();
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("a.txt", ChangeKind::Modified)],
    );
    // 默认平铺：按钮指向 tree，画 T。
    let buf = render_panel(&mut p, &cx, 40, 30);
    let toggle = p.changes_view_btn;
    let prev = p.changes_prev_btn;
    let next = p.changes_next_btn;
    assert_eq!((toggle.width, prev.width, next.width), (1, 1, 1));
    assert_eq!(
        buf[(toggle.x, toggle.y)].symbol(),
        CHANGES_TREE_ICON.to_string().as_str()
    );
    assert_eq!(buf[(prev.x, prev.y)].symbol(), "\u{2191}");
    assert_eq!(buf[(next.x, next.y)].symbol(), "\u{2193}");
    assert_eq!(toggle.x + 2, prev.x, "切换图标空一格在 ↑ 左侧");
    assert_eq!(prev.x + 2, next.x, "↑ 与 ↓ 空一格");
    assert!(p.click_changes_view_toggle(toggle.x, toggle.y));
    assert!(!p.click_changes_view_toggle(prev.x, prev.y));
    assert!(p.click_changes_prev(prev.x, prev.y));
    assert!(p.click_changes_next(next.x, next.y));

    // 切到 tree 后同一位置画平铺图标 F，命中区仍可点。
    p.toggle_changes_view();
    let buf = render_panel(&mut p, &cx, 40, 30);
    let toggle_tree = p.changes_view_btn;
    assert_eq!(
        buf[(toggle_tree.x, toggle_tree.y)].symbol(),
        CHANGES_FLAT_ICON.to_string().as_str()
    );
    assert_eq!(toggle_tree, toggle, "两种模式的切换图标占同一位置");
    assert!(p.click_changes_view_toggle(toggle_tree.x, toggle_tree.y));

    // 宽度阈值：以列表绘制宽度（这里的单条目无滚动条，等于 last_list_area
    // 宽度）为准，>=15 三按钮；12..15 仅 ↑↓；<12 全无。
    for width in 10..=25u16 {
        let _ = render_panel(&mut p, &cx, width, 30);
        let w = p.last_list_area.width;
        let got = (
            p.changes_view_btn.width,
            p.changes_prev_btn.width,
            p.changes_next_btn.width,
        );
        if w >= 15 {
            assert_eq!(got, (1, 1, 1), "列表宽度 {w} 应显示三个按钮");
        } else if w >= 12 {
            assert_eq!(got, (0, 1, 1), "列表宽度 {w} 只显示 ↑ ↓");
        } else {
            assert_eq!(got, (0, 0, 0), "列表宽度 {w} 不显示按钮");
        }
    }
}

/// 详情态 CHANGES 标题行同样绘制切换图标与 `↑ ↓`（宽 15 列起），并可通过
/// dir_at_y 命中目录行、通过 entry_at_y 命中文件行（tree 下只显示文件名）。
#[test]
fn detail_tree_renders_dir_rows_and_click_hit_testing() {
    let cx = ViewCx::default();
    let mut p = SourceControlPanel::new();
    p.set_status(
        dummy_status_with_branch("main"),
        vec![change("work.txt", ChangeKind::Modified)],
    );
    p.set_detail(detail_fixture(
        vec![("abc1234", "subject")],
        &[
            ("docs/guide/intro.md", ChangeKind::CommittedModified),
            ("docs/README.md", ChangeKind::CommittedModified),
            ("root.txt", ChangeKind::CommittedModified),
        ],
    ));
    p.set_changes_view(ChangesListView::Tree);
    let buf = render_panel(&mut p, &cx, 60, 34);
    assert_eq!(p.changes_view_btn.width, 1, "详情态绘制切换图标");
    assert_eq!(p.changes_prev_btn.width, 1);
    assert_eq!(p.changes_next_btn.width, 1);
    assert_eq!(
        buf[(p.changes_view_btn.x, p.changes_view_btn.y)].symbol(),
        CHANGES_FLAT_ICON.to_string().as_str(),
        "详情 tree 模式下按钮指向平铺列表，画 F"
    );

    // 详情 CHANGES 列表从标题下一行起：第一行 docs 目录、下一行 docs/guide
    // 目录、第三行 intro.md 文件。
    let list = p.last_list_area;
    let rows_y = list.y + 1;
    assert_eq!(p.dir_at_y(rows_y).map(|(_, path)| path), Some(String::from("docs")));
    assert_eq!(
        p.dir_at_y(rows_y + 1).map(|(_, path)| path),
        Some(String::from("docs/guide"))
    );
    assert_eq!(p.entry_at_y(rows_y), None, "目录行不命中文件条目");
    assert_eq!(p.entry_at_y(rows_y + 2), Some(0), "文件行命中其条目索引");
    // 目录折叠后 intro.md 行消失，原本第三行落空。
    p.collapse_change_dir(ChangeSection::Changes, "docs");
    let buf = render_panel(&mut p, &cx, 60, 34);
    let screen = buffer_to_string(&buf);
    assert!(!screen.contains("intro.md"), "折叠 docs 后隐藏其下文件");
    assert!(!screen.contains("README.md"));
    assert!(screen.contains("root.txt"));
    let list = p.last_list_area;
    assert_eq!(
        p.dir_at_y(list.y + 1).map(|(_, path)| path),
        Some(String::from("docs")),
        "折叠后 docs 目录行仍在"
    );
    assert_eq!(p.entry_at_y(list.y + 1), None);
    assert_eq!(p.entry_at_y(list.y + 2), Some(2), "root.txt 上移一行");
}
