//! Vim-style modal editing.

use super::*;

/// #862: ex `:line` jumps to a 1-based line, while `:q`/`:qa` prompt on
/// unsaved changes and `:q!`/`:qa!` discard without asking.
#[test]
fn vim_ex_commands_goto_and_quit_prompting() {
    let (mut app, _t) = vim_app("l1\nl2\nl3\nl4");
    type_char(&mut app, ':');
    type_char(&mut app, '3');
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 2, ":3 jumps to line 3");

    let (mut app, tmp) = vim_app("one\n");
    let f = tmp.path().join("buf.txt");
    app.editor.lines[0] = String::from("edited");
    app.editor.dirty = true;
    app.vim_run_ex("qa");
    assert!(!app.quit);
    assert_eq!(app.pending_unsaved, Some(UnsavedExit::Quit));
    app.cancel_unsaved();
    app.vim_run_ex("q");
    assert!(matches!(
        app.pending_unsaved,
        Some(UnsavedExit::CloseTab { .. })
    ));
    app.cancel_unsaved();
    app.vim_run_ex("qa!");
    assert!(app.quit, ":qa! quits without asking");
    app.quit = false;
    app.vim_run_ex("q!");
    assert_eq!(app.pending_unsaved, None);
    assert_eq!(app.editor.path, None, ":q! closed the tab");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\n");
}

/// `:vs[plit]` and `:sp[lit]` accept Vim's abbreviations: `:vsp` (and the
/// other prefixes) make a side-by-side split, `:sp` (and its prefixes) a
/// top/bottom split. A file argument opens in the new focused group, leaving
/// the original group on its file, and malformed spellings stay unknown.
#[test]
fn vim_ex_vsplit_and_split_abbreviations() {
    use crate::app::editor_layout::SplitDir;
    for abbr in ["vs", "vsp", "vspl", "vspli", "vsplit"] {
        let (mut app, _t) = vim_app("left\n");
        app.vim_run_ex(abbr);
        assert_eq!(app.editor_layout.leaf_count(), 2, ":{abbr} splits");
        assert_eq!(
            app.editor_layout.root_split_dir(),
            Some(SplitDir::Horizontal),
            ":{abbr} creates a side-by-side split"
        );
        assert_eq!(
            app.editor_layout.active_dfs_index(),
            1,
            ":{abbr} focuses the new right group"
        );
    }
    for abbr in ["sp", "spl", "spli", "split"] {
        let (mut app, _t) = vim_app("left\n");
        app.vim_run_ex(abbr);
        assert_eq!(app.editor_layout.leaf_count(), 2, ":{abbr} splits");
        assert_eq!(
            app.editor_layout.root_split_dir(),
            Some(SplitDir::Vertical),
            ":{abbr} creates a top/bottom split"
        );
        assert_eq!(
            app.editor_layout.active_dfs_index(),
            1,
            ":{abbr} focuses the new lower group"
        );
    }

    let (mut app, tmp) = vim_app("left\n");
    let left_path = app.editor.path.clone().unwrap();
    let right_path = tmp.path().join("right.txt");
    std::fs::write(&right_path, "right\n").unwrap();
    app.vim_run_ex(&format!("vsp {}", right_path.display()));
    assert_eq!(app.editor_layout.leaf_count(), 2);
    assert_eq!(
        app.editor_layout.root_split_dir(),
        Some(SplitDir::Horizontal)
    );
    assert_eq!(app.editor_layout.active_dfs_index(), 1);
    assert_eq!(app.editor.path.as_deref(), Some(right_path.as_path()));
    let left_group = app.editor_layout.group_ref_at_dfs(0).expect("left group");
    assert_eq!(
        left_group.editors[left_group.active_index()].path.as_deref(),
        Some(left_path.as_path())
    );

    let (mut app, tmp) = vim_app("left\n");
    let left_path = app.editor.path.clone().unwrap();
    let right_path = tmp.path().join("right.txt");
    std::fs::write(&right_path, "right\n").unwrap();
    app.vim_run_ex(&format!("sp {}", right_path.display()));
    assert_eq!(app.editor_layout.leaf_count(), 2);
    assert_eq!(app.editor_layout.root_split_dir(), Some(SplitDir::Vertical));
    assert_eq!(app.editor_layout.active_dfs_index(), 1);
    assert_eq!(app.editor.path.as_deref(), Some(right_path.as_path()));
    let top_group = app.editor_layout.group_ref_at_dfs(0).expect("top group");
    assert_eq!(
        top_group.editors[top_group.active_index()].path.as_deref(),
        Some(left_path.as_path())
    );

    let (mut app, _t) = vim_app("left\n");
    app.vim_run_ex("vspx");
    assert_eq!(app.status, "Unknown command: vspx");
    assert_eq!(app.editor_layout.leaf_count(), 1);

    // 无磁盘路径的未保存缓冲执行 :vsp / :sp 带文件参数时，分屏失败不得覆盖当前缓冲或提示。
    let (mut app, tmp) = vim_app("left\n");
    let right_path = tmp.path().join("right.txt");
    std::fs::write(&right_path, "right\n").unwrap();
    app.vim_run_ex("enew");
    app.editor.lines = vec![String::from("unsaved")];
    for verb in ["vsp", "sp"] {
        app.vim_run_ex(&format!("{verb} {}", right_path.display()));
        assert_eq!(app.status, "Cannot split: save the file first");
        assert_eq!(app.editor_layout.leaf_count(), 1);
        assert!(app.editor.path.is_none());
        assert_eq!(app.editor.lines, vec![String::from("unsaved")]);
    }
}

/// Normal-mode vertical/end motions, sticky column across short lines, and
/// unmapped/unsupported keys (`.`, #934).
#[test]
fn vim_normal_motions_and_unmapped_keys() {
    // j and k stop at the first and last line without moving along it.
    let (_tmp, mut app) = app_with_run_script();
    app.vim.enabled = true;
    let last = app.editor.lines.len() - 1;
    app.editor.cursor_row = last;
    app.editor.cursor_col = 1;
    type_char(&mut app, 'j');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (last, 1));
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 3;
    type_char(&mut app, 'k');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 3));

    // G and gg jump between document ends.
    let (mut app, _t) = vim_app("one\ntwo\nthree");
    app.handle_key(key(KeyCode::Char('G'), KeyModifiers::SHIFT))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 2);
    type_keys(&mut app, "gg");
    assert_eq!(app.editor.cursor_row, 0);

    // j/k carry the target column across short lines; horizontal `l` clears it.
    let long = "abcdefghijklmnopqrstuvwxyz";
    let mut app = editor_app_with_lines(&[long, "abc", long]);
    app.vim.enabled = true;
    app.editor.cursor_col = 20;
    // Normal mode stops on the last character of the short line (#1041).
    type_char(&mut app, 'j');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 2));
    type_char(&mut app, 'j');
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (2, 20),
        "Vim j must keep the carried column across a short line"
    );
    type_char(&mut app, 'k');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 2));
    type_char(&mut app, 'k');
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (0, 20),
        "Vim k must keep the carried column across a short line"
    );
    type_char(&mut app, 'j');
    type_char(&mut app, 'l');
    type_char(&mut app, 'j');
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (2, 2),
        "horizontal Vim motion must drop the carried column"
    );

    // Unmapped letters are swallowed, and `.` repeats the last change.
    let (mut app, _t) = vim_app("a\nb\nc");
    type_char(&mut app, 'Q');
    assert_eq!(app.editor.lines, ["a", "b", "c"]);
    type_keys(&mut app, "dd.");
    assert_eq!(app.editor.lines, ["c"], "dd then . deletes the next line");
}

/// #1041: in Normal and Visual mode the cursor never lands past the last
/// character (`len - 1`, or `0` on an empty line), `$` keeps a sticky
/// end-of-line goal across `j`/`k`, and operators preserve inclusive `$`
/// (`d$`/`c$`/`y$`) and exclusive `0`/`^` (`$d0`, `$d^`).
/// 在单独栈帧里构造 `vim_app`：把这个多场景测试里每个 `vim_app` 的
/// `App` 栈槽移出测试函数帧，否则 debug 构建下多份 `App` 会超过测试线程
/// 的 2 MiB 栈上限。
fn with_vim_app(content: &str, check: impl FnOnce(&mut App)) {
    let (mut app, _t) = vim_app(content);
    check(&mut app);
}

#[test]
fn vim_normal_mode_eol_clamp_and_sticky_dollar() {
    let fixture =
        "def compute_total(items, tax_rate=0.2):\n    total = sum(items)\n    return total\n";

    // `$` and `50l` land on the last char (`:` at col 38), never col 39.
    with_vim_app(fixture, |app| {
        type_char(app, '$');
        assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 38));
        type_char(app, '0');
        type_keys(app, "50l");
        assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 38));
    });

    // `$x` deletes `:` and clamps onto `)`; a second `x` deletes `)`.
    with_vim_app(fixture, |app| {
        type_keys(app, "$x");
        assert_eq!(
            app.editor.lines[0],
            "def compute_total(items, tax_rate=0.2)"
        );
        assert_eq!(app.editor.cursor_col, 37);
        type_char(app, 'x');
        assert_eq!(app.editor.lines[0], "def compute_total(items, tax_rate=0.2");
        assert_eq!(app.editor.cursor_col, 36);
    });

    // `j$d0` keeps `)`, `j$d^` keeps `    )` (0 and ^ are exclusive).
    with_vim_app(fixture, |app| {
        type_keys(app, "j$d0");
        assert_eq!(app.editor.lines[1], ")");
    });
    with_vim_app(fixture, |app| {
        type_keys(app, "j$d^");
        assert_eq!(app.editor.lines[1], "    )");
    });

    // `j$bdw` deletes `items` and keeps `)` without joining line 3.
    with_vim_app(fixture, |app| {
        type_keys(app, "j$bdw");
        assert_eq!(app.editor.lines[1], "    total = sum()");
        assert_eq!(app.editor.lines[2], "    return total");
    });

    // `2G$k` and `$` across shorter/empty lines preserve sticky EOL.
    with_vim_app(
        "def compute_total(items, tax_rate=0.2):\n    total = sum(items)\n\nshort\na longer bottom line!!",
        |app| {
            type_keys(app, "2G$k");
            assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 38));
            type_keys(app, "jjjj");
            assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (4, 21));
            type_keys(app, "kj");
            assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (4, 21));
            // A horizontal motion clears the sticky EOL goal.
            type_keys(app, "khj");
            assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (4, 3));
        },
    );
}

#[test]
fn vim_inclusive_operators_at_end_of_line() {
    // `d$`, `c$`, `dl` on the last char, and `v$d` stay inclusive/complete.
    with_vim_app("hello world", |app| {
        type_keys(app, "wd$");
        assert_eq!(app.editor.lines, vec!["hello "]);
        assert_eq!(app.editor.cursor_col, 5);
    });
    with_vim_app("hello world", |app| {
        type_keys(app, "wc$rust");
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.editor.lines, vec!["hello rust"]);
        assert_eq!(app.editor.cursor_col, 9);
    });
    with_vim_app("abc", |app| {
        type_keys(app, "$dl");
        assert_eq!(app.editor.lines, vec!["ab"]);
        assert_eq!(app.editor.cursor_col, 1);
    });
    with_vim_app("hello", |app| {
        type_keys(app, "0v$");
        assert_eq!(app.editor.cursor_col, 4, "cursor lands on 'o', not past it");
        assert_eq!(
            app.editor.selection_text(),
            "hello",
            "0v$ highlights the entire line inclusively"
        );
        type_char(app, 'd');
        assert_eq!(app.editor.lines, vec![""]);
        assert_eq!(app.editor.cursor_col, 0);
    });
    with_vim_app("hello", |app| {
        type_keys(app, "$v0");
        assert_eq!(app.editor.cursor_col, 0);
        assert_eq!(
            app.editor.selection_text(),
            "hello",
            "$v0 highlights the entire line inclusively"
        );
    });
    with_vim_app("abc", |app| {
        type_keys(app, "v$d");
        assert_eq!(app.editor.lines, vec![""]);
        assert_eq!(app.editor.cursor_col, 0);
    });
}

#[test]
fn vim_eol_preserves_grapheme_clusters() {
    // Multi-code-point trailing grapheme clusters (`cafe\u{0301}`, emoji with
    // skin tone) are never split by Normal-mode EOL clamping, `$`, `i`/`a`,
    // `x`, `d$`, `dl`, or `v$d` (#1041).
    with_vim_app("cafe\u{0301}", |app| {
        app.toggle_vim_mode();
        app.editor.cursor_col = app.editor.lines[0].chars().count();
        app.toggle_vim_mode();
        assert_eq!(app.editor.cursor_col, 3);
        type_keys(app, "iX");
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.editor.lines[0], "cafXe\u{0301}");
    });
    with_vim_app("cafe\u{0301}", |app| {
        type_keys(app, "$aX");
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.editor.lines[0], "cafe\u{0301}X");
    });
    with_vim_app("cafe\u{0301}", |app| {
        type_keys(app, "$x");
        assert_eq!(app.editor.lines[0], "caf");
        assert_eq!(app.editor.cursor_col, 2);
    });
    with_vim_app("a\u{1f44d}\u{1f3fd}", |app| {
        type_keys(app, "$");
        assert_eq!(app.editor.cursor_col, 1);
        type_keys(app, "d$");
        assert_eq!(app.editor.lines[0], "a");
        assert_eq!(app.editor.cursor_col, 0);
    });
    with_vim_app("cafe\u{0301}", |app| {
        type_keys(app, "v$d");
        assert_eq!(app.editor.lines[0], "");
        assert_eq!(app.editor.cursor_col, 0);
    });
}

/// #1041 review: `p` after `$` puts the text after the whole last cluster,
/// so a trailing `e` + combining accent stays one letter.
#[test]
fn vim_put_after_dollar_keeps_a_trailing_cluster_whole() {
    let (mut app, _t) = vim_app("cafe\u{0301}");
    app.clipboard_reader = || Some(String::from("X"));
    type_keys(&mut app, "$p");
    assert_eq!(app.editor.lines[0], "cafe\u{0301}X");

    let (mut app, _t) = vim_app("abc");
    app.clipboard_reader = || Some(String::from("X"));
    type_keys(&mut app, "$p");
    assert_eq!(app.editor.lines[0], "abcX");
    type_keys(&mut app, "0p");
    assert_eq!(app.editor.lines[0], "aXbcX");
}

/// #1041 review: a count far past what the line or buffer holds ends with
/// the line or buffer, instead of spinning through the rest of the count
/// and freezing the editor.
#[test]
fn vim_huge_counts_stop_at_the_end_of_the_line_or_buffer() {
    let (mut app, _t) = vim_app("abc\nnext");
    app.clipboard_reader = || None;
    type_keys(&mut app, "999999999999x");
    assert_eq!(app.editor.lines, vec!["", "next"]);
    assert_eq!(app.editor.cursor_col, 0);
    type_keys(&mut app, "jp");
    assert_eq!(app.editor.lines[1], "nabcext", "x copied what it deleted");

    // Counted `x` steps by cluster: `2x` takes the accented `e` whole.
    let (mut app, _t) = vim_app("e\u{0301}bc");
    type_keys(&mut app, "2x");
    assert_eq!(app.editor.lines[0], "c");

    let (mut app, _t) = vim_app("one line");
    type_keys(&mut app, "999999999999$");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 7));

    // A count within reach still moves down that many lines first.
    let (mut app, _t) = vim_app("ab\ncdef\ngh");
    type_keys(&mut app, "2$");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 3));
    type_keys(&mut app, "gg5$");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 1));
}

/// #1041 review: counted `x` deletes exactly the text it copies, in one
/// undo step. On `🇦x🇧🇨`, `l2x` takes `x` and the flag `🇧🇨`. Deleting
/// one cluster at a time paired `🇦` with `🇧` once `x` was gone, so the
/// second step took only `🇧`, leaving `🇦🇨` while the copy held `x🇧🇨`.
#[test]
fn vim_counted_x_deletes_exactly_what_it_copies() {
    let line = "\u{1f1e6}x\u{1f1e7}\u{1f1e8}";
    let (mut app, _t) = vim_app(line);
    type_keys(&mut app, "l2x");
    assert_eq!(
        crate::clipboard::last_copy().as_deref(),
        Some("x\u{1f1e7}\u{1f1e8}")
    );
    assert_eq!(app.editor.lines[0], "\u{1f1e6}");
    assert_eq!(app.editor.cursor_col, 0);
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines[0], line, "one undo step restores it all");

    // Plain text too: `3x` is one undo step, not one per character.
    let (mut app, _t) = vim_app("abcdef");
    type_keys(&mut app, "l3xu");
    assert_eq!(app.editor.lines[0], "abcdef");
}

/// #1041 review: counted `l` and `h` on a long line of multi-code-point
/// clusters land on cluster starts and walk the line once, not once per
/// step.
#[test]
fn vim_counted_h_and_l_cross_long_unicode_lines() {
    let line = "e\u{0301}".repeat(100_000);
    let (mut app, _t) = vim_app(&line);
    type_keys(&mut app, "99998l");
    assert_eq!(app.editor.cursor_col, 2 * 99_998);
    type_keys(&mut app, "1000000l");
    assert_eq!(
        app.editor.cursor_col,
        2 * 99_999,
        "stops on the last cluster"
    );
    type_keys(&mut app, "3h");
    assert_eq!(app.editor.cursor_col, 2 * 99_996);
    type_keys(&mut app, "1000000h");
    assert_eq!(app.editor.cursor_col, 0);
}

/// #255: `q<reg>…q` records, `@<reg>`/`@@`/`N@<reg>` replay, and counts
/// before opening or closing `q` are discarded rather than leaking.
#[test]
fn vim_macro_record_replay_and_counts() {
    // Record, replay via `@a`, and repeat via `@@`.
    let (mut app, tmp) = vim_app("one\ntwo\nthree\n");
    app.macros_path = tmp.path().join("macros.json");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "qa");
    assert_eq!(
        app.macro_recording.as_ref().and_then(|r| r.register),
        Some('a'),
        "qa remembers the target register for the status badge"
    );
    type_keys(&mut app, "IX");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "jq");
    assert!(app.macro_recording.is_none(), "closing q stops recording");
    assert_eq!(app.editor.lines[0], "Xone");
    type_keys(&mut app, "@a");
    assert_eq!(app.editor.lines[1], "Xtwo", "@a replays the register");
    type_keys(&mut app, "@@");
    assert_eq!(app.editor.lines[2], "Xthree", "@@ repeats the last macro");

    // Counted replay `3@z`.
    let (mut app, tmp) = vim_app("a\nb\nc\nd\n");
    app.macros_path = tmp.path().join("macros.json");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "qzIX");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "jq");
    type_keys(&mut app, "3@z");
    assert_eq!(
        (
            app.editor.lines[1].as_str(),
            app.editor.lines[2].as_str(),
            app.editor.lines[3].as_str()
        ),
        ("Xb", "Xc", "Xd"),
        "3@z ran the macro three times"
    );

    // Counts before opening `q` or closing `q` must be discarded.
    let (mut app, tmp) = vim_app("aaaa\nbbbb\ncccc\ndddd\neeee\n");
    app.macros_path = tmp.path().join("macros.json");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "3qa");
    type_char(&mut app, 'j');
    assert_eq!(
        app.editor.cursor_row, 1,
        "stale count before qa must not leak into recording"
    );
    type_keys(&mut app, "3q");
    assert!(
        app.macro_recording.is_none(),
        "3q still stops the recording"
    );
    type_char(&mut app, 'j');
    assert_eq!(
        app.editor.cursor_row, 2,
        "discarded count on closing 3q must not leak to the next motion"
    );
}

/// Normal-mode delete operators, counts, motions, and inner-word text objects.
#[test]
fn vim_delete_operators_and_text_objects() {
    let cases: [(&str, &str, &str, &[&str]); 7] = [
        ("dd", "alpha\nbeta\ngamma", "dd", &["beta", "gamma"]),
        ("2dd", "a\nb\nc\nd", "2dd", &["c", "d"]),
        ("x", "hello", "x", &["ello"]),
        ("dw", "foo bar", "dw", &["bar"]),
        ("de", "foo bar", "de", &[" bar"]),
        ("diw", "foo bar baz", "diw", &[" bar baz"]),
        ("wd$", "hello world", "wd$", &["hello "]),
    ];
    for (label, initial, keys, want) in cases {
        let (mut app, _t) = vim_app(initial);
        type_keys(&mut app, keys);
        assert_eq!(app.editor.lines, want, "{label}");
    }
}

/// #934: `cw` on a word changes it up to its end and keeps the blank after
/// it, as Vim's `ce`; on a word's last letter it changes only that letter,
/// a count spans that many words, and on a blank it is still `dw`'s span.
#[test]
fn vim_cw_keeps_the_blank_after_the_word() {
    for (start, keys, want) in [
        (0, "cwONE", "ONE two three"),
        (2, "cwE", "onE two three"),
        (0, "2cwX", "X three"),
        (3, "cwX", "oneXtwo three"),
    ] {
        let (mut app, _t) = vim_app("one two three");
        app.editor.cursor_col = start;
        type_keys(&mut app, keys);
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.editor.lines, [want], "{keys} from column {start}");
    }
}

/// #934: a change and its Insert session are one undo step, an edit after
/// `Esc` undoes separately without leaving a stale selection, and `Esc` on
/// another tab closes the original tab's change session too.
#[test]
fn vim_undo_groups_changes_and_closes_on_esc_across_tabs() {
    for keys in ["wciwTWO", "cwONE", "ccNEW", "oNEW", "iA\rB"] {
        let (mut app, _t) = vim_app("one two three\nsecond line");
        for c in keys.chars() {
            let code = if c == '\r' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            };
            app.handle_key(key(code, KeyModifiers::NONE)).unwrap();
        }
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        type_char(&mut app, 'u');
        assert_eq!(
            app.editor.lines,
            ["one two three", "second line"],
            "one u after {keys}"
        );
    }

    // Negative: an edit after Esc is its own undo step, and undoing the
    // change leaves no selection behind.
    let (mut app, _t) = vim_app("one two");
    type_keys(&mut app, "cwONE");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "xu");
    assert_eq!(app.editor.lines, ["ONE two"]);
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines, ["one two"]);
    assert_eq!(app.editor.selection, None);
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines[0].chars().count(), 6);

    // Esc pressed on another tab closes the change session on tab 0 too.
    let (mut app, tmp) = vim_app("one two");
    type_keys(&mut app, "cwONE");
    let other = tmp.path().join("other.txt");
    std::fs::write(&other, "x").unwrap();
    app.editor.open_pinned(&other).unwrap();
    assert_eq!(app.editor.active_index(), 1);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    app.editor.select(0);
    app.editor.insert_str(" PASTE");
    assert_eq!(app.editor.lines, ["ONE PASTE two"]);
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines, ["ONE two"], "only the paste");
}

/// Insert entry points (`i`, `a`, `o` + `Esc` back to Normal) and characterwise
/// visual selection deletion (`vlld`).
#[test]
fn vim_insert_entries_and_visual_delete() {
    let cases: [(&str, &str, &str, &[&str]); 3] = [
        ("i", "bc", "ia", &["abc"]),
        ("a", "ac", "ab", &["abc"]),
        ("o", "first", "osecond", &["first", "second"]),
    ];
    for (label, initial, keys, want) in cases {
        let (mut app, _t) = vim_app(initial);
        type_keys(&mut app, keys);
        app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.editor.lines, want, "{label}");
        assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal, "{label}");
    }

    let (mut app, _t) = vim_app("abcdef");
    type_keys(&mut app, "vlld");
    assert_eq!(app.editor.lines, ["def"]);
}

/// #933: `yy`/`p` duplicates a line, and when the host clipboard cannot be
/// read `p` falls back to croft's own register or reports nothing to paste.
#[test]
fn vim_yank_and_put_with_clipboard_fallback() {
    let (mut app, _t) = vim_app("one");
    app.clipboard_reader = || None;
    type_char(&mut app, 'p');
    assert_eq!(app.editor.lines, ["one"]);
    assert_eq!(app.status, "Nothing to paste: the clipboard can't be read");

    let (mut app, _t) = vim_app("dup\ntail");
    type_keys(&mut app, "yyp");
    assert_eq!(app.editor.lines, ["dup", "dup", "tail"]);

    let (mut app, _t) = vim_app("one\ntwo");
    app.clipboard_reader = || None;
    type_keys(&mut app, "yyp");
    assert_eq!(app.editor.lines, ["one", "one", "two"]);
    type_keys(&mut app, "Gddggp");
    assert_eq!(app.editor.lines, ["one", "two", "one"]);
}

/// `/pattern` lands on the match, records `active_search_match`, advances on
/// `n`, and clears both highlight fields when vim mode toggles off.
#[test]
fn vim_search_tracks_matches_advances_and_clears_on_toggle_off() {
    let (mut app, _t) = vim_app("alpha needle omega");
    type_keys(&mut app, "/needle");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 6));

    let (mut app, _t) = vim_app("x needle y needle z");
    type_keys(&mut app, "/needle");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert!(app.editor.search_highlight.is_some());
    assert_eq!(app.editor.active_search_match, Some((0, 2, 6)));
    type_char(&mut app, 'n');
    assert_eq!(app.editor.active_search_match, Some((0, 11, 6)));

    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.vim.enabled);
    assert!(app.editor.search_highlight.is_none());
    assert!(app.editor.active_search_match.is_none());
}

/// #843, #1580: `Cmd+E` toggles vim globally across panes, `Ctrl+E` stays
/// end-of-line, `Cmd+S` passes through Normal mode, and `Ctrl/Cmd+N` still
/// opens an untitled tab when the side bar is focused.
#[test]
fn vim_toggle_and_pane_shortcut_routing() {
    // Ctrl+E never toggles vim mode (#843, #994).
    let mut app = editor_app_with_lines(&["hello world"]);
    app.editor.cursor_col = 0;
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL))
        .unwrap();
    if cfg!(target_os = "macos") {
        assert_eq!(app.editor.cursor_col, 11);
    } else {
        assert!(app.file_finder.is_some());
    }
    assert!(!app.vim.enabled);

    // Cmd+E from a plain editor enables Normal mode, Cmd+S saves through it,
    // and toggling back off restores plain typing.
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("buf.txt");
    std::fs::write(&f, "abc").unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&f).unwrap();
    app.focus = Pane::Editor;
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(app.vim.enabled);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal);
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines, ["bc"]);
    app.handle_key(key(KeyCode::Char('s'), KeyModifiers::SUPER))
        .unwrap();
    assert!(
        !app.editor.dirty,
        "Cmd+S should have saved through Normal mode"
    );
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.vim.enabled);
    type_keys(&mut app, "hi");
    assert_eq!(app.editor.lines, ["hibc"]);

    // Cmd+E toggles from non-editor panes too (e.g. Pane::Tree).
    app.focus = Pane::Tree;
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(app.vim.enabled, "Cmd+E toggles on from Pane::Tree");
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.vim.enabled, "Cmd+E toggles off from Pane::Tree");

    // #1580: with vim enabled and Pane::Tree focused, Ctrl/Cmd+N opens Untitled-1.
    let mut app = app_with_open_file(tmp.path(), "b.txt", "keep\n");
    app.vim.enabled = true;
    app.focus_pane(Pane::Tree);
    let ctrl_or_cmd = new_untitled_chords()[0];
    app.handle_key(key(KeyCode::Char('n'), ctrl_or_cmd))
        .unwrap();
    assert_eq!(app.editor.tab_count(), 2, "{ctrl_or_cmd:?}");
    assert_eq!(
        app.editor.tab_display_label(app.editor.active_index()),
        "Untitled-1"
    );
}

/// #1286, #923: saved `vim_mode` applies unless the vim extension is disabled,
/// `Cmd+E` persists the choice to `config.json`, and a malformed config still
/// toggles for the session while reporting the parse error without overwriting.
#[test]
fn vim_mode_settings_persistence_and_extension_guard() {
    let (mut app, _t) = vim_app("alpha one");
    app.vim.enabled = false;
    let on = crate::prefs::Prefs {
        vim_mode: true,
        ..Default::default()
    };
    app.apply_merged_settings(&on);
    assert!(app.vim.enabled);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal);
    type_keys(&mut app, "dd");
    assert_eq!(app.editor.lines, [""], "dd deletes the line, not typed");
    app.apply_merged_settings(&crate::prefs::Prefs::default());
    assert!(!app.vim.enabled);

    // Negative: a disabled vim extension keeps saved vim_mode off.
    app.disabled_extensions.insert(String::from("vim"));
    app.apply_merged_settings(&on);
    assert!(!app.vim.enabled);

    // Toggle persists true and false to config.json.
    let (mut app, t) = vim_app("abc");
    app.vim.enabled = false;
    let croft = t.path().join("croft-config");
    std::fs::create_dir_all(&croft).unwrap();
    app.config_dir = croft.clone();
    let saved = || {
        crate::prefs::Prefs::load(&croft.join("config.json"))
            .expect("config written")
            .vim_mode
    };
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(app.vim.enabled && saved());
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(!app.vim.enabled && !saved());

    // #923: malformed config.json keeps toggle active for session, reports why,
    // and leaves the user's file untouched.
    let broken = "{\n  \"auto_save\": true,\n  \"theme\": black\n}\n";
    std::fs::write(croft.join("config.json"), broken).unwrap();
    app.handle_key(key(KeyCode::Char('e'), KeyModifiers::SUPER))
        .unwrap();
    assert!(app.vim.enabled);
    assert!(
        app.status.starts_with("Setting not saved: "),
        "{}",
        app.status
    );
    assert!(app.status.contains("line 3"), "{}", app.status);
    assert_eq!(
        std::fs::read_to_string(croft.join("config.json")).unwrap(),
        broken
    );
}

/// A file of three functions with a symbol tab on the middle one, `b`
/// (lines 3 to 5), active, and vim on.
fn vim_symbol_tab_on_b(tmp: &tempfile::TempDir) -> App {
    let file = tmp.path().join("three.rs");
    std::fs::write(
        &file,
        "fn a() {\n    1\n}\nfn b() {\n    2\n}\nfn c() {\n    3\n}",
    )
    .unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.editor.open_pinned(&file).unwrap();
    app.editor.cursor_row = 4;
    app.run_command(crate::widgets::command_palette::Command::OpenAsSymbolTab);
    app.sync_symbol_views();
    let view = app.editor.symbol_view.as_ref().expect("a symbol tab on b");
    assert_eq!((view.first, view.last), (3, 5));
    app.focus = Pane::Editor;
    app.vim.enabled = true;
    app
}

/// #369: vim operators and counted line operators in a symbol tab stay inside
/// its symbol rather than reaching hidden lines above or below.
#[test]
fn vim_operators_in_a_symbol_tab_stay_inside_its_symbol() {
    let a = ["fn a() {", "    1", "}"];
    let c = ["fn c() {", "    3", "}"];
    let whole = [&a[..], &["fn b() {", "    2", "}"], &c[..]].concat();
    let cases: [(&str, (usize, usize), Vec<&str>); 5] = [
        ("dgg", (4, 0), [&a[..], &["}"], &c[..]].concat()),
        ("d5k", (4, 0), [&a[..], &["}"], &c[..]].concat()),
        ("db", (3, 0), whole),
        ("dG", (4, 0), [&a[..], &["fn b() {"], &c[..]].concat()),
        (
            "dw",
            (5, 0),
            [&a[..], &["fn b() {", "    2", ""], &c[..]].concat(),
        ),
    ];
    for (keys, (row, col), after) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = vim_symbol_tab_on_b(&tmp);
        app.editor.cursor_row = row;
        app.editor.cursor_col = col;
        type_keys(&mut app, keys);
        assert_eq!(app.editor.lines, after, "{keys}");
    }

    // A counted line operator stops at the symbol's last line.
    let tmp = tempfile::tempdir().unwrap();
    let mut app = vim_symbol_tab_on_b(&tmp);
    app.editor.cursor_row = 4;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "5yy");
    assert_eq!(app.status, "Yanked 2 line(s)");
}

/// #1043: Vim `/` and `?` search as regex patterns (`^`, `$`, `\<...\>`, `\|`,
/// `\.`), `3n` and `3/pat` jump to the 3rd match without leaking the count to
/// the following `x`, and a failed `d/missing` leaves both buffer and operator
/// state untouched.
#[test]
fn vim_regex_search_and_counts_match_vim_behavior() {
    let src = "\
def compute_total(items):
    return sum(item.qty * item.price for item in items)
class Cart:
    def add(self, item):
        self.a = item
        self.b = item
        self.c = item";

    // `/^class<Enter>dd` deletes `class Cart:`, not line 1.
    let (mut app, _t) = vim_app(src);
    type_keys(&mut app, "/^class");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 2);
    assert_eq!(app.editor.cursor_col, 0);
    assert_eq!(app.editor.active_search_match, Some((2, 0, 5)));
    type_keys(&mut app, "dd");
    assert_eq!(app.editor.lines[0], "def compute_total(items):");
    assert_eq!(app.editor.lines[2], "    def add(self, item):");

    // `/\<item\><Enter>x` lands on whole-word `item` (skipping `items`), and
    // deletes only `'i'`.
    let (mut app, _t) = vim_app(src);
    type_keys(&mut app, r"/\<item\>");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 1);
    assert_eq!(app.editor.cursor_col, 15);
    type_char(&mut app, 'x');
    assert!(app.editor.lines[1].contains("sum(tem.qty"));

    // `/qty\|price<Enter>` matches `qty`, then `n` matches `price`.
    let (mut app, _t) = vim_app(src);
    type_keys(&mut app, r"/qty\|price");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.active_search_match, Some((1, 20, 3)));
    type_char(&mut app, 'n');
    assert_eq!(app.editor.active_search_match, Some((1, 31, 5)));

    // `/item\.qty<Enter>` matches literal `item.qty` (not `itemXqty`).
    let (mut app, _t) = vim_app("itemXqty item.qty");
    type_keys(&mut app, r"/item\.qty");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_col, 9);

    // `/item<Enter>3nx` jumps 3 matches ahead and deletes 1 char, not 3.
    let (mut app, _t) = vim_app("zero item one item two item three item four");
    type_keys(&mut app, "/item");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_col, 5);
    type_keys(&mut app, "3nx");
    assert_eq!(
        app.editor.lines[0],
        "zero item one item two item three tem four"
    );

    // `3/self<Enter>` lands on the 3rd `self` (line 5 `self.b`).
    let (mut app, _t) = vim_app(src);
    type_keys(&mut app, "3/self");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 5);
    assert_eq!(app.editor.cursor_col, 8);

    // `d/missing<Enter>` fails cleanly and clears the pending operator so a
    // subsequent `j` only moves down instead of deleting two lines.
    let (mut app, _t) = vim_app("one\ntwo\nthree");
    type_keys(&mut app, "d/missing");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, vec!["one", "two", "three"]);
    assert!(!app.vim.has_pending());
    type_char(&mut app, 'j');
    assert_eq!(app.editor.lines, vec!["one", "two", "three"]);
    assert_eq!(app.editor.cursor_row, 1);

    // `d/bar<Enter>` deletes exclusively up to `bar`.
    let (mut app, _t) = vim_app("foo bar baz");
    type_keys(&mut app, "d/bar");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "bar baz");
}

/// Type `keys`, then Enter: one `/` or `?` search, or an operator over one.
fn vim_search_keys(app: &mut App, keys: &str) {
    type_keys(app, keys);
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
}

/// #1043: in Visual mode a search is a motion, as in Vim: the selection
/// reaches the match, so the operator after it covers the span through the
/// match, in Visual Line mode the lines through it, and `n` extends it on.
#[test]
fn vim_visual_search_extends_the_selection_to_the_match() {
    let (mut app, _t) = vim_app("foo bar");
    vim_search_keys(&mut app, "v/bar");
    type_char(&mut app, 'd');
    assert_eq!(app.editor.lines, vec!["ar"]);

    let (mut app, _t) = vim_app("abcd target");
    vim_search_keys(&mut app, "vl/target");
    type_char(&mut app, 'd');
    assert_eq!(app.editor.lines, vec!["arget"]);

    let (mut app, _t) = vim_app("foo bar bar x");
    vim_search_keys(&mut app, "v/bar");
    type_keys(&mut app, "nd");
    assert_eq!(app.editor.lines, vec!["ar x"]);

    let (mut app, _t) = vim_app("one\ntwo\nbar x\nfour");
    vim_search_keys(&mut app, "V/bar");
    type_char(&mut app, 'd');
    assert_eq!(app.editor.lines, vec!["four"]);
}

/// #1043: `c/bar<Enter>NEW<Esc>` is one change, as `cw` is: one `u` takes
/// back both the deletion and the typed text.
#[test]
fn vim_change_to_a_search_match_undoes_as_one_step() {
    let (mut app, _t) = vim_app("foo bar baz");
    vim_search_keys(&mut app, "c/bar");
    type_keys(&mut app, "NEW");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, vec!["NEWbar baz"]);
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines, vec!["foo bar baz"]);
}

/// #1043: an operator over a search that lands in column 1 of a later line
/// follows Vim's `:help exclusive-linewise`: started past the first
/// non-blank it stops at the end of the line before and keeps that line
/// break; started at or before it, it takes the whole lines.
#[test]
fn vim_operator_to_a_match_at_a_line_start_follows_vims_exclusive_rule() {
    let (mut app, _t) = vim_app("abcdef\nstop rest");
    vim_search_keys(&mut app, "lld/^stop");
    assert_eq!(app.editor.lines, vec!["ab", "stop rest"]);

    // An empty line before the match: the span ends at its start, so the
    // line break before it goes, as in Vim.
    let (mut app, _t) = vim_app("abcdef\n\nstop rest");
    vim_search_keys(&mut app, "lld/^stop");
    assert_eq!(app.editor.lines, vec!["ab", "stop rest"]);

    // Inside the indent: linewise.
    let (mut app, _t) = vim_app("  abcdef\nstop rest");
    vim_search_keys(&mut app, "ld/^stop");
    assert_eq!(app.editor.lines, vec!["stop rest"]);

    // Backward, the caret in column 1 is the span's end.
    let (mut app, _t) = vim_app("xx foo\nabc\ndef");
    vim_search_keys(&mut app, "jjd?foo");
    assert_eq!(app.editor.lines, vec!["xx ", "def"]);
    let (mut app, _t) = vim_app("foo x\nabc\ndef");
    vim_search_keys(&mut app, "jjd?foo");
    assert_eq!(app.editor.lines, vec!["def"]);

    // A match on the same line stays characterwise.
    let (mut app, _t) = vim_app("foo bar baz");
    vim_search_keys(&mut app, "d/baz");
    assert_eq!(app.editor.lines, vec!["baz"]);
}

/// #1043: `\<` holds only where a word starts and `\>` only where one ends,
/// and in very magic mode a bare `<` / `>` is that boundary while `\<` is
/// the character.
#[test]
fn vim_search_word_start_and_end_stay_distinct() {
    let (mut app, _t) = vim_app("keep this");
    vim_search_keys(&mut app, r"d/\< ");
    assert_eq!(app.editor.lines, vec!["keep this"]);
    assert_eq!(app.status, r"Pattern not found: \< ");

    let (mut app, _t) = vim_app("keep item then <item>");
    vim_search_keys(&mut app, r"d/\v<item>");
    assert_eq!(app.editor.lines, vec!["item then <item>"]);

    let (mut app, _t) = vim_app("keep item <item");
    vim_search_keys(&mut app, r"d/\v\<item");
    assert_eq!(app.editor.lines, vec!["<item"]);
}

/// Guard (#1043): with Vim's default 'cpoptions' flag `c`, a search goes on
/// from the end of the match under the caret, so matches never overlap:
/// `n` after `/ana` in `banana` wraps back to column 1, and `/aa` from
/// column 0 of `aaa` comes back to column 0, as in Vim.
#[test]
fn vim_search_skips_matches_overlapping_the_one_under_the_caret() {
    let (mut app, _t) = vim_app("banana");
    vim_search_keys(&mut app, "/ana");
    assert_eq!(app.editor.active_search_match, Some((0, 1, 3)));
    type_char(&mut app, 'n');
    assert_eq!(app.editor.active_search_match, Some((0, 1, 3)));

    let (mut app, _t) = vim_app("aaa");
    vim_search_keys(&mut app, "/aa");
    assert_eq!(app.editor.cursor_col, 0);
    vim_search_keys(&mut app, "$?aa");
    assert_eq!(app.editor.cursor_col, 0);
}

/// #1043: a huge count on `n` comes back at once, landing where the count
/// takes it round the matches.
#[test]
fn vim_huge_search_count_returns_at_once() {
    let (mut app, _t) = vim_app("a needle\nb needle\nc needle");
    vim_search_keys(&mut app, "/needle");
    assert_eq!(app.editor.cursor_row, 0);
    // 999999999999 hops round three matches: 999999999999 % 3 == 0.
    type_keys(&mut app, "999999999999n");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 2));
    type_keys(&mut app, "1000000000000n");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 2));
}

/// #1043: a half-typed `d/needle` is dropped when the tab it was typed in
/// closes, so Enter can never run it against the tab that takes over.
#[test]
fn vim_search_operator_is_dropped_when_its_tab_closes() {
    let (mut app, tmp) = vim_app("prefix needle");
    let other = tmp.path().join("other.txt");
    std::fs::write(&other, "other needle").unwrap();
    app.editor.open_pinned(&other).unwrap();
    type_keys(&mut app, "d/needle");
    assert_eq!(app.vim.command_line().as_deref(), Some("/needle"));
    app.handle_key(key(KeyCode::Char('w'), KeyModifiers::SUPER))
        .unwrap();
    assert_eq!(
        app.editor.path.as_deref(),
        Some(tmp.path().join("buf.txt").as_path())
    );
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal);
    assert_eq!(app.vim.command_line(), None);
    assert!(!app.vim.has_half_typed_command());
    type_char(&mut app, 'l');
    assert_eq!(app.editor.lines, vec!["prefix needle"]);
    assert_eq!(app.editor.cursor_col, 1);
}

/// #1043: a half-typed `d/z` is dropped when focus moves to another split,
/// and kept while the split it was typed in stays focused.
#[test]
fn vim_search_operator_is_dropped_when_focus_moves_to_another_split() {
    let (mut app, _t) = vim_app("keep z");
    app.split_editor();
    let focus_left = key(KeyCode::Left, KeyModifiers::SUPER | KeyModifiers::ALT);
    app.handle_key(focus_left).unwrap();
    assert_eq!(app.editor_layout.active_dfs_index(), 0);
    type_keys(&mut app, "d/z");
    app.handle_key(key(KeyCode::Right, KeyModifiers::SUPER | KeyModifiers::ALT))
        .unwrap();
    assert_eq!(app.editor_layout.active_dfs_index(), 1);
    assert_eq!(app.vim.mode(), crate::vim::VimMode::Normal);
    assert!(!app.vim.has_half_typed_command());
    assert_eq!(app.editor.lines, vec!["keep z"]);

    // Typed and finished in the same split, it still applies.
    vim_search_keys(&mut app, "d/z");
    assert_eq!(app.editor.lines, vec!["z"]);
}

/// Phase 3: Vim's register bank — `""`/`"0` isolation, named registers with
/// append (`"A`), numbered delete ring (`"1`–`"9`), small delete (`"-`),
/// black hole (`"_`), and `"+`/`"*` reading the host clipboard.
#[test]
fn vim_registers_isolate_yanks_deletes_and_named_slots() {
    // `"ayy` then `dd`: deleting must not clobber the named yank.
    let (mut app, _t) = vim_app("first\nsecond\nthird\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ayy");
    type_keys(&mut app, "jdd");
    assert_eq!(
        app.vim_registers.get(Some('a')).map(|e| (e.text, e.kind)),
        Some((
            "first\n".to_string(),
            crate::vim_registers::RegisterKind::Linewise
        ))
    );
    type_keys(&mut app, "G\"ap");
    assert_eq!(app.editor.lines, ["first", "third", "first"]);

    // Small `x` into a named register stays out of the unnamed and `"-` slots.
    let (mut app, _t) = vim_app("abc def\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "yy"); // `"0` and `""` hold the whole line
    type_keys(&mut app, "\"ax");
    assert_eq!(
        app.vim_registers.get(Some('a')).map(|e| e.text),
        Some("a".to_string())
    );
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("a".to_string())
    );
    assert_eq!(app.vim_registers.get(Some('-')), None);
    assert_eq!(
        app.vim_registers.get(Some('0')).map(|e| e.text),
        Some("abc def\n".to_string()),
        "a named delete leaves \"0 alone"
    );

    // `"0p` brings back the last unnamed yank after a delete overwrote `""`.
    let (mut app, _t) = vim_app("keep\ndrop\nstay\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "yy");
    type_keys(&mut app, "jdd");
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("drop\n".to_string()),
        "unnamed now holds the delete"
    );
    type_keys(&mut app, "G\"0P");
    assert_eq!(app.editor.lines, ["keep", "keep", "stay"]);

    // Numbered delete ring: two `dd`s leave `"1` newest and `"2` older.
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "dddd");
    assert_eq!(app.editor.lines, ["three"]);
    assert_eq!(
        app.vim_registers.get(Some('1')).map(|e| e.text),
        Some("two\n".to_string())
    );
    assert_eq!(
        app.vim_registers.get(Some('2')).map(|e| e.text),
        Some("one\n".to_string())
    );
    type_keys(&mut app, "\"1p");
    assert_eq!(app.editor.lines, ["three", "two"]);
    type_keys(&mut app, "\"2p");
    assert_eq!(app.editor.lines, ["three", "two", "one"]);

    // Black hole: `"_dd` leaves the unnamed register alone.
    let (mut app, _t) = vim_app("keep\ndrop\nstay\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "yy");
    type_keys(&mut app, "j\"_dd");
    assert_eq!(app.editor.lines, ["keep", "stay"]);
    type_keys(&mut app, "Gp");
    assert_eq!(app.editor.lines, ["keep", "stay", "keep"]);

    // Uppercase `"Ayy` appends linewise to the named register.
    let (mut app, _t) = vim_app("first\nsecond\nthird\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ayy");
    type_keys(&mut app, "j\"Ayy");
    assert_eq!(
        app.vim_registers.get(Some('a')).map(|e| e.text),
        Some("first\nsecond\n".to_string())
    );
    type_keys(&mut app, "G\"ap");
    assert_eq!(
        app.editor.lines,
        ["first", "second", "third", "first", "second"]
    );
}

/// `"+p` / `"*p` read the host clipboard; with `vim.use_system_clipboard`
/// off the unnamed register no longer falls back to it.
#[test]
fn vim_clipboard_registers_and_use_system_clipboard_switch() {
    let (mut app, _t) = vim_app("x\n");
    app.clipboard_reader = || Some(String::from("CLIP"));
    type_keys(&mut app, "\"+p");
    assert_eq!(app.editor.lines[0], "xCLIP");

    let (mut app, _t) = vim_app("x\n");
    app.clipboard_reader = || Some(String::from("CLIP"));
    type_keys(&mut app, "\"*p");
    assert_eq!(app.editor.lines[0], "xCLIP");

    let (mut app, _t) = vim_app("x\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.clipboard_reader = || Some(String::from("CLIP"));
    type_keys(&mut app, "p");
    assert_eq!(
        app.editor.lines[0], "x",
        "unnamed stays local when disabled"
    );
    assert_eq!(app.status, "Nothing to paste: the register is empty");
}

/// Phase 3: Visual Block (`Ctrl+v`) — rectangular delete/yank/put, `I`/`A`
/// multi-caret insert, `r{char}` fill, and leaving clears the extra carets.
#[test]
fn vim_visual_block_select_delete_yank_insert_and_replace() {
    use crate::vim::VimMode;
    use crate::vim_registers::RegisterKind;

    let ctrl_v = |app: &mut App| {
        app.handle_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL))
            .unwrap();
    };

    // Select rows 0..1, cols 1..2 with `Ctrl+v j l`, yank: the register is
    // blockwise, the buffer is untouched and the cursor lands at the top-left.
    let (mut app, _t) = vim_app("abcd\n1234\nwxyz\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    ctrl_v(&mut app);
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert_eq!(app.status, "-- VISUAL BLOCK --");
    type_keys(&mut app, "jl");
    assert_eq!(app.editor.carets.len(), 1, "two rows selected");
    type_char(&mut app, 'y');
    assert_eq!(app.editor.lines, ["abcd", "1234", "wxyz"]);
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.vim_registers.get(None).map(|e| (e.text, e.kind)),
        Some(("bc\n23".to_string(), RegisterKind::Blockwise))
    );
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 1));
    assert!(app.editor.carets.is_empty());
    // `p` puts the block right after the cursor column on the current row
    // and every following row of the block.
    type_char(&mut app, 'p');
    assert_eq!(app.editor.lines, ["abbccd", "122334", "wxyz"]);

    // Delete the same rectangle.
    let (mut app, _t) = vim_app("abcd\n1234\nwxyz\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    ctrl_v(&mut app);
    type_keys(&mut app, "jld");
    assert_eq!(app.editor.lines, ["ad", "14", "wxyz"]);
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 1));
    assert!(app.editor.carets.is_empty());

    // `c` deletes the block and inserts on every row at the block's left
    // column; Esc leaves Insert and collapses the extra carets.
    let (mut app, _t) = vim_app("abcd\n1234\nwxyz\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    ctrl_v(&mut app);
    type_keys(&mut app, "jlc");
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert_eq!(app.editor.lines, ["ad", "14", "wxyz"]);
    type_keys(&mut app, "XY");
    assert_eq!(app.editor.lines, ["aXYd", "1XY4", "wxyz"]);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(!app.editor.has_multi_cursor());

    // `I` inserts at the block's left edge on every spanned row.
    let (mut app, _t) = vim_app("abcd\n1234\nwxyz\n");
    app.editor.cursor_row = 2;
    app.editor.cursor_col = 1;
    app.handle_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL))
        .unwrap();
    type_keys(&mut app, "kkI");
    assert_eq!(app.vim.mode(), VimMode::Insert);
    type_keys(&mut app, "Z");
    // Cursor started at row 2 col 1, extended up to row 0: rows 0..2 at col 1.
    assert_eq!(app.editor.lines, ["aZbcd", "1Z234", "wZxyz"]);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // `A` inserts after the block's right edge on every row.
    let (mut app, _t) = vim_app("abcd\n1234\nwxyz\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    ctrl_v(&mut app);
    type_keys(&mut app, "jlA");
    assert_eq!(app.vim.mode(), VimMode::Insert);
    type_keys(&mut app, "Z");
    assert_eq!(app.editor.lines, ["abcZd", "123Z4", "wxyz"]);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // `r{char}` fills the block, short lines clamped to their end.
    let (mut app, _t) = vim_app("abcd\n12\nwxyz\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    ctrl_v(&mut app);
    type_keys(&mut app, "jlrX");
    assert_eq!(app.editor.lines, ["aXXd", "1X", "wxyz"]);
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 1));
}

/// Phase 3: full text objects work with operators and in Visual mode.
#[test]
fn vim_text_objects_quotes_brackets_words_paragraph_sentence_and_tags() {
    // Double and single quotes: inner change and around delete.
    let (mut app, _t) = vim_app("say \"hello world\" now\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 6;
    type_keys(&mut app, "ci\"hi");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "say \"hi\" now");

    let (mut app, _t) = vim_app("x = 'abc';\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    type_keys(&mut app, "da'");
    assert_eq!(app.editor.lines[0], "x = ;");

    // Brackets: `di(`, `da[`, `di{`, `di<` and nested `d2i(`.
    let (mut app, _t) = vim_app("run(foo, bar) end\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    type_keys(&mut app, "di(");
    assert_eq!(app.editor.lines[0], "run() end");

    let (mut app, _t) = vim_app("arr[idx] + 1\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    type_keys(&mut app, "da[");
    assert_eq!(app.editor.lines[0], "arr + 1");

    let (mut app, _t) = vim_app("if (a) { body }\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 10;
    type_keys(&mut app, "di{");
    assert_eq!(app.editor.lines[0], "if (a) {}");

    let (mut app, _t) = vim_app("Vec<String> v;\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    type_keys(&mut app, "di<");
    assert_eq!(app.editor.lines[0], "Vec<> v;");

    let (mut app, _t) = vim_app("outer (a (b) c) tail\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 13; // on the inner `b`
    type_keys(&mut app, "d2i(");
    assert_eq!(app.editor.lines[0], "outer () tail");

    // `iW` deletes the whole whitespace-delimited WORD; `daw` takes the blank.
    let (mut app, _t) = vim_app("one.two three\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 2;
    type_keys(&mut app, "diW");
    assert_eq!(app.editor.lines[0], " three");

    let (mut app, _t) = vim_app("one two three\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 5;
    type_keys(&mut app, "daw");
    assert_eq!(app.editor.lines[0], "one three");

    // Paragraphs: `dip` inside a paragraph.
    let (mut app, _t) = vim_app("one\ntwo\n\nthree\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "dip");
    assert_eq!(app.editor.lines, ["", "three"]);

    // Tags: `dit` removes the text between `<b>` and `</b>`.
    let (mut app, _t) = vim_app("<b>bold</b>\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 4;
    type_keys(&mut app, "dit");
    assert_eq!(app.editor.lines[0], "<b></b>");

    // Sentences: `das` removes the sentence and its trailing space.
    let (mut app, _t) = vim_app("First one. Second one. Third.\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 13;
    type_keys(&mut app, "das");
    assert_eq!(app.editor.lines[0], "First one. Third.");

    // Visual text objects: `viwd` selects and deletes the word.
    let (mut app, _t) = vim_app("alpha beta\n");
    type_keys(&mut app, "viwd");
    assert_eq!(app.editor.lines[0], " beta");
}

/// Phase 3: extended motions — WORD/ge, paragraphs, sentence, line marks and
/// `ZZ`/`ZQ`.
#[test]
fn vim_extended_motions_word_paragraph_line_and_zz_zq() {
    // `e`/`E` and `W`/`B`/`ge`/`gE` on mixed punctuation.
    let (mut app, _t) = vim_app("one.two three-four\n");
    type_char(&mut app, 'e');
    assert_eq!(app.editor.cursor_col, 2, "e stops at the end of `one`");
    type_char(&mut app, 'W');
    assert_eq!(app.editor.cursor_col, 8, "W skips to `three-four`");
    type_char(&mut app, 'B');
    assert_eq!(app.editor.cursor_col, 0, "B returns to the first WORD");
    let (mut app, _t) = vim_app("one.two three-four\n");
    type_char(&mut app, 'E');
    assert_eq!(app.editor.cursor_col, 6, "E ends the whole `one.two` WORD");
    let (mut app, _t) = vim_app("one.two three-four\n");
    app.editor.cursor_col = 8;
    type_keys(&mut app, "ge");
    assert_eq!(
        app.editor.cursor_col, 6,
        "ge lands on the previous word end"
    );
    let (mut app, _t) = vim_app("one.two three-four\n");
    app.editor.cursor_col = 8;
    type_keys(&mut app, "gE");
    assert_eq!(
        app.editor.cursor_col, 6,
        "gE lands on the previous WORD end"
    );

    // Paragraphs `}` / `{`.
    let (mut app, _t) = vim_app("one\ntwo\n\nfour\nfive\n");
    type_char(&mut app, '}');
    assert_eq!(app.editor.cursor_row, 2, "}} reaches the blank separator");
    type_char(&mut app, '}');
    assert_eq!(app.editor.cursor_row, 4, "no more blanks: last line");
    type_char(&mut app, '{');
    assert_eq!(
        app.editor.cursor_row, 2,
        "{{ returns to the blank separator"
    );
    type_char(&mut app, '{');
    assert_eq!(app.editor.cursor_row, 0, "no earlier blank: first line");

    // Sentence motions `)` / `(`.
    let (mut app, _t) = vim_app("First one. Second one. Third.\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, ')');
    assert_eq!(app.editor.cursor_col, 11, ") jumps to the next sentence");
    type_char(&mut app, '(');
    assert_eq!(
        app.editor.cursor_col, 0,
        "( returns to the previous sentence"
    );

    // `_` / `g_`, `+` / `-`.
    let (mut app, _t) = vim_app("   indented line  \n");
    app.editor.cursor_col = 5;
    type_char(&mut app, '_');
    assert_eq!(app.editor.cursor_col, 3, "_ first non-blank");
    type_keys(&mut app, "g_");
    assert_eq!(app.editor.cursor_col, 15, "g_ last non-blank");

    let (mut app, _t) = vim_app("  one\n    two\n  three\n");
    type_char(&mut app, '+');
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (1, 4),
        "+ next line's first non-blank"
    );
    type_char(&mut app, '+');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 2));
    type_char(&mut app, '-');
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (1, 4),
        "- previous line's first non-blank"
    );

    // `gj` / `gk` (wrap off) act like `j` / `k`.
    let (mut app, _t) = vim_app("long first line\nsecond\n");
    app.editor.cursor_col = 3;
    type_keys(&mut app, "gj");
    assert_eq!(app.editor.cursor_row, 1);
    type_keys(&mut app, "gk");
    assert_eq!(app.editor.cursor_row, 0);

    // `ZQ` discards the tab; `ZZ` saves then closes it.
    let (mut app, tmp) = vim_app("one\n");
    let f = tmp.path().join("buf.txt");
    app.editor.lines[0] = String::from("discarded");
    app.editor.dirty = true;
    type_keys(&mut app, "ZQ");
    assert_eq!(app.editor.path, None, "ZQ closed the tab");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one\n");

    let (mut app, tmp) = vim_app("one\n");
    let f = tmp.path().join("buf.txt");
    app.editor.lines[0] = String::from("saved");
    app.editor.dirty = true;
    type_keys(&mut app, "ZZ");
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "saved\n",
        "ZZ wrote the buffer"
    );
    assert_eq!(app.editor.path, None, "ZZ closed the tab");
}

/// Phase 4: Ex substitution with ranges, flags (`g`, `i`, `c`), capture
/// groups and `&`, plus the interactive confirmation prompt.
#[test]
fn vim_ex_substitute_ranges_flags_captures_and_confirm() {
    let (mut app, _t) = vim_app("foo foo\nfoo\n");
    app.vim_run_ex("s/foo/bar/");
    assert_eq!(app.editor.lines, ["bar foo", "foo"]);

    let (mut app, _t) = vim_app("foo foo\nfoo\n");
    app.vim_run_ex("%s/foo/bar/g");
    assert_eq!(app.editor.lines, ["bar bar", "bar"]);

    let (mut app, _t) = vim_app("a\nFOO\nfoo\n");
    app.vim_run_ex("2,3s/foo/x/i");
    assert_eq!(app.editor.lines, ["a", "x", "x"]);

    let (mut app, _t) = vim_app("a=b c=d\n");
    app.vim_run_ex(r"%s/\([a-z]\)=\([a-z]\)/\2=\1/g");
    assert_eq!(app.editor.lines, ["b=a d=c"]);

    let (mut app, _t) = vim_app("path/a\n");
    app.vim_run_ex("%s/a/[&]/g");
    assert_eq!(app.editor.lines, ["p[a]th/[a]"]);

    let (mut app, _t) = vim_app("abc\n");
    app.vim_run_ex("%s/zzz/x/g");
    assert_eq!(app.editor.lines, ["abc"]);
    assert_eq!(app.status, "Pattern not found: zzz");

    // Visual `'<,'>` range: `Vj:` pre-fills the range, then `s/...`.
    let (mut app, _t) = vim_app("foo\nfoo\nfoo\n");
    type_keys(&mut app, "Vj");
    type_char(&mut app, ':');
    assert_eq!(app.vim.cmdline_text(), "'<,'>");
    type_keys(&mut app, "s/foo/bar/");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, ["bar", "bar", "foo"]);
    assert!(app.editor.selection.is_none());

    // Interactive confirmation: y accepts, n skips, a accepts the rest.
    let (mut app, _t) = vim_app("foo foo\n");
    app.vim_run_ex("%s/foo/bar/gc");
    assert!(app.status.starts_with("replace with bar"));
    type_char(&mut app, 'y');
    assert_eq!(
        app.editor.lines,
        ["foo foo"],
        "buffers apply when confirmation ends"
    );
    type_char(&mut app, 'n');
    assert_eq!(app.editor.lines, ["bar foo"]);
    assert!(app.vim_substitute_confirm.is_none());

    let (mut app, _t) = vim_app("foo foo\nfoo\n");
    app.vim_run_ex("%s/foo/x/gc");
    type_char(&mut app, 'a');
    assert_eq!(app.editor.lines, ["x x", "x"]);

    let (mut app, _t) = vim_app("foo foo\n");
    app.vim_run_ex("s/foo/x/gc");
    type_char(&mut app, 'y');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, ["x foo"]);
}

/// Phase 4: `:` line editing, Up/Down history, Tab command/path completion,
/// and `ignorecase`/`smartcase` for searches and substitutions.
#[test]
fn vim_cmdline_history_completion_and_search_case_settings() {
    use crate::vim::VimMode;
    // Ex history: `:2` then `:3`, then Up recalls 3 and Up again recalls 2.
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    type_keys(&mut app, ":2");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 1);
    type_keys(&mut app, ":3");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 2);
    type_char(&mut app, ':');
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "3");
    app.handle_key(key(KeyCode::Up, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "2");
    app.handle_key(key(KeyCode::Down, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "3");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Cursor editing in the command line: Left + insertion, Home + Delete.
    type_char(&mut app, ':');
    type_keys(&mut app, "wq");
    app.handle_key(key(KeyCode::Left, KeyModifiers::NONE))
        .unwrap();
    type_char(&mut app, 'a');
    assert_eq!(app.vim.cmdline_text(), "waq");
    app.handle_key(key(KeyCode::Home, KeyModifiers::NONE))
        .unwrap();
    app.handle_key(key(KeyCode::Delete, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "aq");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Tab completes the Ex command name and a file-path argument.
    type_char(&mut app, ':');
    type_keys(&mut app, "en");
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "enew");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_char(&mut app, ':');
    type_keys(&mut app, "e bu");
    app.handle_key(key(KeyCode::Tab, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.cmdline_text(), "e buf.txt");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // ignorecase + smartcase.
    let (mut app, _t) = vim_app("xx CART cart yy\n");
    app.applied_settings.vim.ignorecase = true;
    app.applied_settings.vim.smartcase = true;
    type_keys(&mut app, "/cart");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_col, 3, "lowercase pattern ignores case");
    app.editor.cursor_col = 0;
    type_keys(&mut app, "/Cart");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(
        app.status, "Pattern not found: Cart",
        "smartcase uppercase makes it case-sensitive"
    );
    assert_eq!(app.editor.cursor_col, 0);
    type_keys(&mut app, "/CART");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_col, 3);
    app.vim_run_ex("%s/cart/X/gi");
    assert_eq!(
        app.editor.lines[0], "xx X X yy",
        ":s///i ignores case regardless of smartcase"
    );
}

/// V-LINE `y` returns to Normal with the yanked lines in the unnamed
/// register and clears the visual highlight plus any secondary carets, so a
/// following Normal `p` pastes the register instead of replacing a stale
/// selection.
#[test]
fn vim_visual_line_yank_clears_selection_and_extra_carets() {
    use crate::vim::VimMode;
    use crate::vim_registers::RegisterKind;

    let (mut app, _t) = vim_app("one\ntwo\nthree\nfour\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "Vjy");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.vim_registers.get(None).map(|e| (e.text, e.kind)),
        Some(("one\ntwo\n".to_string(), RegisterKind::Linewise)),
        "V-LINE y must yank the selected lines into \"\" and \"0"
    );
    assert!(
        app.editor.selection.is_none(),
        "V-LINE y must drop the visual highlight when it returns to Normal"
    );
    assert!(
        !app.editor.has_multi_cursor(),
        "V-LINE y must drop any secondary carets"
    );
    assert_eq!(app.status, "Yanked 2 line(s)");
    // Normal-mode `p` puts the yanked lines: no stale selection is replaced.
    type_keys(&mut app, "Gp");
    assert_eq!(
        app.editor.lines,
        ["one", "two", "three", "four", "one", "two"]
    );

    // A pre-existing multi-cursor set is cleared by a Visual-Line yank too,
    // and the yanked register still holds the selected line(s).
    let (mut app, _t) = vim_app("alpha beta alpha\nbeta alpha\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    assert!(app.editor.select_all_occurrences_of_word_at_cursor() >= 2);
    assert!(app.editor.has_multi_cursor());
    type_keys(&mut app, "Vjy");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("alpha beta alpha\nbeta alpha\n".to_string())
    );
    assert!(app.editor.selection.is_none());
    assert!(!app.editor.has_multi_cursor());

    // Charwise visual yank clears secondary carets as well.
    let (mut app, _t) = vim_app("alpha beta alpha\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    assert!(app.editor.select_all_occurrences_of_word_at_cursor() >= 2);
    assert!(app.editor.has_multi_cursor());
    type_keys(&mut app, "vly");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.selection.is_none());
    assert!(!app.editor.has_multi_cursor());

    // Visual-Line delete and change clear the highlight and extra carets too.
    let (mut app, _t) = vim_app("alpha beta alpha\ngamma\ndelta\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    assert!(app.editor.select_all_occurrences_of_word_at_cursor() >= 2);
    type_keys(&mut app, "Vjd");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.lines, ["delta"]);
    assert!(app.editor.selection.is_none());
    assert!(!app.editor.has_multi_cursor());

    let (mut app, _t) = vim_app("alpha beta alpha\ngamma\ndelta\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    assert!(app.editor.select_all_occurrences_of_word_at_cursor() >= 2);
    type_keys(&mut app, "Vjc");
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert!(app.editor.selection.is_none());
    assert!(!app.editor.has_multi_cursor());
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // The no-selection fallback (e.g. a highlight cleared under Visual)
    // still drops extra carets and leaves the machine in Normal.
    let (mut app, _t) = vim_app("alpha beta alpha\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.editor.select_all_occurrences_of_word_at_cursor();
    type_char(&mut app, 'V');
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    app.editor.selection = None;
    type_char(&mut app, 'y');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.selection.is_none());
    assert!(
        !app.editor.has_multi_cursor(),
        "carets={:?} selection={:?} vim_visual_line={}",
        app.editor.carets,
        app.editor.selection,
        app.vim_visual_line
    );
    assert_eq!(app.vim_registers.get(None), None);
}

/// Phase 3: `gv` reselects the last visual area, `gi` resumes Insert at the
/// last insert position, and `g*`/`g#` search without word boundaries.
#[test]
fn vim_gv_gi_and_gstar_shortcuts() {
    use crate::vim::VimMode;

    // `gv` restores a charwise selection after yanking it.
    let (mut app, _t) = vim_app("abcdef\n");
    type_keys(&mut app, "vll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_char(&mut app, 'y');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.editor.selection, None);
    type_keys(&mut app, "gv");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    let sel = app.editor.selection.expect("gv restores the selection");
    assert_eq!(sel.normalised(), ((0, 0), (0, 3)));
    // `gv` also restores Visual Line mode.
    type_char(&mut app, 'V');
    type_char(&mut app, 'y');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_keys(&mut app, "gv");
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    assert_eq!(app.editor.selection.unwrap().normalised(), ((0, 0), (0, 6)));

    // `gi` returns to where Insert last ended and enters Insert there.
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    type_char(&mut app, 'i');
    type_keys(&mut app, "XY");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "oXYne");
    type_char(&mut app, 'G');
    assert_eq!(app.editor.cursor_row, 2);
    type_keys(&mut app, "gi");
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert_eq!(app.editor.cursor_row, 0);
    assert_eq!(app.editor.cursor_col, 3);
    type_char(&mut app, 'Z');
    assert_eq!(app.editor.lines[0], "oXYZne");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // `*` matches the whole word; `g*` matches the substring inside words.
    let (mut app, _t) = vim_app("foo foobar foo\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, '*');
    assert_eq!(app.editor.cursor_col, 11, "* skips the foobar inside match");
    let (mut app, _t) = vim_app("foo foobar foo\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "g*");
    assert_eq!(app.editor.cursor_col, 4, "g* matches inside foobar");
}

/// Phase 3: `.` repeats the last change — single-step actions, Insert-mode
/// changes (including `cw`/`o`/counts), a fresh count override, and one undo
/// step for the replay.
#[test]
fn vim_dot_repeats_changes_and_overrides_count() {
    // `x` then `.` and `2.` (2 replaces the original count).
    let (mut app, _t) = vim_app("abcdef\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines[0], "bcdef");
    type_char(&mut app, '.');
    assert_eq!(app.editor.lines[0], "cdef");
    type_keys(&mut app, "2.");
    assert_eq!(app.editor.lines[0], "ef");

    // One undo reverts only the `.` replay.
    let (mut app, _t) = vim_app("abcdef\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, 'x');
    type_char(&mut app, '.');
    assert_eq!(app.editor.lines[0], "cdef");
    type_char(&mut app, 'u');
    assert_eq!(
        app.editor.lines[0], "bcdef",
        "u undoes the whole replay as one step"
    );
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines[0], "abcdef");

    // `r{char}` and `J` repeat.
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "rX");
    assert_eq!(app.editor.lines[0], "Xne");
    type_char(&mut app, 'l');
    type_char(&mut app, '.');
    assert_eq!(app.editor.lines[0], "XXe");
    type_char(&mut app, 'J');
    assert_eq!(app.editor.lines[0], "XXe two");

    // `i...<Esc>` repeats the typed text at the new cursor position.
    let (mut app, _t) = vim_app("base\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "ihello");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "hellobase");
    type_keys(&mut app, "$.");
    assert_eq!(
        app.editor.lines[0], "hellobashelloe",
        ". replays ihello before the EOL cursor char"
    );

    // `cw` + typed text repeats the whole change at the next word.
    let (mut app, _t) = vim_app("one two three\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "cwONE");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "ONE two three");
    type_keys(&mut app, "w.");
    assert_eq!(app.editor.lines[0], "ONE ONE three");

    // `2oabc<Esc>` opens two lines; a later `2.` opens two more with the text.
    let (mut app, _t) = vim_app("top\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "2oabc");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, ["top", "abc", "abc"]);
    type_keys(&mut app, "2.");
    assert_eq!(app.editor.lines, ["top", "abc", "abc", "abc", "abc"]);

    // `3iabc<Esc>` repeats the insert three times, and `4.` uses four.
    let (mut app, _t) = vim_app("x\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_keys(&mut app, "3iabc");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "abcabcabcx");
    app.editor.cursor_col = 0;
    type_keys(&mut app, "4.");
    assert_eq!(
        app.editor.lines[0],
        format!("{}x", "abc".repeat(7)),
        "4. replays the insert override four times"
    );

    // A failed find-change does not replace the last real change.
    let (mut app, _t) = vim_app("abc\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines[0], "bc");
    type_keys(&mut app, "dfz");
    assert_eq!(app.editor.lines[0], "bc");
    type_char(&mut app, '.');
    assert_eq!(
        app.editor.lines[0], "c",
        "the failed dfz left the x change as `.`"
    );
}

/// Phase 2: Vim-aware keybindings.json rows — mode scoping, `<leader>`
/// expansion, multi-key Insert mappings with flush/timeout fallback, command
/// targets, recursive expansion, and the non-Vim safety gate.
#[test]
fn vim_user_keymaps_remap_modes_leader_fallback_and_timeout() {
    use crate::keymap::Keymap;
    use crate::vim::VimMode;
    let (mut app, _t) = vim_app("    alpha beta\ngamma delta\n");
    app.keymap = Keymap::from_json(
        r#"[
            {"key": "H", "vim": "^", "when": "vim_normal"},
            {"key": "j k", "vim": "<Esc>", "when": "vim_insert"},
            {"key": "<leader> p", "command": "quick_open", "when": "vim_normal || vim_any_visual"},
            {"key": "Q", "vim": "H", "recursive": true, "when": "vim_normal"}
        ]"#,
    );
    app.rebuild_vim_remap();

    // Normal-only H maps to `^` (first non-blank).
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 10;
    type_char(&mut app, 'H');
    assert_eq!(app.editor.cursor_col, 4, "H -> ^ in normal mode");

    // Recursive Q -> H -> ^ expands through the remap layer.
    app.editor.cursor_col = app.editor.lines[0].chars().count() - 1;
    type_char(&mut app, 'Q');
    assert_eq!(
        app.editor.cursor_col, 4,
        "recursive Q -> H -> ^ expands twice"
    );

    // Insert j k exits to Normal; the first key waits without typing.
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    let before = app.editor.lines.clone();
    type_char(&mut app, 'j');
    assert_eq!(app.editor.lines, before, "j is held as a remap prefix");
    assert_eq!(app.vim_remap.pending_display().as_deref(), Some("j"));
    type_char(&mut app, 'k');
    assert_eq!(app.vim.mode(), VimMode::Normal, "jk -> <Esc>");
    assert_eq!(app.editor.lines, before);

    // An incomplete prefix flushes both keys as ordinary Insert input.
    type_char(&mut app, 'i');
    type_char(&mut app, 'j');
    type_char(&mut app, 'a');
    assert_eq!(app.vim.mode(), VimMode::Insert, "ja is not a mapping");
    assert!(
        app.editor.lines[0].contains("ja alpha beta"),
        "flush inserts j then a: {:?}",
        app.editor.lines[0]
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // A lone prefix resolves at timeout into the same ordinary input.
    type_char(&mut app, 'i');
    let len_before = app.editor.lines[0].chars().count();
    type_char(&mut app, 'j');
    assert!(app.vim_remap.has_pending());
    assert!(app.expire_vim_remap(std::time::Instant::now() + std::time::Duration::from_secs(2)));
    assert!(!app.vim_remap.has_pending());
    assert_eq!(
        app.editor.lines[0].chars().count(),
        len_before + 1,
        "timeout flushes j into the buffer"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // <leader> p runs a croft Command in Normal and in Visual mode.
    type_char(&mut app, '\\');
    assert!(
        app.vim_remap.has_pending(),
        "leader waits for the second key"
    );
    type_char(&mut app, 'p');
    assert!(app.file_finder.is_some(), "<leader> p runs quick_open");
    app.file_finder = None;

    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_char(&mut app, 'v');
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_char(&mut app, '\\');
    type_char(&mut app, 'p');
    assert!(
        app.file_finder.is_some(),
        "vim_any_visual also matches <leader> p"
    );
    app.file_finder = None;
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Non-Vim editing never reaches the Vim mapping layer: H types H.
    app.keymap = Keymap::from_json(r#"[{"key": "H", "vim": "^", "when": "vim_normal"}]"#);
    app.rebuild_vim_remap();
    app.vim.enabled = false;
    app.editor.cursor_row = 1;
    app.editor.cursor_col = 0;
    app.editor.selection = None;
    let before = app.editor.lines[1].clone();
    type_char(&mut app, 'H');
    assert_eq!(
        app.editor.lines[1],
        format!("H{before}"),
        "H types normally when Vim is off"
    );
}

/// Phase 2: the default `vim.handle_keys` gives conflicting Ctrl chords to
/// Vim in Normal/Visual modes, keeps Insert-mode editor behaviour, and lets a
/// `handle_keys` override hand a chord back to croft.
#[test]
fn vim_handle_keys_default_and_override() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app(
        &(0..80)
            .map(|i| format!("foo bar foo line {i}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    app.editor.selection = None;
    let ctrl_d = key(KeyCode::Char('d'), KeyModifiers::CONTROL);
    app.handle_key(ctrl_d).unwrap();
    assert!(
        app.editor.cursor_row > 0,
        "Normal Ctrl+D is Vim half-page down by default (row {})",
        app.editor.cursor_row
    );
    assert!(
        app.editor.selection.is_none() && !app.editor.has_multi_cursor(),
        "the default does not reach Add Selection to Next Match"
    );

    // Override <C-d>: false -> the chord goes back to croft's editor.
    app.applied_settings
        .vim
        .handle_keys
        .insert(String::from("<C-d>"), false);
    app.rebuild_vim_remap();
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    app.editor.selection = None;
    app.handle_key(ctrl_d).unwrap();
    assert!(
        app.editor.selection.is_some(),
        "handle_keys false leaves Ctrl+D to select-next-occurrence"
    );
    assert_eq!(app.editor.cursor_row, 0, "no half-page motion happened");

    // Insert mode keeps its own Ctrl+D route regardless of the default.
    let (mut app2, _t2) = vim_app("foo bar foo");
    app2.keymap = Keymap::from_json(r#"[]"#);
    app2.rebuild_vim_remap();
    app2.editor.cursor_row = 0;
    app2.editor.cursor_col = 0;
    type_char(&mut app2, 'i');
    assert_eq!(app2.vim.mode(), crate::vim::VimMode::Insert);
    app2.handle_key(ctrl_d).unwrap();
    assert!(
        app2.editor.selection.is_some(),
        "Insert-mode Ctrl+D reaches Add Selection to Next Match"
    );
}

/// Phase 2: an explicit user mapping on a conflicting Ctrl chord wins over both
/// the editor's built-in shortcut and the default `handle_keys` claim.
#[test]
fn vim_user_mapping_wins_over_editor_shortcuts() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app("abcdef\n");
    app.keymap =
        Keymap::from_json(r#"[{"key": "ctrl+d", "vim": "x", "when": "vim_normal || vim_visual"}]"#);
    app.rebuild_vim_remap();
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    app.editor.selection = None;
    app.handle_key(key(KeyCode::Char('d'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(
        app.editor.lines[0], "bcdef",
        "normal-mode Ctrl+D mapping runs `x` before host multi-cursor"
    );
    assert!(app.editor.selection.is_none());
    assert!(!app.editor.has_multi_cursor());
}

/// Phase 2: config.json's `vim.timeoutlen` drives remap expiry, and
/// VSCodeVim-style mappings/config lists produce the same engine as
/// keybindings.json (including `vim.remap` and `commands`).
#[test]
fn vim_config_mappings_vim_remap_and_timeoutlen() {
    use crate::keymap::Keymap;
    use crate::prefs::VimModeKeyBinding;
    let (mut app, _t) = vim_app("abcdef\nbcdefg\ncdefgh\ndefghi\nefghij\nfghijk\nghijkl\n");
    app.applied_settings
        .vim
        .normal_mode_key_bindings_non_recursive
        .push(VimModeKeyBinding {
            before: vec![String::from("Q")],
            after: vec![String::from("x")],
            commands: Vec::new(),
        });
    app.applied_settings
        .vim
        .operator_pending_mode_key_bindings_non_recursive
        .push(VimModeKeyBinding {
            before: vec![String::from("W")],
            after: vec![String::from("w")],
            commands: Vec::new(),
        });
    app.keymap = Keymap::from_json(
        r#"[{"key": "ctrl+j", "command": "vim.remap", "args": {"after": ["5", "j"]}, "when": "vim_normal"}]"#,
    );
    app.rebuild_vim_remap();

    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, 'Q');
    assert_eq!(
        app.editor.lines[0], "bcdef",
        "config normal-mode mapping Q -> x"
    );

    app.handle_key(key(KeyCode::Char('j'), KeyModifiers::CONTROL))
        .unwrap();
    assert_eq!(
        app.editor.cursor_row, 5,
        "vim.remap after [5, j] moves 5 lines"
    );

    // A timeoutlen shorter than the wait resolves a pending prefix early; a
    // longer one leaves it buffered.
    let (mut app2, _t2) = vim_app("abcdef\n");
    app2.applied_settings.vim.timeoutlen = 50;
    app2.keymap = Keymap::from_json(r#"[{"key": "j k", "vim": "<Esc>", "when": "vim_insert"}]"#);
    app2.rebuild_vim_remap();
    type_char(&mut app2, 'i');
    type_char(&mut app2, 'j');
    assert!(
        !app2.expire_vim_remap(std::time::Instant::now() + std::time::Duration::from_millis(10)),
        "10ms is before timeoutlen=50"
    );
    assert!(
        app2.expire_vim_remap(std::time::Instant::now() + std::time::Duration::from_millis(60))
    );
    assert_eq!(app2.editor.lines[0], "jabcdef");
}

/// Phase 1: the status bar shows pending Vim state (`2d`, a held remap
/// prefix), and the terminal cursor shape follows Normal/Insert/operator
/// pending through DECSCUSR.
#[test]
fn vim_showcmd_pending_bar_and_cursor_shape_states() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app("abcdef\n");
    app.keymap =
        Keymap::from_json(r#"[{"key": "z q", "command": "quick_open", "when": "vim_normal"}]"#);
    app.rebuild_vim_remap();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 20)).unwrap();
    term.draw(|f| app.render(f)).unwrap();

    // Cursor shape: Normal block, Insert bar, pending operator underline.
    app.software_cursor_blink = false;
    app.screen_reader = false;
    app.caret_style_sent = (u8::MAX, false);
    let mut out = Vec::new();
    app.sync_caret_style_to(&mut out);
    assert_eq!(out, b"\x1b[1 q", "Normal = steady block");

    type_char(&mut app, 'i');
    out.clear();
    app.sync_caret_style_to(&mut out);
    assert_eq!(out, b"\x1b[5 q", "Insert = steady bar");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    type_char(&mut app, '2');
    type_char(&mut app, 'd');
    assert_eq!(app.vim.pending_display().as_deref(), Some("2d"));
    out.clear();
    app.sync_caret_style_to(&mut out);
    assert_eq!(out, b"\x1b[3 q", "pending operator = steady underline");
    term.draw(|f| app.render(f)).unwrap();
    let screen = screen_text(&term);
    assert!(
        screen.contains("2d"),
        "the status bar echoes the pending operator:\n{screen}"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // A held remap prefix is echoed too.
    type_char(&mut app, 'z');
    assert_eq!(app.vim_remap.pending_display().as_deref(), Some("z"));
    term.draw(|f| app.render(f)).unwrap();
    let screen = screen_text(&term);
    assert!(screen.contains("z"), "the status bar echoes `z`:\n{screen}");
}

/// Phase 4: `m{a-zA-Z}` stores a mark; `'` jumps linewise to its first
/// non-blank and `` ` `` to the exact column; `''` hops back, `'<`/`'>`
/// reach the last visual bounds and `'.`/`'^` the last change/insertion.
#[test]
fn vim_marks_named_linewise_exact_and_special() {
    let (mut app, _t) = vim_app("alpha beta\ngamma delta\nomega six\n");
    // `ma` on row 2, column 0.
    type_keys(&mut app, "jj");
    type_keys(&mut app, "ma");
    // `mb` on row 0, column 3.
    type_keys(&mut app, "gglll");
    type_keys(&mut app, "mb");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 3));

    // `'b` goes to mark b's first non-blank (row 0, col 0).
    type_keys(&mut app, "'b");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
    // `` `b `` goes to the exact row/column.
    type_keys(&mut app, "`b");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 3));
    // `'a` from row 0 goes to row 2 (first non-blank).
    type_keys(&mut app, "'a");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 0));
    // `''` jumps back to where `'a` started (linewise -> row 0, col 0)...
    type_keys(&mut app, "''");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
    // ...and again to row 2.
    type_keys(&mut app, "''");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 0));

    // Unknown mark leaves the cursor alone.
    type_keys(&mut app, "'z");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 0));
    assert!(app.status.starts_with("E20: Mark not set"));

    // Visual bounds: Vj selects rows 0..1; Esc remembers them for '< and '>.
    type_keys(&mut app, "ggVj");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "G");
    assert_eq!(app.editor.cursor_row, 2);
    type_keys(&mut app, "'<");
    assert_eq!(app.editor.cursor_row, 0);
    type_keys(&mut app, "G'>");
    assert_eq!(app.editor.cursor_row, 1);

    // `'.` and `'^` reach the last change and last insertion.
    type_keys(&mut app, "ggiX");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "Xalpha beta");
    type_keys(&mut app, "G'^");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
    type_keys(&mut app, "G`^");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 1));
    type_keys(&mut app, "G'.");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
}

/// Phase 4: incsearch previews the first match while typing `/` or `?`,
/// commits on Enter at the previewed match (including one under the origin
/// cursor), restores the origin on Esc and clears stale previews.
#[test]
fn vim_incsearch_previews_commits_and_cancels() {
    use crate::vim::VimMode;
    let (mut app, _t) = vim_app("one two\nneedle here\nanother needle\n");

    // Typing `/need` moves to row 1 while still in Search mode.
    type_char(&mut app, '/');
    type_keys(&mut app, "need");
    assert_eq!(app.vim.mode(), VimMode::Search);
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (1, 0),
        "incsearch previews the first match"
    );
    assert!(app.editor.active_search_match.is_some());

    // Backspacing to a still-matching prefix keeps the preview.
    app.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE))
        .unwrap();
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 0));

    // Esc restores the origin and clears the preview.
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
    assert!(app.editor.active_search_match.is_none());

    // A pattern with no match leaves the cursor at the origin.
    type_char(&mut app, '/');
    type_keys(&mut app, "zzz");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 0));
    assert!(app.editor.active_search_match.is_none());
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // Enter commits at the previewed match, not the one after it.
    type_char(&mut app, '/');
    type_keys(&mut app, "needle");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 0));
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 0));
    // `n` moves to the next match from there (row 2, "another needle").
    type_char(&mut app, 'n');
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 8));

    // Backward incsearch from row 2, col 8: `?needle` previews row 2? From
    // the cursor at (2,8), backward skips the match at the origin and finds
    // row 1; Enter commits there.
    app.editor.cursor_row = 2;
    app.editor.cursor_col = 8;
    type_char(&mut app, '?');
    type_keys(&mut app, "needle");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 0));
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (1, 0));

    // Esc during Visual search restores the visual selection and cursor.
    type_keys(&mut app, "ggV");
    type_char(&mut app, '/');
    type_keys(&mut app, "needle");
    assert_eq!(app.editor.cursor_row, 1);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    assert_eq!(app.editor.cursor_row, 0);
    assert!(app.editor.selection.is_some());
}

/// Phase 4: Insert-mode `Ctrl+h`, `Ctrl+w`, `Ctrl+u`, `Ctrl+o` and
/// `Ctrl+r{reg}`, including their `.` replay behaviour.
#[test]
fn vim_insert_ctrl_shortcuts() {
    use crate::vim::VimMode;
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    let (mut app, _t) = vim_app("alpha beta\n");
    type_char(&mut app, 'i');
    type_keys(&mut app, "one two");
    app.handle_key(ctrl('w')).unwrap();
    assert_eq!(app.editor.lines[0], "one alpha beta");
    app.handle_key(ctrl('u')).unwrap();
    assert_eq!(app.editor.lines[0], "alpha beta");
    type_keys(&mut app, "AB");
    app.handle_key(ctrl('h')).unwrap();
    assert_eq!(app.editor.lines[0], "Aalpha beta");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Ctrl+o runs one Normal command and returns to Insert.
    let (mut app, _t) = vim_app("abc\n");
    type_char(&mut app, 'i');
    type_char(&mut app, 'X');
    app.handle_key(ctrl('o')).unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_char(&mut app, 'x');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    assert_eq!(app.editor.lines[0], "Xbc");
    type_char(&mut app, 'Y');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "XYbc");
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Ctrl+o followed by Esc returns to Insert, not Normal.
    type_char(&mut app, 'i');
    app.handle_key(ctrl('o')).unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Ctrl+r{reg} inserts the named register's text.
    let (mut app, _t) = vim_app("hello world\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_char(&mut app, 'w');
    type_keys(&mut app, "\"ayw");
    type_keys(&mut app, "ggi");
    type_char(&mut app, 'X');
    app.handle_key(ctrl('r')).unwrap();
    type_char(&mut app, 'a');
    assert_eq!(app.editor.lines[0], "Xworldhello world");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // Ctrl+w inside an Insert session is replayed by `.`: open a fresh line,
    // type `zz`, erase it with Ctrl+w and type `YY`; `.` repeats all of it.
    let (mut app, _t) = vim_app("one two three\n");
    type_char(&mut app, 'o');
    type_keys(&mut app, "zz");
    app.handle_key(ctrl('w')).unwrap();
    type_keys(&mut app, "YY");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines, ["one two three", "YY"]);
    type_keys(&mut app, "gg");
    type_char(&mut app, '.');
    assert_eq!(app.editor.lines, ["one two three", "YY", "YY"]);
    assert_eq!(app.vim.mode(), VimMode::Normal);
}

/// Code-review regression coverage: modal isolation, `vim.handle_keys`
/// fallthrough (`<C-u>: false`, default `<C-c>`), and remap flush/tail replay.
#[test]
fn vim_review_fixes_modals_handle_keys_and_remaps() {
    use crate::keymap::Keymap;
    use crate::vim::VimMode;
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // 1. Open modals (`pending_discard` etc.) must not be hijacked by Vim remap
    //    or `vim.handle_keys`.
    let (mut app, _t) = vim_app("hello world\n");
    app.keymap = Keymap::from_json(r#"[{"key": "n", "vim": "x", "when": "vim_normal"}]"#);
    app.rebuild_vim_remap();
    app.pending_discard = Some(crate::app::PendingDiscard {
        root: std::path::PathBuf::from("."),
        rel_path: String::from("dummy.txt"),
        untracked: false,
        staged: false,
    });
    type_char(&mut app, 'n');
    assert!(
        app.pending_discard.is_none(),
        "modal received 'n' instead of Vim remap"
    );
    assert_eq!(
        app.editor.lines[0], "hello world",
        "Vim remap did not edit buffer beneath modal"
    );

    // 2. `vim.handle_keys: {"<C-u>": false}` lets Ctrl+u fall through to croft
    //    (`kill_to_bol`) instead of being consumed by `vim_feed_editor_key`.
    let (mut app, _t) = vim_app("alpha beta\nsecond\n");
    app.applied_settings
        .vim
        .handle_keys
        .insert(String::from("<C-u>"), false);
    app.rebuild_vim_remap();
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 6;
    app.handle_key(ctrl('u')).unwrap();
    assert_eq!(
        app.editor.lines[0], "beta",
        "<C-u>: false handed Ctrl+u back to croft kill_to_bol"
    );

    // 3. Default `Ctrl+c` stays with croft (Copy) and does not interrupt Insert
    //    or Visual mode, while `<C-c>: true` makes Vim treat it as interrupt.
    let (mut app, _t) = vim_app("abcdef\n");
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.handle_key(ctrl('c')).unwrap();
    assert_eq!(
        app.vim.mode(),
        VimMode::Insert,
        "default Ctrl+c must not abort Insert mode"
    );
    app.applied_settings
        .vim
        .handle_keys
        .insert(String::from("<C-c>"), true);
    app.rebuild_vim_remap();
    app.handle_key(ctrl('c')).unwrap();
    assert_eq!(
        app.vim.mode(),
        VimMode::Normal,
        "<C-c>: true lets Vim handle Ctrl+c as interrupt"
    );

    // 4. `jjk` with `jk -> <Esc>` flushes the first `j` and still triggers `jk`.
    let (mut app, _t) = vim_app("abc\n");
    app.keymap = Keymap::from_json(r#"[{"key": "j k", "vim": "<Esc>", "when": "vim_insert"}]"#);
    app.rebuild_vim_remap();
    type_keys(&mut app, "ijjk");
    assert_eq!(app.vim.mode(), VimMode::Normal, "jjk triggered jk -> <Esc>");
    assert_eq!(app.editor.lines[0], "jabc", "only the first j was inserted");

    // 5. CandidateThenReplay tail re-enters the remap engine (chained mapping).
    let (mut app, _t) = vim_app("abcdef\n");
    app.keymap = Keymap::from_json(
        r#"[
            {"key": "g f", "vim": "l", "when": "vim_normal"},
            {"key": "g f g", "vim": "$", "when": "vim_normal"},
            {"key": "Q", "vim": "x", "when": "vim_normal"}
        ]"#,
    );
    app.rebuild_vim_remap();
    type_keys(&mut app, "gfQ");
    assert_eq!(
        app.editor.lines[0], "acdef",
        "gf moved right to 'b', then tail 'Q' remapped to 'x' and deleted 'b'"
    );
}

/// Code-review regression coverage: failed `c` operator `.` session cleanup,
/// visual charwise/linewise paste, visual mode switching anchor retention,
/// visual `:` `gv` memory, `Ctrl+w s`/`v` orientation, single-undo `3i`,
/// `3i<C-r>a`, and `"ad/foo`.
#[test]
fn vim_review_fixes_dot_visual_paste_and_modes() {
    use crate::vim::VimMode;

    // 1. Failed `ci(` must not wedge `.` recording for subsequent edits.
    let (mut app, _t) = vim_app("alpha beta\n");
    type_keys(&mut app, "ci(");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines[0], "lpha beta");
    type_char(&mut app, '.');
    assert_eq!(
        app.editor.lines[0], "pha beta",
        "x recorded for `.` after failed ci("
    );

    // 2. `.` repeating a recorded `ci(` on a line with no parens must not inject keys.
    let (mut app, _t) = vim_app("(old)\nplain\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 2;
    type_keys(&mut app, "ci(NEW");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "(NEW)");
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[1], "plain",
        "failed `.` replay of ci( must not insert NEW into plain"
    );

    // 3. Visual charwise paste replaces exact selection (no +1 column drift).
    let (mut app, _t) = vim_app("abcde\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.vim_registers.record_yank(
        None,
        crate::vim_registers::RegisterEntry::new("XY", crate::vim_registers::RegisterKind::Charwise),
        false,
    );
    app.editor.cursor_col = 1; // 'b'
    type_keys(&mut app, "vllp"); // selects "bcd", replaces with "XY"
    assert_eq!(app.editor.lines[0], "aXYe");

    // 4. Visual Line paste replaces selected line cleanly (middle, last, and single-line).
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "yy"); // yank "one\n"
    type_keys(&mut app, "jVp"); // replace "two" with "one"
    assert_eq!(app.editor.lines, ["one", "one", "three"]);
    type_keys(&mut app, "GV\"0p"); // replace last line "three" with "one"
    assert_eq!(app.editor.lines, ["one", "one", "one"]);

    // 5. Switching `v` -> `V` -> `Ctrl+v` -> `v` keeps the visual anchor.
}

/// Code-review regression coverage: visual mode switching anchor retention,
/// visual `:` `gv` memory, `Ctrl+w s`/`v` orientation, single-undo `3i`,
/// `3i<C-r>a`, and `"ad/foo`.
#[test]
fn vim_review_fixes_visual_modes_splits_and_registers() {
    use crate::vim::VimMode;
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // 5. Switching `v` -> `V` -> `Ctrl+v` -> `v` keeps the visual anchor.
    let (mut app, _t) = vim_app("abcd\nefgh\n");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 1;
    type_keys(&mut app, "vj"); // anchor=(0,1), cursor=(1,1)
    assert_eq!(app.vim.visual_anchor(), Some((0, 1)));
    type_char(&mut app, 'V');
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    assert_eq!(app.vim.visual_anchor(), Some((0, 1)));
    app.handle_key(ctrl('v')).unwrap();
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    assert_eq!(app.vim.visual_anchor(), Some((0, 1)));
    type_char(&mut app, 'v');
    assert_eq!(app.vim.mode(), VimMode::Visual);
    assert_eq!(app.vim.visual_anchor(), Some((0, 1)));
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // 6. Visual `:` records last visual bounds for `gv`.
    let (mut app, _t) = vim_app("foo\nbar\nbaz\n");
    type_keys(&mut app, "Vj:");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    type_keys(&mut app, "gv");
    assert_eq!(app.vim.mode(), VimMode::VisualLine);
    assert_eq!(
        app.editor.selection.unwrap().normalised(),
        ((0, 0), (1, 3))
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // 7. `Ctrl+w s` (horizontal split = SplitDir::Vertical) vs `Ctrl+w v`
    //    (vertical side-by-side split = SplitDir::Horizontal).
    let (mut app, _t) = vim_app("split\n");
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 's');
    assert_eq!(
        app.editor_layout.root_split_dir(),
        Some(crate::app::editor_layout::SplitDir::Vertical),
        "Ctrl+w s creates a top/bottom split matching :sp"
    );
    let (mut app, _t) = vim_app("split\n");
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'v');
    assert_eq!(
        app.editor_layout.root_split_dir(),
        Some(crate::app::editor_layout::SplitDir::Horizontal),
        "Ctrl+w v creates a side-by-side split matching :vs"
    );

    // 8. `3iabc<Esc>` undoes all three repetitions in a single `u`.
    let (mut app, _t) = vim_app("x\n");
    type_keys(&mut app, "3iabc");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "abcabcabcx");
    type_char(&mut app, 'u');
    assert_eq!(
        app.editor.lines[0], "x",
        "single u undoes all 3 repetitions of 3iabc"
    );

    // 9. `3i<C-r>a<Esc>` repeats the inserted register text 3 times.
    let (mut app, _t) = vim_app("hi end\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ayiw");
    app.editor.cursor_col = 0;
    type_keys(&mut app, "3i");
    app.handle_key(ctrl('r')).unwrap();
    type_char(&mut app, 'a');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "hihihihi end");

    // 10. `"ad/foo<Enter>` deletes into register `"a`.
    let (mut app, _t) = vim_app("abc foo\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ad/foo");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "foo");
    assert_eq!(
        app.vim_registers.get(Some('a')).map(|e| e.text),
        Some("abc ".to_string())
    );
}

/// Code-review regression coverage: exclusive `dF`/`dT`, exact-count `2fx`,
/// multi-blank `}`/`{`, verbatim `gJ`, escaped/forward-only `i"`, nested `it`,
/// path-aware `gf`, jump list on `gg`/`G`/`/`, `gp`/`gP`, `:%y+`, `:s///c`
/// cursor & `Ctrl+c`, `smartcase` escapes, modified `Enter`, overflow counts,
/// `Ctrl+[` in `Ctrl+o`, and visual exit on jumps.
#[test]
fn vim_review_fixes_motions_textobjects_ex_and_jumps() {

    // 1. Backward `dF` / `dT` are exclusive (keep char under cursor).
    let (mut app, _t) = vim_app("abcdef\n");
    app.editor.cursor_col = 5; // 'f'
    type_keys(&mut app, "dFb");
    assert_eq!(app.editor.lines[0], "af", "dFb keeps 'f' under cursor");
    let (mut app, _t) = vim_app("abcdef\n");
    app.editor.cursor_col = 5; // 'f'
    type_keys(&mut app, "dTb");
    assert_eq!(app.editor.lines[0], "abf", "dTb keeps 'b' and 'f'");

    // 2. `2fx` / `d2fx` aborts on partial match.
    let (mut app, _t) = vim_app("abxcd\n");
    app.editor.cursor_col = 0;
    type_keys(&mut app, "2fx");
    assert_eq!(app.editor.cursor_col, 0, "2fx does not move on partial match");
    type_keys(&mut app, "d2fx");
    assert_eq!(app.editor.lines[0], "abxcd", "d2fx does not delete on partial match");

    // 3. `}` / `{` skip consecutive blank-line runs.
    let (mut app, _t) = vim_app("one\n\n\n\ntwo\nthree\n\nfour\n");
    app.editor.cursor_row = 1; // first blank line
    type_char(&mut app, '}');
    assert_eq!(
        app.editor.cursor_row, 6,
        "}} skips blank run and paragraph body to next blank"
    );
    type_char(&mut app, '{');
    assert_eq!(app.editor.cursor_row, 3, "{{ stops at blank line above two");

    // 4. `gJ` joins verbatim without trimming whitespace.
    let (mut app, _t) = vim_app("foo  \n  bar\n");
    type_keys(&mut app, "gJ");
    assert_eq!(app.editor.lines, ["foo    bar"]);

    // 5. `di"` skips escaped quotes and does not jump backward behind cursor.
    let (mut app, _t) = vim_app("a \"hi \\\"there\\\"\" tail\n");
    app.editor.cursor_col = 5;
    type_keys(&mut app, "di\"");
    assert_eq!(app.editor.lines[0], "a \"\" tail");
    let (mut app, _t) = vim_app("\"prev\" after\n");
    app.editor.cursor_col = 8; // on "after"
    type_keys(&mut app, "di\"");
    assert_eq!(
        app.editor.lines[0], "\"prev\" after",
        "di\" must not match a quote pair behind the cursor"
    );

    // 6. `dit` handles sibling closed tags and nested same-name tags.
}

/// Code-review regression coverage: nested/sibling `dit`, path-aware `gf`,
/// jump list on `gg`/`G`/`/`, `gp`/`gP`.
#[test]
fn vim_review_fixes_tags_gf_jumps_and_gp() {
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // 6. `dit` handles sibling closed tags and nested same-name tags.
    let (mut app, _t) = vim_app("<div><span>a</span>hello</div>\n");
    app.editor.cursor_col = 20; // on "hello"
    type_keys(&mut app, "dit");
    assert_eq!(app.editor.lines[0], "<div></div>");
    let (mut app, _t) = vim_app("<div><div>inner</div></div>\n");
    app.editor.cursor_col = 11; // on "inner"
    type_keys(&mut app, "dit");
    assert_eq!(app.editor.lines[0], "<div><div></div></div>");

    // 7. `gf` opens a file path containing `/` and `.` with `:line`.
    let (mut app, tmp) = vim_app("open sub/target.rs:2 here\n");
    let sub = tmp.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let target = sub.join("target.rs");
    std::fs::write(&target, "line1\nline2\n").unwrap();
    app.editor.cursor_col = 7; // inside "sub/target.rs:2"
    type_keys(&mut app, "gf");
    assert_eq!(app.editor.path.as_deref(), Some(target.as_path()));
    assert_eq!(app.editor.cursor_row, 1);

    // 8. Large jumps (`G`, `/`) record into jump list for `Ctrl+o` and `''`.
    let (mut app, _t) = vim_app("one\ntwo\nthree\nfour\n");
    app.editor.cursor_row = 0;
    type_char(&mut app, 'G');
    assert_eq!(app.editor.cursor_row, 3);
    app.handle_key(ctrl('o')).unwrap();
    assert_eq!(app.editor.cursor_row, 0, "Ctrl+o jumps back after G");
    type_keys(&mut app, "/four");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_row, 3);
    type_keys(&mut app, "''");
    assert_eq!(app.editor.cursor_row, 0, "'' jumps back after /search");

    // 9. `p` lands on last pasted char; `gp` lands after pasted text.
    let (mut app, _t) = vim_app("abcdef\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.vim_registers.record_yank(
        None,
        crate::vim_registers::RegisterEntry::new("XY", crate::vim_registers::RegisterKind::Charwise),
        false,
    );
    app.editor.cursor_col = 0;
    type_char(&mut app, 'p');
    assert_eq!(app.editor.lines[0], "aXYbcdef");
    assert_eq!(app.editor.cursor_col, 2, "p lands on last pasted char 'Y'");
    let (mut app, _t) = vim_app("abcdef\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.vim_registers.record_yank(
        None,
        crate::vim_registers::RegisterEntry::new("XY", crate::vim_registers::RegisterKind::Charwise),
        false,
    );
    app.editor.cursor_col = 0;
    type_keys(&mut app, "gp");
    assert_eq!(app.editor.lines[0], "aXYbcdef");
    assert_eq!(app.editor.cursor_col, 3, "gp lands after pasted text on 'b'");

    // 10. `:%y a` and `:1,1d_` support Ex register arguments.
}

/// Code-review regression coverage: Ex registers (`:%y a`, `:1,1d_`), `:s///c`
/// cursor & `Ctrl+c`, `smartcase` escapes, overflow counts, `Ctrl+[` in
/// `Ctrl+o`, and visual exit on jumps.
#[test]
fn vim_review_fixes_ex_confirm_counts_and_visual_exit() {
    use crate::vim::VimMode;
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // 10. `:%y a` and `:1,1d_` support Ex register arguments.
    let (mut app, _t) = vim_app("one\ntwo\n");
    app.applied_settings.vim.use_system_clipboard = false;
    app.vim_run_ex("%y a");
    assert_eq!(
        app.vim_registers.get(Some('a')).map(|e| e.text),
        Some("one\ntwo\n".to_string())
    );
    app.vim_run_ex("1,1d_");
    assert_eq!(app.editor.lines, ["two"]);
    assert_eq!(
        app.vim_registers.get(None).map(|e| e.text),
        Some("one\ntwo\n".to_string()),
        "d_ used black hole and left unnamed register untouched"
    );

    // 11. `:s///c` focuses/highlights current match and aborts on Ctrl+c.
    let (mut app, _t) = vim_app("one foo\ntwo foo\n");
    app.vim_run_ex("%s/foo/bar/gc");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (0, 4));
    assert_eq!(app.editor.active_search_match, Some((0, 4, 3)));
    app.handle_key(ctrl('c')).unwrap();
    assert!(app.vim_substitute_confirm.is_none());
    assert_eq!(app.editor.active_search_match, None);
    assert_eq!(app.editor.lines, ["one foo", "two foo"]);

    // 12. `smartcase` ignores uppercase Vim escapes like `\Vfoo`.
    let compiled = crate::vim::compile_vim_search_with(r"\Vfoo", true, true).unwrap();
    assert!(
        !compiled.case_sensitive,
        "\\V escape must not trigger smartcase"
    );

    // 13. Huge 20-digit count saturates without panicking.
    let (mut app, _t) = vim_app("a\nb\n");
    type_keys(&mut app, "99999999999999999999j");
    assert_eq!(app.editor.cursor_row, 1);

    // 14. `Ctrl+[` during `Ctrl+o` one-shot returns to Insert mode.
    let (mut app, _t) = vim_app("abc\n");
    type_char(&mut app, 'i');
    app.handle_key(ctrl('o')).unwrap();
    assert_eq!(app.vim.mode(), VimMode::Normal);
    app.handle_key(ctrl('[')).unwrap();
    assert_eq!(app.vim.mode(), VimMode::Insert);
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();

    // 15. Navigation/tab jumps from Visual mode cleanly exit Visual mode.
    let (mut app, _t) = vim_app("abc\ndef\n");
    type_keys(&mut app, "vll");
    assert_eq!(app.vim.mode(), VimMode::Visual);
    type_keys(&mut app, "gt");
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert!(app.editor.selection.is_none());
}

/// Review regression coverage: empty-interior change operators (`ci(`, `ci"`,
/// `cit`, `C`, `s`), search/incsearch advancing past a match at the cursor,
/// linewise `p`/`P` landing on first pasted line's first non-blank, `Ctrl+w`
/// vertical/directional splits & `:only`, `[`/`]` bracket motions, `:set`,
/// per-buffer `a-z` vs global `A-Z` marks, and `.` repeat for `R`/`d/`/`c/`.
#[test]
fn vim_review_empty_changes_incsearch_cursor_linewise_put_and_splits() {
    let ctrl = |c: char| key(KeyCode::Char(c), KeyModifiers::CONTROL);

    // 1. Empty-interior `ci(`, `ci"`, `cit`, `C`, `s` enter Insert mode cleanly.
    let (mut app, _t) = vim_app("()\n\"\"\n<b></b>\n\n");
    type_keys(&mut app, "ci(arg");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "(arg)");
    type_keys(&mut app, "j0ci\"str");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[1], "\"str\"");
    type_keys(&mut app, "j0citok");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[2], "<b>ok</b>");
    type_keys(&mut app, "j0Cline");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[3], "line");

    // 2. `/foo` and `d/foo` when cursor is already on `foo` advance to next `foo`.
    let (mut app, _t) = vim_app("foo bar foo\n");
    type_keys(&mut app, "/foo");
    assert_eq!(
        app.editor.cursor_col, 8,
        "incsearch skips match at origin (0,0)"
    );
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.cursor_col, 8);
    type_char(&mut app, '0');
    type_keys(&mut app, "d/foo");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "foo");

    // 3. Linewise `p` and `P` land on the first pasted line's first non-blank.
    let (mut app, _t) = vim_app("  first\n    second\nthird\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "2yyGp");
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (3, 2),
        "linewise p lands on first pasted line's first non-blank"
    );
    type_keys(&mut app, "ggP");
    assert_eq!(
        (app.editor.cursor_row, app.editor.cursor_col),
        (0, 2),
        "linewise P lands on first pasted line's first non-blank"
    );

    // 4. `Ctrl+w s`, `Ctrl+w k`, `Ctrl+w j`, `Ctrl+w o` / `:only`.
    let (mut app, _t) = vim_app("split\n");
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 's');
    assert_eq!(app.editor_layout.leaf_count(), 2);
    assert_eq!(app.editor_layout.active_dfs_index(), 1);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'k');
    assert_eq!(app.editor_layout.active_dfs_index(), 0, "Ctrl+w k focuses top split");
    app.handle_key(ctrl('w')).unwrap();
    app.handle_key(ctrl('j')).unwrap();
    assert_eq!(
        app.editor_layout.active_dfs_index(),
        1,
        "Ctrl+w Ctrl+j focuses bottom split"
    );
    app.vim_run_ex("only");
    assert_eq!(app.editor_layout.leaf_count(), 1, ":only closes other splits");

    // 5. Bracket jumps `[[`/`]]`, `[(`/`])`, `[{`/`]}` and `:set`.
    let (mut app, _t) = vim_app("fn a()\n{\n  if (x) {\n    y\n  }\n}\n");
    type_keys(&mut app, "]]");
    assert_eq!(app.editor.cursor_row, 1, "]] jumps to top-level {{");
    app.editor.cursor_row = 3;
    app.editor.cursor_col = 4;
    type_keys(&mut app, "[{");
    assert_eq!((app.editor.cursor_row, app.editor.cursor_col), (2, 9));
    app.vim_run_ex("set rnu ic scs wrap");
    assert!(app.applied_settings.vim.ignorecase);
    assert!(app.applied_settings.vim.smartcase);
    assert!(app.editor.wrap_enabled());
    assert_eq!(
        app.line_numbers,
        crate::widgets::editor::LineNumbers::Relative
    );

    // 6. Per-buffer `a-z` marks stay isolated; global `A-Z` marks jump across files.
    let (mut app, tmp) = vim_app("a0\na1\na2\n");
    let first_path = app.editor.path.clone().unwrap();
    let second_path = tmp.path().join("second.txt");
    std::fs::write(&second_path, "b0\nb1\n").unwrap();
    type_keys(&mut app, "jjma");
    type_keys(&mut app, "mA");
    app.vim_run_ex(&format!("e {}", second_path.display()));
    assert_eq!(app.editor.path.as_deref(), Some(second_path.as_path()));
    type_keys(&mut app, "'a");
    assert!(
        app.status.starts_with("E20:"),
        "lowercase mark from first file must not leak into second file"
    );
    type_keys(&mut app, "'A");
    assert_eq!(
        app.editor.path.as_deref(),
        Some(first_path.as_path()),
        "uppercase mark 'A jumps back to first file"
    );
    assert_eq!(app.editor.cursor_row, 2);

    // 7. `R` undoes in a single `u`, and `c/bar<CR>X<Esc>` repeats with `.`.
    let (mut app, _t) = vim_app("abcdef\n");
    type_keys(&mut app, "RXY");
    app.handle_key(key(KeyCode::Right, KeyModifiers::NONE))
        .unwrap();
    type_char(&mut app, 'Z');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "XYcZef");
    type_char(&mut app, 'u');
    assert_eq!(app.editor.lines[0], "abcdef", "R session undoes in one step");

    let (mut app, _t) = vim_app("aa bar bb bar cc\n");
    type_keys(&mut app, "c/bar");
    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE))
        .unwrap();
    type_char(&mut app, 'X');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "Xbar bb bar cc");
    type_keys(&mut app, "l.");
    assert_eq!(app.editor.lines[0], "XXbar cc");
}

/// Vim window keys navigate across the three workbench panes from whichever
/// pane owns the keyboard, including the live terminal: plain `Ctrl+w` is the
/// window prefix in vim mode there too, instead of the shell's delete-word.
#[test]
fn vim_ctrl_w_hjkl_navigates_the_workbench_panes() {
    let (mut app, _t) = vim_app("one\ntwo\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    draw(&mut app, 140, 40);
    assert_eq!(app.focus, Pane::Editor);

    // Editor -> side bar -> editor.
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        app.vim.is_pending_window(),
        "Ctrl+w waits for its direction key in the editor"
    );
    let term = draw_terminal(&mut app, 140, 40);
    assert!(
        status_row(&term).contains("<C-w>"),
        "the pending window prefix shows in the status bar: {:?}",
        status_row(&term)
    );
    type_char(&mut app, 'h');
    assert_eq!(app.focus, Pane::Tree, "Ctrl+w h focuses the side bar");
    assert!(!app.vim_pane_window);

    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'l');
    assert_eq!(app.focus, Pane::Editor, "Ctrl+w l returns to the editor");

    // Editor -> bottom panel -> editor. The second key accepts Ctrl+letter and
    // arrow keys like Vim's own window keys.
    app.handle_key(ctrl('w')).unwrap();
    app.handle_key(ctrl('j')).unwrap();
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w Ctrl+j focuses the bottom panel"
    );
    app.bottom_panel_tab = BottomPanelTab::Terminal;
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'k');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "Ctrl+w k returns from the live shell"
    );

    app.handle_key(ctrl('w')).unwrap();
    app.handle_key(key(KeyCode::Left, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.focus, Pane::Tree, "Ctrl+w Left focuses the side bar");

    // An unknown key after the prefix is swallowed and clears the prefix.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'x');
    assert!(!app.vim_pane_window);
    assert_eq!(app.focus, Pane::Tree);

    // Hidden panes are not navigation targets.
    app.show_terminal = false;
    app.focus_pane(Pane::Editor);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "a hidden bottom panel is not a target"
    );
    app.show_terminal = true;
    app.show_tree = false;
    app.focus_pane(Pane::Editor);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(app.focus, Pane::Editor, "a hidden side bar is not a target");
}

/// `Ctrl+w h/j/k/l` prefers the editor's split grid and only crosses to the
/// side bar or bottom panel at the grid's edge. The cross-pane step follows
/// the rendered geometry: a right-docked side bar or a left-aligned panel
/// moves the neighbours to those sides.
#[test]
fn vim_ctrl_w_prefers_splits_then_crosses_by_geometry() {
    let (mut app, _t) = vim_app("left\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.vim_run_ex("vsplit");
    assert_eq!(app.editor_layout.leaf_count(), 2);
    draw(&mut app, 140, 40);
    // Focus is on the right split.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(
        app.editor_layout.active_dfs_index(),
        0,
        "the split neighbour wins over the side bar"
    );
    assert_eq!(app.focus, Pane::Editor);
    draw(&mut app, 140, 40);
    // The leftmost split has no split to its left: cross to the side bar.
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(
        app.focus,
        Pane::Tree,
        "the edge split crosses to the side bar"
    );

    // Right-docked side bar: l from the editor reaches it, h returns.
    let (mut app, _t) = vim_app("right\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Right;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    draw(&mut app, 140, 40);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'l');
    assert_eq!(
        app.focus,
        Pane::Tree,
        "a right-docked side bar is reached with l"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(app.focus, Pane::Editor);

    // A left-aligned panel runs under the side bar: j from the side bar drops
    // into it; a centered panel does not.
    app.side_bar_position = SideBarPosition::Left;
    app.focus_pane(Pane::Tree);
    app.panel_alignment = PanelAlignment::Center;
    draw(&mut app, 140, 40);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Tree,
        "the centered panel does not sit under the side bar"
    );
    app.panel_alignment = PanelAlignment::Left;
    draw(&mut app, 140, 40);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "the left-aligned panel sits under the side bar"
    );
}

/// On the blank welcome screen (where the side bar starts focused) Vim's
/// window keys still walk the visible workbench: `l` crosses to the welcome
/// editor, `j`/`k` reach the bottom panel and back, and `h` returns.
#[test]
fn vim_ctrl_w_navigates_from_the_welcome_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.show_terminal = true;
    app.show_tree = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.vim.enabled = true;
    assert!(app.editor.is_blank_initial(), "fresh app shows welcome");
    draw(&mut app, 140, 40);
    assert_eq!(app.focus, Pane::Tree, "welcome starts on the side bar");
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        app.vim_pane_window,
        "Ctrl+w arms its window prefix on the welcome screen"
    );
    type_char(&mut app, 'l');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "Ctrl+w l crosses from the side bar to the welcome editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w j reaches the bottom panel from the welcome editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'k');
    assert_eq!(app.focus, Pane::Editor, "Ctrl+w k returns to the editor");
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(app.focus, Pane::Tree, "Ctrl+w h returns to the side bar");
}

/// `Ctrl+w` in a focused side-bar text input belongs to the field, not to
/// Vim's window prefix: in vim mode Search and the commit box delete a word.
#[test]
fn vim_ctrl_w_leaves_sidebar_text_inputs_alone() {
    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::Search);
    app.focus_pane(Pane::Tree);
    draw(&mut app, 140, 40);
    for c in "alpha beta".chars() {
        app.handle_key(key(KeyCode::Char(c), KeyModifiers::NONE))
            .unwrap();
    }
    assert_eq!(app.search.query, "alpha beta");
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        !app.vim_pane_window,
        "Ctrl+w is not the window prefix in a search field"
    );
    assert_eq!(app.search.query, "alpha ", "Ctrl+w deletes the last word");
    assert_eq!(app.focus, Pane::Tree);
    type_char(&mut app, 'x');
    assert_eq!(
        app.search.query, "alpha x",
        "the next key still types into the search field"
    );

    // The Source Control commit message box is the other side-bar text
    // input: Ctrl+w deletes its last word instead of arming pane navigation.
    app.set_sidebar_view(SidebarView::SourceControl);
    app.focus_pane(Pane::Tree);
    app.source_control.status_known = false;
    app.source_control.keys = crate::widgets::source_control::KeyStop::Message;
    app.source_control.message = String::from("alpha beta");
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        !app.vim_pane_window,
        "Ctrl+w is not the window prefix in the commit box"
    );
    assert_eq!(
        app.source_control.message, "alpha ",
        "Ctrl+w deletes the last word in the commit box"
    );
    assert_eq!(app.focus, Pane::Tree);
    type_char(&mut app, 'x');
    assert_eq!(app.source_control.message, "alpha x");
}

/// 历史详情的 COMMIT 消息区是只读的：Vim 开启且 Message stop 获得焦点时，
/// `Ctrl+w` 进入窗口前缀而不是删词或改写只读 message / 工作区提交草稿。
#[test]
fn vim_ctrl_w_arms_window_prefix_in_history_detail_message() {
    use crate::widgets::source_control::{
        CommitDetail, CommitDetailMessage, CommitDetailMode, KeyStop,
    };
    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::SourceControl);
    app.focus_pane(Pane::Tree);
    app.source_control.status_known = false;
    app.source_control.status.in_repo = true;
    app.source_control.set_detail(CommitDetail {
        root: std::path::PathBuf::from("/repo"),
        mode: CommitDetailMode::Single {
            hash: "1111111111111111111111111111111111111111".into(),
            short: "1111111".into(),
        },
        messages: vec![CommitDetailMessage {
            short: "1111111".into(),
            text: "alpha beta".into(),
        }],
        meta: None,
        entries: Vec::new(),
    });
    app.source_control.message = String::from("draft keep");
    app.source_control.message_cursor = app.source_control.message.chars().count();
    app.source_control.keys = KeyStop::Message;
    draw(&mut app, 140, 40);
    assert_eq!(app.source_control.keys, KeyStop::Message);
    let read_only = app.source_control.detail.as_ref().unwrap().messages[0]
        .text
        .clone();
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        app.vim_pane_window,
        "Ctrl+w 在只读历史详情消息区进入窗口前缀"
    );
    assert_eq!(
        app.source_control.detail.as_ref().unwrap().messages[0].text,
        read_only,
        "只读 message 不变"
    );
    assert_eq!(
        app.source_control.message, "draft keep",
        "Ctrl+w 不改写工作区提交草稿"
    );
    type_char(&mut app, 'l');
    assert_eq!(app.focus, Pane::Editor, "Ctrl+w l 从历史详情切到编辑器");
}

/// `Ctrl+w h/j/k/l` navigates panes from the Search side bar too when it is
/// out of editing (the state Ctrl+Alt+F lands in), and from every other
/// side-bar view besides Explorer — only a focused side-bar text input keeps
/// `Ctrl+w` for deleting a word.
#[test]
fn vim_ctrl_w_navigates_from_search_and_every_other_sidebar_view() {
    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::Search);
    app.search.end_editing();
    app.focus_pane(Pane::Tree);
    draw(&mut app, 140, 40);

    app.handle_key(ctrl('w')).unwrap();
    assert!(
        app.vim_pane_window,
        "idle Search lets Ctrl+w arm the window prefix"
    );
    type_char(&mut app, 'l');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "Ctrl+w l crosses from Search to the editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w j reaches the bottom panel from the editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'k');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "Ctrl+w k returns from the bottom panel to the editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(app.focus, Pane::Tree, "Ctrl+w h returns to Search");

    // A key that is not a window direction clears the prefix and leaves
    // Search exactly where it was (and does not type into its idle query).
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'x');
    assert!(!app.vim_pane_window);
    assert_eq!(app.focus, Pane::Tree);
    assert_eq!(app.search.query, "");

    // Every side-bar view outside a focused text input hands Ctrl+w to the
    // pane prefix, not just the Explorer file tree.
    for view in [
        SidebarView::SourceControl,
        SidebarView::Remote,
        SidebarView::RunDebug,
        SidebarView::Extensions,
        SidebarView::Testing,
        SidebarView::CodeQL,
    ] {
        app.set_sidebar_view(view);
        app.focus_pane(Pane::Tree);
        draw(&mut app, 140, 40);
        if view == SidebarView::SourceControl {
            // Drawing settles Source Control's stop to what is on screen; the
            // view opens on its message box, so pick a non-text stop after
            // that to leave no field editing.
            app.source_control.keys = crate::widgets::source_control::KeyStop::Commits;
        }
        app.handle_key(ctrl('w')).unwrap();
        assert!(
            app.vim_pane_window,
            "Ctrl+w must arm the window prefix in {view:?}"
        );
        type_char(&mut app, 'l');
        assert_eq!(
            app.focus,
            Pane::Editor,
            "Ctrl+w l must leave {view:?} for the editor"
        );
    }

    // Search honours the pane geometry too: a right-docked side bar is
    // crossed with h from Search and l from the editor, and a left-aligned
    // bottom panel sits under it so Ctrl+w j drops from Search into it.
    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Right;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::Search);
    app.search.end_editing();
    app.focus_pane(Pane::Tree);
    draw(&mut app, 140, 40);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'h');
    assert_eq!(
        app.focus,
        Pane::Editor,
        "Ctrl+w h crosses from a right-docked Search bar to the editor"
    );
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'l');
    assert_eq!(
        app.focus,
        Pane::Tree,
        "Ctrl+w l returns to the right-docked Search bar"
    );

    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Left;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::Search);
    app.search.end_editing();
    app.focus_pane(Pane::Tree);
    draw(&mut app, 140, 40);
    app.handle_key(ctrl('w')).unwrap();
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w j drops from Search into a left-aligned bottom panel"
    );
}

/// The Explorer's `/` query is a side-bar text input too: in vim mode
/// `Ctrl+w` must not arm the window prefix and swallow or steer the next
/// query character.
#[test]
fn vim_ctrl_w_leaves_explorer_search_input_alone() {
    let (mut app, _t) = vim_app("one\n");
    app.show_tree = true;
    app.sidebar_auto_hide = false;
    app.set_sidebar_view(SidebarView::Explorer);
    app.focus_pane(Pane::Tree);
    draw(&mut app, 140, 40);

    app.handle_key(key(KeyCode::Char('/'), KeyModifiers::NONE))
        .unwrap();
    assert!(app.tree.search_input_active(), "`/` starts the query input");
    app.handle_key(ctrl('w')).unwrap();
    assert!(
        !app.vim_pane_window,
        "Ctrl+w is not the window prefix while typing an Explorer search"
    );
    assert_eq!(app.focus, Pane::Tree);
    type_char(&mut app, 'l');
    assert!(
        app.tree.search_input_active(),
        "the next key still goes into the search input"
    );
    assert_eq!(
        app.focus,
        Pane::Tree,
        "the next key is not a window direction after Ctrl+w"
    );
}

/// An open modal prompt owns every key: `Ctrl+w` does not arm Vim's window
/// prefix from the side bar, and the next key still goes into the prompt.
#[test]
fn vim_ctrl_w_does_not_steal_modal_prompt_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    app.vim.enabled = true;
    app.focus_pane(Pane::Tree);
    app.open_create_prompt(CreateKind::File, tmp.path().to_path_buf());
    for c in "abc".chars() {
        app.handle_key(key(KeyCode::Char(c), KeyModifiers::NONE))
            .unwrap();
    }
    assert_eq!(app.prompt.as_ref().expect("prompt open").buffer, "abc");
    app.handle_key(ctrl('w')).unwrap();
    assert!(!app.vim_pane_window, "the modal prompt owns Ctrl+w");
    assert_eq!(app.prompt.as_ref().expect("prompt open").buffer, "abc");
    type_char(&mut app, 'x');
    assert_eq!(
        app.prompt.as_ref().expect("prompt open").buffer,
        "abcx",
        "the next key still enters the prompt buffer"
    );
    assert_eq!(app.focus, Pane::Tree);
}

/// The status bar's VIM pill is a click toggle in both states: the dim `VIM`
/// pill turns vim mode on, and the mode pill turns it off.
#[test]
fn status_bar_vim_pill_toggles_vim_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let mut app = App::new(tmp.path().to_path_buf()).unwrap();
    let term = draw_terminal(&mut app, 140, 30);
    let row = status_row(&term);
    assert!(row.contains("VIM"), "vim off shows the VIM toggle: {row:?}");
    let chip = app.status_hits.vim;
    assert!(chip.width > 0, "the VIM toggle has a click target");
    left_click(&mut app, chip.x + 1, chip.y);
    assert!(
        app.vim.enabled,
        "clicking VIM turns vim mode on: {}",
        app.status
    );
    assert_eq!(app.status, "vim mode on");

    let term = draw_terminal(&mut app, 140, 30);
    let row = status_row(&term);
    assert!(
        row.contains("NORMAL"),
        "vim on shows the mode pill: {row:?}"
    );
    let chip = app.status_hits.vim;
    assert!(chip.width > 0, "the mode pill has a click target");
    left_click(&mut app, chip.x + 1, chip.y);
    assert!(
        !app.vim.enabled,
        "clicking the mode pill turns vim mode off"
    );
    assert_eq!(app.status, "vim mode off");
    let term = draw_terminal(&mut app, 140, 30);
    assert!(
        status_row(&term).contains("VIM"),
        "the off-state VIM toggle returns"
    );
}

/// Replace mode shares Vim's editing Ctrl chords with Insert mode, so
/// `Ctrl+w` deletes the word before the caret instead of falling through to
/// Close Tab, and the whole session still repeats with `.`.
#[test]
fn vim_replace_ctrl_w_deletes_word_instead_of_closing_the_tab() {
    use crate::vim::VimMode;
    let (mut app, _t) = vim_app("abcdef\nzzzzzz\n");
    let tabs = app.editor.tab_count();

    type_char(&mut app, 'R');
    type_char(&mut app, 'X');
    app.handle_key(ctrl('w')).unwrap();
    assert_eq!(
        app.editor.tab_count(),
        tabs,
        "Ctrl+w must not close the tab in Replace mode"
    );
    assert_eq!(app.vim.mode(), VimMode::Replace);
    assert_eq!(app.editor.lines[0], "bcdef");
    assert_eq!(app.editor.cursor_col, 0);

    type_char(&mut app, 'Y');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "Ycdef");
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // The editing chord was recorded in the Replace session for `.`.
    type_keys(&mut app, "j0");
    type_char(&mut app, '.');
    assert_eq!(app.editor.lines[1], "Yzzzz");

    // Ctrl+h and Ctrl+u stay in Replace too.
    let (mut app, _t) = vim_app("abcdef\n");
    type_keys(&mut app, "RXY");
    app.handle_key(ctrl('h')).unwrap();
    assert_eq!(app.editor.lines[0], "Xcdef");
    app.handle_key(ctrl('u')).unwrap();
    assert_eq!(app.editor.lines[0], "cdef");
    assert_eq!(app.editor.cursor_col, 0);
    assert_eq!(app.vim.mode(), VimMode::Replace);
}

/// A `Ctrl+w` prefix armed in the editor is dropped when focus leaves or the
/// user clicks, so returning to the buffer does not turn the next key into a
/// stale window command.
#[test]
fn vim_ctrl_w_prefix_clears_on_focus_change_and_click() {
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.show_tree = true;
    app.sidebar_auto_hide = false;
    draw(&mut app, 120, 30);
    assert_eq!(app.focus, Pane::Editor);

    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    app.focus_pane(Pane::Tree);
    app.focus_pane(Pane::Editor);
    assert!(
        !app.vim.is_pending_window(),
        "leaving the editor drops its armed window prefix"
    );
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;
    type_char(&mut app, 'j');
    assert_eq!(app.focus, Pane::Editor, "j must move the caret, not panes");
    assert_eq!(app.editor.cursor_row, 1);

    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    let area = app.editor.last_full_area;
    left_click(&mut app, area.x + 2, area.y + 1);
    assert!(
        !app.vim.is_pending_window(),
        "a mouse click drops the armed window prefix"
    );
}

/// Replace mode's `Ctrl+v{char}` and `Ctrl+r{reg}` write with overwrite
/// semantics, the same way `.` replays them.
#[test]
fn vim_replace_ctrl_literal_and_register_match_dot_replay() {
    let (mut app, _t) = vim_app("abcd\nwxyz\n");
    type_char(&mut app, 'R');
    app.handle_key(ctrl('v')).unwrap();
    type_char(&mut app, 'X');
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.editor.lines[0], "Xbcd");
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[1], "Xxyz",
        "`.` must overwrite like the live Replace Ctrl+v"
    );

    let (mut app, _t) = vim_app("1234567890AB\nabcdefgh\nzzzzzzzzzzzz\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "j\"ayw");
    type_keys(&mut app, "k0");
    type_char(&mut app, 'R');
    app.handle_key(ctrl('r')).unwrap();
    type_char(&mut app, 'a');
    assert_eq!(
        app.editor.lines[0], "abcdefgh90AB",
        "Replace Ctrl+r must overwrite rather than insert"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "jj0.");
    assert_eq!(
        app.editor.lines[2], "abcdefghzzzz",
        "`.` must overwrite like the live Replace Ctrl+r"
    );
}

/// A user keybinding chord that wins over built-in handling must also drop an
/// already-armed Ctrl+w prefix, in the editor and in the side bar.
#[test]
fn vim_ctrl_w_prefix_is_cleared_by_a_user_keybinding() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app("one\ntwo\n");
    app.keymap = Keymap::from_json(r#"[{"key": "ctrl+j", "command": "toggle_side_bar"}]"#);
    app.show_tree = true;
    app.sidebar_auto_hide = false;
    draw(&mut app, 120, 30);

    app.focus_pane(Pane::Editor);
    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    app.handle_key(ctrl('j')).unwrap();
    assert!(!app.show_tree, "the user binding ran");
    assert!(
        !app.vim.is_pending_window(),
        "a user binding must drop Vim's armed window prefix"
    );

    app.show_tree = true;
    app.focus_pane(Pane::Tree);
    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim_pane_window);
    app.handle_key(ctrl('j')).unwrap();
    assert!(!app.show_tree, "the user binding ran in the side bar");
    assert!(
        !app.vim_pane_window,
        "a user binding must drop the pane window prefix"
    );
}

/// An armed Ctrl+w prefix owns the next key ahead of Vim remaps: `j` and
/// `Ctrl+j` mappings (including a Command target) must not hijack the window
/// key or leave the prefix armed.
#[test]
fn vim_ctrl_w_prefix_supersedes_vim_remap() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app("one\ntwo\nthree\nfour\nfive\nsix\n");
    app.show_tree = true;
    app.show_terminal = true;
    app.side_bar_position = SideBarPosition::Left;
    app.panel_alignment = PanelAlignment::Center;
    app.sidebar_auto_hide = false;
    app.keymap = Keymap::from_json(
        r#"[
            {"key": "j", "vim": "5j", "when": "vim_normal"},
            {"key": "ctrl+j", "command": "toggle_side_bar", "when": "vim_normal"}
        ]"#,
    );
    app.rebuild_vim_remap();
    draw(&mut app, 140, 40);
    assert_eq!(app.focus, Pane::Editor);

    // The mapping works when no window prefix is armed.
    type_char(&mut app, 'j');
    assert_eq!(app.editor.cursor_row, 5, "normal-mode `j` mapping runs");
    app.editor.cursor_row = 0;
    app.editor.cursor_col = 0;

    // Ctrl+w j is a window command, not `j` -> 5j.
    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    type_char(&mut app, 'j');
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w j focuses the bottom panel despite the `j` mapping"
    );
    assert!(!app.vim.is_pending_window());
    assert_eq!(app.editor.cursor_row, 0, "the `j` mapping must not run");

    // Ctrl+w Ctrl+j likewise wins over a Command-target remap.
    app.show_tree = true;
    app.focus_pane(Pane::Editor);
    app.editor.cursor_row = 0;
    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    app.handle_key(ctrl('j')).unwrap();
    assert_eq!(
        app.focus,
        Pane::Terminal,
        "Ctrl+w Ctrl+j focuses the bottom panel despite the Ctrl+j mapping"
    );
    assert!(app.show_tree, "the toggle_side_bar mapping must not run");
    assert!(!app.vim.is_pending_window());
}

/// A multi-key remap starting with `g` must not swallow the key after Ctrl+w
/// as a buffered prefix, nor leave the window prefix armed.
#[test]
fn vim_ctrl_w_prefix_consumes_a_remap_prefix_key() {
    use crate::keymap::Keymap;
    let (mut app, _t) = vim_app("one\ntwo\nthree\n");
    app.keymap = Keymap::from_json(r#"[{"key": "g k", "vim": "<Esc>", "when": "vim_normal"}]"#);
    app.rebuild_vim_remap();

    app.editor.cursor_row = 1;
    app.editor.cursor_col = 0;
    app.handle_key(ctrl('w')).unwrap();
    assert!(app.vim.is_pending_window());
    type_char(&mut app, 'g');
    assert!(
        !app.vim.is_pending_window(),
        "the window command consumed g and cleared the prefix"
    );
    assert!(
        !app.vim_remap.has_pending(),
        "g was not buffered as a remap prefix while Ctrl+w was armed"
    );
    type_char(&mut app, 'j');
    assert_eq!(app.focus, Pane::Editor);
    assert_eq!(
        app.editor.cursor_row, 2,
        "j moves the caret normally afterwards"
    );
}

/// Literal `Ctrl+v{char}` / `Ctrl+r{reg}` writes never auto-close pairs, at a
/// line end or under overwrite, and `.` replays them with the same literal
/// semantics.
#[test]
fn vim_literal_chords_do_not_auto_close() {
    // Replace Ctrl+v with `(` at a line end: single character, live and `.`.
    let (mut app, _t) = vim_app("(\n\n\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ax");
    type_keys(&mut app, "j");
    type_char(&mut app, 'R');
    app.handle_key(ctrl('v')).unwrap();
    type_char(&mut app, '(');
    assert_eq!(
        app.editor.lines[1], "(",
        "Replace Ctrl+v must not auto-close a bracket at a line end"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[2], "(",
        "`.` replay of Replace Ctrl+v must stay literal"
    );

    // Replace Ctrl+r with the `(` register: single character, live and `.`.
    let (mut app, _t) = vim_app("(\n\n\n");
    app.applied_settings.vim.use_system_clipboard = false;
    type_keys(&mut app, "\"ax");
    type_keys(&mut app, "j");
    type_char(&mut app, 'R');
    app.handle_key(ctrl('r')).unwrap();
    type_char(&mut app, 'a');
    assert_eq!(
        app.editor.lines[1], "(",
        "Replace Ctrl+r must not auto-close a bracket at a line end"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[2], "(",
        "`.` replay of Replace Ctrl+r must stay literal"
    );

    // Overwrite positions still replace the character under the caret.
    let (mut app, _t) = vim_app("abc\nxyz\n");
    type_char(&mut app, 'R');
    app.handle_key(ctrl('v')).unwrap();
    type_char(&mut app, '(');
    assert_eq!(
        app.editor.lines[0], "(bc",
        "Replace Ctrl+v overwrites under the caret"
    );
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[1], "(yz",
        "`.` replay overwrites under the caret"
    );

    // Insert Ctrl+v stays literal on `.` replay too.
    let (mut app, _t) = vim_app("\n\n\n");
    type_keys(&mut app, "i");
    app.handle_key(ctrl('v')).unwrap();
    type_char(&mut app, '(');
    assert_eq!(app.editor.lines[0], "(");
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    type_keys(&mut app, "j0.");
    assert_eq!(
        app.editor.lines[1], "(",
        "`.` replay of Insert Ctrl+v must stay literal"
    );
}

/// 只读汇编视图的 Vim 动作过滤矩阵：导航、yank、搜索与分屏命令放行，
/// 所有会改写缓冲区或进入 Insert/Replace 的动作拒绝。
#[test]
fn vim_edit_action_classification_for_read_only_views() {
    use crate::app::editor_input::vim_action_is_edit;
    use crate::vim::{InsertAt, Motion, Op, PasteAt, SearchDir, Target, VimAction};
    assert!(!vim_action_is_edit(&VimAction::Move(Motion::Right, 1)));
    assert!(!vim_action_is_edit(&VimAction::Operate {
        op: Op::Yank,
        target: Target::Lines,
        count: 1,
    }));
    assert!(!vim_action_is_edit(&VimAction::VisualOperate(Op::Yank)));
    assert!(!vim_action_is_edit(&VimAction::Search {
        dir: SearchDir::Forward,
        pattern: String::from("x"),
        count: 1,
        op: Some(Op::Yank),
    }));
    assert!(!vim_action_is_edit(&VimAction::RunEx(String::from("vsp"))));
    assert!(!vim_action_is_edit(&VimAction::SplitEditor));
    assert!(!vim_action_is_edit(&VimAction::VsplitEditor));

    assert!(vim_action_is_edit(&VimAction::Insert(InsertAt::Cursor)));
    assert!(vim_action_is_edit(&VimAction::InsertCounted(InsertAt::Cursor, 2)));
    assert!(vim_action_is_edit(&VimAction::EnterReplace));
    assert!(vim_action_is_edit(&VimAction::Operate {
        op: Op::Delete,
        target: Target::Lines,
        count: 1,
    }));
    assert!(vim_action_is_edit(&VimAction::Operate {
        op: Op::Change,
        target: Target::Lines,
        count: 1,
    }));
    assert!(vim_action_is_edit(&VimAction::VisualOperate(Op::Delete)));
    assert!(vim_action_is_edit(&VimAction::DeleteChar(1)));
    assert!(vim_action_is_edit(&VimAction::Paste(PasteAt::After, 1)));
    assert!(vim_action_is_edit(&VimAction::Undo));
    assert!(vim_action_is_edit(&VimAction::Redo));
    assert!(vim_action_is_edit(&VimAction::Repeat(None)));
    assert!(vim_action_is_edit(&VimAction::OneShot(vec![VimAction::Move(
        Motion::Left,
        1
    )])));
    assert!(vim_action_is_edit(&VimAction::MacroReplay(None, 1)));
    assert!(vim_action_is_edit(&VimAction::Register {
        reg: 'a',
        action: Box::new(VimAction::Insert(InsertAt::Cursor)),
    }));
}

/// 只读汇编视图拒绝编辑/保存命令，但允许 `:vsp`/`:sp` 分屏，且分屏后的
/// 新视图仍继承只读属性；普通输入路径也被拒绝。
#[test]
fn read_only_assembly_refuses_edits_and_supports_vim_splits() {
    use crate::vim::VimMode;
    let (mut app, _t) = vim_app("inc:\n08000000:  81b0  sub sp, sp, 0x4\n");
    app.editor
        .open_read_only_buffer(
            std::path::Path::new("disasm/abc/fw.c.s"),
            "inc:\n08000000:  81b0  sub sp, sp, 0x4\n",
        )
        .unwrap();
    let before = app.editor.lines.clone();
    assert!(app.editor.read_only && app.editor.scratch);

    // Vim 编辑动作被拒绝并提示只读，不进入 Insert。
    type_char(&mut app, 'i');
    assert_eq!(app.vim.mode(), VimMode::Normal);
    assert_eq!(app.status, "Assembly view is read-only");
    type_char(&mut app, 'd');
    type_char(&mut app, 'd');
    type_char(&mut app, 'x');
    assert_eq!(app.editor.lines, before);
    assert_eq!(app.status, "Assembly view is read-only");

    // yank 仍允许（不应报只读）。
    type_char(&mut app, 'y');
    type_char(&mut app, 'y');
    assert_ne!(app.status, "Assembly view is read-only");
    assert_eq!(app.editor.lines, before);

    // :vsp 分屏，新视图仍只读并可继续 :sp。
    app.vim_run_ex("vsp");
    assert_eq!(app.editor_layout.leaf_count(), 2, ":vsp 应打开两个分屏");
    assert_eq!(
        app.editor_layout.root_split_dir(),
        Some(crate::app::editor_layout::SplitDir::Horizontal)
    );
    assert!(app.editor.read_only && app.editor.scratch);
    assert_eq!(app.editor.lines, before);
    app.vim_run_ex("sp");
    assert_eq!(app.editor_layout.leaf_count(), 3, ":sp 应打开第三个分屏");
    assert!(app.editor.read_only && app.editor.scratch);

    // 只读写入/替换/排序/删除命令被拒绝，且标签保持打开、内容不变。
    for cmd in ["w", "wq", "x", "%s/inc/INC/", "sort", "d"] {
        app.status.clear();
        app.vim_run_ex(cmd);
        assert_eq!(
            app.status, "Assembly view is read-only",
            "只读视图应拒绝 :{cmd}"
        );
        assert_eq!(app.editor.lines, before, ":{cmd} 不得改写只读内容");
        assert_eq!(
            app.editor_layout.leaf_count(),
            3,
            ":{cmd} 不得关闭分屏"
        );
    }

    // 只读视图的 ZZ（保存并关闭）拒绝，不保存也不关闭标签。
    app.status.clear();
    let leaves_before = app.editor_layout.leaf_count();
    type_char(&mut app, 'Z');
    type_char(&mut app, 'Z');
    assert_eq!(app.status, "Assembly view is read-only");
    assert_eq!(app.editor_layout.leaf_count(), leaves_before);
    assert_eq!(app.editor.lines, before);

    // 关闭 Vim 的普通输入路径同样拒绝。
    app.vim.enabled = false;
    type_char(&mut app, 'x');
    assert_eq!(app.status, "Assembly view is read-only");
    assert_eq!(app.editor.lines, before);
}

/// 切到只读文本视图时清掉其他标签遗留的 Insert / Replace / VisualBlock
/// 状态；普通 Visual 保留（仍可用于选择复制），可编辑标签保留 Insert。
#[test]
fn read_only_view_normalizes_leftover_insert_mode() {
    use crate::vim::VimMode;
    let (mut app, _t) = vim_app("x\n");
    app.editor.read_only = true;
    app.vim.enter_insert_mode();
    app.vim_normalize_for_current_view();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // 其他标签遗留的 Replace 模式切到只读视图时回到 Normal。
    let _ = app.vim.on_key(key(KeyCode::Char('R'), KeyModifiers::NONE));
    assert_eq!(app.vim.mode(), VimMode::Replace);
    app.vim_normalize_for_current_view();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // 其他标签遗留的 Visual Block 模式同样被清理。
    let _ = app
        .vim
        .on_key(key(KeyCode::Char('v'), KeyModifiers::CONTROL));
    assert_eq!(app.vim.mode(), VimMode::VisualBlock);
    app.vim_normalize_for_current_view();
    assert_eq!(app.vim.mode(), VimMode::Normal);

    // 只读视图中的普通 Visual 仍允许（选择/复制），不被强行清掉。
    app.handle_key(key(KeyCode::Char('v'), KeyModifiers::NONE))
        .unwrap();
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.vim_normalize_for_current_view();
    assert_eq!(app.vim.mode(), VimMode::Visual);
    app.vim.force_normal();

    app.editor.read_only = false;
    app.vim.enter_insert_mode();
    app.vim_normalize_for_current_view();
    assert_eq!(app.vim.mode(), VimMode::Insert);
}
